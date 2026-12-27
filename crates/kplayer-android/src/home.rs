//! The part of the desktop's `home` module that `pages` needs. Videos of the device that were begun
//! are known to Kotlin only, so there are none here to look for.

use kplayer_jellyfin::Item;
use std::collections::BTreeSet;

pub fn without_hidden(items: Vec<Item>, _hidden: &BTreeSet<String>) -> Vec<Item> {
    items
}

pub fn still_there(items: Vec<Item>) -> impl FnOnce() -> Vec<Item> {
    move || items
}
