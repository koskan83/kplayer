//! The part of the desktop's `web` module that `pages` needs. The sites themselves are shown by Kotlin.

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Site {
    Youtube,
    Netflix,
    Disney,
    Stremio,
}

impl Site {
    pub fn title(self) -> &'static str {
        match self {
            Site::Youtube => "YouTube",
            Site::Netflix => "Netflix",
            Site::Disney => "Disney+",
            Site::Stremio => "Stremio",
        }
    }
}
