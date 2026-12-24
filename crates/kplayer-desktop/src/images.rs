//! Downloads and decodes pictures in the background; keeps the most recent ones in memory.

use crate::app::Msg;
use crate::sources::Client;
use kplayer_jellyfin::ImageRef;
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};

const WORKERS: usize = 4;
/// Pictures of cards, and the one behind the top of the home page.
pub const SMALL: u32 = 320;
pub const LARGE: u32 = 1600;
/// Roughly 150 MB of posters.
const CAPACITY: usize = 250;

pub type Pixels = SharedPixelBuffer<Rgba8Pixel>;
type Queue = Arc<(Mutex<Vec<(Option<Client>, Picture)>>, Condvar)>;

/// A picture of the server, at most this wide.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Picture {
    pub image: ImageRef,
    pub width: u32,
}

fn fetch(client: Option<&Client>, picture: &Picture) -> Option<Vec<u8>> {
    client?.image(&picture.image, picture.width).ok()
}

pub struct Images {
    queue: Queue,
    pending: HashSet<Picture>,
    ready: HashMap<Picture, Image>,
    /// Least recently wanted first.
    order: VecDeque<Picture>,
}

pub fn decode(bytes: &[u8]) -> Option<Pixels> {
    let picture = image::load_from_memory(bytes).ok()?.into_rgba8();
    Some(Pixels::clone_from_slice(picture.as_raw(), picture.width(), picture.height()))
}

impl Images {
    pub fn new(tx: &Sender<Msg>) -> Self {
        let queue = Queue::default();
        for _ in 0..WORKERS {
            let (queue, tx) = (queue.clone(), tx.clone());
            std::thread::spawn(move || {
                loop {
                    // Newest request first: that is what is on screen now.
                    let (client, image) = {
                        let mut jobs = queue.0.lock().unwrap();
                        loop {
                            match jobs.pop() {
                                Some(job) => break job,
                                None => jobs = queue.1.wait(jobs).unwrap(),
                            }
                        }
                    };
                    let pixels = fetch(client.as_ref(), &image).and_then(|b| decode(&b));
                    if tx.send(Msg::Image(image, pixels)).is_err() {
                        return;
                    }
                }
            });
        }
        Self { queue, pending: HashSet::new(), ready: HashMap::new(), order: VecDeque::new() }
    }

    /// The picture if it is in memory; otherwise it is requested.
    pub fn want(&mut self, client: Option<Client>, image: &Picture) -> Option<Image> {
        if let Some(found) = self.ready.get(image) {
            self.order.retain(|i| i != image);
            self.order.push_back(image.clone());
            return Some(found.clone());
        }
        if self.pending.insert(image.clone()) {
            self.queue.0.lock().unwrap().push((client, image.clone()));
            self.queue.1.notify_one();
        }
        None
    }

    pub fn peek(&self, image: &Picture) -> Option<Image> {
        self.ready.get(image).cloned()
    }

    /// Stores a finished download. Returns the picture and any that had to be dropped.
    pub fn finish(&mut self, image: Picture, pixels: Option<Pixels>) -> (Option<Image>, Vec<Picture>) {
        self.pending.remove(&image);
        let Some(pixels) = pixels else { return (None, Vec::new()) };
        let picture = Image::from_rgba8(pixels);
        self.ready.insert(image.clone(), picture.clone());
        self.order.push_back(image);
        let mut dropped = Vec::new();
        while self.order.len() > CAPACITY {
            let old = self.order.pop_front().unwrap();
            self.ready.remove(&old);
            dropped.push(old);
        }
        (Some(picture), dropped)
    }
}
