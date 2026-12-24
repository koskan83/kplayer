//! Reads a file of the server as if it were a local one.

use crate::{agent, check};
use kplayer_jellyfin::{Error, Result};
use std::io::{self, Read, Seek, SeekFrom};
use std::time::Duration;

/// Requests grow while the file is read in order, and are small again after a jump.
const SMALLEST: u64 = 256 * 1024;
const LARGEST: u64 = 8 * 1024 * 1024;
const PART_WITHIN: Duration = Duration::from_secs(120);

pub struct RemoteFile {
    agent: ureq::Agent,
    url: String,
    headers: Vec<(&'static str, String)>,
    size: u64,
    position: u64,
    /// The part that is in memory, and where it begins.
    part: Vec<u8>,
    start: u64,
    next: u64,
}

impl RemoteFile {
    pub(crate) fn open(url: String, headers: Vec<(&'static str, String)>) -> Result<Self> {
        // Connections of its own, so that a long read does not hold up anything else.
        let mut file =
            Self { agent: agent(), url, headers, size: 0, position: 0, part: Vec::new(), start: 0, next: SMALLEST };
        file.fetch()?;
        Ok(file)
    }

    fn fetch(&mut self) -> Result<()> {
        let (from, to) = (self.position, self.position + self.next - 1);
        let request = self.agent.get(&self.url).header("Range", format!("bytes={from}-{to}"));
        let request = self.headers.iter().filter(|(k, _)| *k != "Accept").fold(request, |r, (k, v)| r.header(*k, v));
        let mut response = request.config().timeout_global(Some(PART_WITHIN)).build().call()?;
        check(&response)?;
        let range = response.headers().get("content-range").and_then(|r| r.to_str().ok()).unwrap_or("");
        let total = range.rsplit('/').next().and_then(|n| n.parse().ok());
        let (206, Some(total)) = (response.status().as_u16(), total) else {
            return Err(Error::Network("ο server δεν δίνει το αρχείο τμηματικά".into()));
        };
        self.size = total;
        self.part = response.body_mut().with_config().limit(self.next + 1).read_to_vec()?;
        self.start = from;
        self.next = (self.next * 2).min(LARGEST);
        Ok(())
    }

    fn end(&self) -> u64 {
        self.start + self.part.len() as u64
    }
}

impl Read for RemoteFile {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.position >= self.size || out.is_empty() {
            return Ok(0);
        }
        if !(self.start..self.end()).contains(&self.position) {
            if self.position != self.end() {
                self.next = SMALLEST;
            }
            self.fetch().map_err(io::Error::other)?;
        }
        let have = &self.part[(self.position - self.start) as usize..];
        let n = have.len().min(out.len());
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        out[..n].copy_from_slice(&have[..n]);
        self.position += n as u64;
        Ok(n)
    }
}

impl Seek for RemoteFile {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let place = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.size.checked_add_signed(n),
            SeekFrom::Current(n) => self.position.checked_add_signed(n),
        };
        self.position = place.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.position)
    }
}
