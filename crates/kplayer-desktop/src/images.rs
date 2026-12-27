//! Downloads and decodes pictures in the background; keeps the most recent ones in memory.

use crate::app::Msg;
use crate::sources::Client;
use kplayer_jellyfin::ImageRef;
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::Duration;

const WORKERS: usize = 4;
/// Pictures of cards, and the one behind the top of the home page.
pub const SMALL: u32 = 320;
pub const LARGE: u32 = 1600;
/// Roughly 150 MB of posters.
const CAPACITY: usize = 250;
/// The longest side of a picture that is decoded; larger ones are not for a card.
const LONGEST: u32 = 8000;
/// Marks a picture of a site or the logo of a channel; its tag is the whole address.
pub const WEB: &str = "Web";
/// Marks a picture of a video on this computer or its network; its tag is the path.
pub const FILE: &str = "File";
/// More than any picture of a card needs.
const WEB_LIMIT: u64 = 5 << 20;
/// What can be read here.
const WEB_KINDS: &str = "image/webp,image/jpeg,image/png";

pub type Pixels = SharedPixelBuffer<Rgba8Pixel>;
type Queue = Arc<(Mutex<Vec<(Option<Client>, Picture)>>, Condvar)>;

/// A picture of the server, at most this wide.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Picture {
    pub image: ImageRef,
    pub width: u32,
}

fn from_web(url: &str) -> Option<Vec<u8>> {
    static AGENT: LazyLock<kplayer_fetch::Agent> = LazyLock::new(|| kplayer_fetch::agent(Some(Duration::from_secs(20))));
    let mut response = AGENT.get(url).header("Accept", WEB_KINDS).call().ok().filter(|r| r.status() == 200)?;
    response.body_mut().with_config().limit(WEB_LIMIT).read_to_vec().ok()
}

fn fetch(client: Option<&Client>, picture: &Picture) -> Option<Vec<u8>> {
    if picture.image.kind == WEB {
        return from_web(&picture.image.tag);
    }
    client?.image(&picture.image, picture.width).ok()
}

pub struct Images {
    queue: Queue,
    pending: HashSet<Picture>,
    /// Those of the web and of files that did not come are not asked for again.
    failed: HashSet<Picture>,
    ready: HashMap<Picture, Image>,
    /// Least recently wanted first.
    order: VecDeque<Picture>,
}

pub fn decode(bytes: &[u8]) -> Option<Pixels> {
    pixels(bytes, None)
}

/// `side`: the most that either side needs. Those of the web can be of any size.
fn pixels(bytes: &[u8], side: Option<u32>) -> Option<Pixels> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(LONGEST), Some(LONGEST));
    reader.limits(limits);
    let mut picture = reader.decode().ok()?;
    if let Some(side) = side.filter(|s| picture.width().max(picture.height()) > *s) {
        picture = picture.thumbnail(side, side);
    }
    let picture = picture.into_rgba8();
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
                    let pixels = match image.image.kind {
                        FILE => crate::thumbs::video(&image.image.tag, image.width > SMALL),
                        kind => fetch(client.as_ref(), &image).and_then(|b| pixels(&b, (kind == WEB).then_some(2 * SMALL))),
                    };
                    if tx.send(Msg::Image(image, pixels)).is_err() {
                        return;
                    }
                }
            });
        }
        Self { queue, pending: HashSet::new(), failed: HashSet::new(), ready: HashMap::new(), order: VecDeque::new() }
    }

    /// The picture if it is in memory; otherwise it is requested.
    pub fn want(&mut self, client: Option<Client>, image: &Picture) -> Option<Image> {
        if let Some(found) = self.ready.get(image) {
            self.order.retain(|i| i != image);
            self.order.push_back(image.clone());
            return Some(found.clone());
        }
        if !self.failed.contains(image) && self.pending.insert(image.clone()) {
            self.queue.0.lock().unwrap().push((client, image.clone()));
            self.queue.1.notify_one();
        }
        None
    }

    pub fn has_failed(&self, image: &Picture) -> bool {
        self.failed.contains(image)
    }

    pub fn peek(&self, image: &Picture) -> Option<Image> {
        self.ready.get(image).cloned()
    }

    /// Stores a finished download. Returns the picture and any that had to be dropped.
    pub fn finish(&mut self, image: Picture, pixels: Option<Pixels>) -> (Option<Image>, Vec<Picture>) {
        self.pending.remove(&image);
        let Some(pixels) = pixels else {
            if matches!(image.image.kind, WEB | FILE) {
                self.failed.insert(image);
            }
            return (None, Vec::new());
        };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_large_logos_small() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(1000, 200).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let size = |side| pixels(png.get_ref(), side).map(|p| (p.width(), p.height()));
        assert_eq!((size(None), size(Some(500)), size(Some(2000))), (Some((1000, 200)), Some((500, 100)), Some((1000, 200))));
        assert!(pixels(b"<svg/>", None).is_none());
    }
}
