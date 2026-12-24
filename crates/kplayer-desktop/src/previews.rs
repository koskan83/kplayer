//! Small pictures for the seek bar, cut out of the sheets that the server has prepared.

use crate::app::Msg;
use crate::images::{Pixels, decode};
use crate::sources::Client;
use kplayer_jellyfin::{Frame, Trickplay};
use slint::Image;
use std::collections::{HashSet, VecDeque};
use std::sync::mpsc::Sender;

/// A sheet takes some 20 MB, so only the last few are kept.
const SHEETS: usize = 4;
/// Pictures that come one by one are small.
const SINGLES: usize = 200;

pub struct Previews {
    id: u64,
    client: Client,
    info: Trickplay,
    /// Least recently shown first.
    sheets: VecDeque<(u32, Image)>,
    /// One sheet is fetched at a time; when it arrives the mouse may already be elsewhere.
    loading: bool,
    /// Sheets the server does not have, so that they are not asked for again.
    missing: HashSet<u32>,
}

impl Previews {
    pub fn new(id: u64, client: Client, info: Trickplay) -> Self {
        Self { id, client, info, sheets: VecDeque::new(), loading: false, missing: HashSet::new() }
    }

    fn are_single(&self) -> bool {
        self.info.info.tile_width * self.info.info.tile_height == 1
    }

    /// The sheet with the picture for this time and where on it to look, or `None` until it has arrived.
    pub fn want(&mut self, seconds: f64, tx: &Sender<Msg>) -> Option<(Image, Frame)> {
        let frame = self.info.frame(seconds)?;
        if let Some(i) = self.sheets.iter().position(|(sheet, _)| *sheet == frame.sheet) {
            let found = self.sheets.remove(i)?;
            let image = found.1.clone();
            let mut frame = frame;
            if self.are_single() {
                (frame.width, frame.height) = (image.size().width, image.size().height);
            }
            self.sheets.push_back(found);
            return Some((image, frame));
        }
        if !self.loading && !self.missing.contains(&frame.sheet) {
            self.loading = true;
            let (id, client, info, tx) = (self.id, self.client.clone(), self.info.clone(), tx.clone());
            std::thread::spawn(move || {
                let pixels = client.preview_sheet(&info, frame.sheet).ok().and_then(|b| decode(&b));
                let _ = tx.send(Msg::Sheet(id, frame.sheet, pixels));
            });
        }
        None
    }

    pub fn arrived(&mut self, id: u64, sheet: u32, pixels: Option<Pixels>) {
        if id != self.id {
            return;
        }
        self.loading = false;
        match pixels {
            Some(pixels) => self.sheets.push_back((sheet, Image::from_rgba8(pixels))),
            None => drop(self.missing.insert(sheet)),
        }
        while self.sheets.len() > if self.are_single() { SINGLES } else { SHEETS } {
            self.sheets.pop_front();
        }
    }
}
