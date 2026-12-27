//! The part of the desktop's `folders` module that `pages` and `sources` need. Folders of Windows and
//! of its network are not here: nothing is one, and there are none to show.

use crate::pages::Page;
use kplayer_jellyfin::Item;
use std::collections::BTreeSet;

pub fn path(_item: &Item) -> Option<&str> {
    None
}

pub fn path_of(_id: &str) -> Option<&str> {
    None
}

pub fn open(_path: &str, _hidden: &BTreeSet<String>) -> Page {
    Page::default()
}

pub fn all(_added: &[String], _hidden: &BTreeSet<String>) -> Page {
    Page::default()
}
