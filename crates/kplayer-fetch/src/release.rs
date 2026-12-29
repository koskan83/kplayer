//! New versions of kplayer itself, from its releases on GitHub.

use crate::Agent;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

pub const RELEASES: &str = "https://api.github.com/repos/koskan83/kplayer/releases?per_page=30";
/// Far more than it needs, so that only something wrong is refused.
const LIMIT: u64 = 500_000_000;

/// How the files for a system are called: what comes before and after the version.
#[derive(Debug, Clone, Copy)]
pub struct Kind(pub &'static str, pub &'static str);

pub const WINDOWS: Kind = Kind("kplayer-setup-", ".exe");
pub const ANDROID: Kind = Kind("kplayer-", ".apk");

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub size: u64,
    /// Only a prefix, numbers with dots and an ending, so it is safe as the name of a file.
    name: String,
    url: String,
    sha256: String,
}

/// "0.8" and "0.8.0" are the same; anything else than numbers is not a version.
fn numbers(version: &str) -> Option<[u32; 4]> {
    let mut all = [0; 4];
    for (n, part) in version.split('.').enumerate() {
        let digits = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        *all.get_mut(n)? = part.parse().ok().filter(|_| digits)?;
    }
    Some(all)
}

/// The version is read from the name of the file: a release may be for one system only.
fn newest(releases: &Value, kind: Kind) -> Option<Release> {
    let assets = releases.as_array()?.iter()
        .filter(|r| r["draft"] != true && r["prerelease"] != true)
        .flat_map(|r| r["assets"].as_array().into_iter().flatten());
    let found = assets.filter_map(|a| {
        let name = a["name"].as_str()?;
        let version = name.strip_prefix(kind.0)?.strip_suffix(kind.1)?;
        let sum = a["digest"].as_str()?.strip_prefix("sha256:")?;
        let size = a["size"].as_u64().filter(|s| (1..=LIMIT).contains(s))?;
        let good = sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit());
        let release = Release {
            version: version.into(), size, name: name.into(),
            url: a["browser_download_url"].as_str()?.into(), sha256: sum.to_ascii_lowercase(),
        };
        Some((numbers(version).filter(|_| good)?, release))
    });
    found.max_by_key(|f| f.0).map(|f| f.1)
}

/// The newest one, if it is newer than this program.
pub fn newer(agent: &Agent, address: &str, kind: Kind, now: &str) -> Result<Option<Release>, String> {
    let mut answer = agent.get(address).header("Accept", "application/vnd.github+json").call().map_err(|e| e.to_string())?;
    if answer.status() != 200 {
        return Err(format!("το GitHub απάντησε {}", answer.status().as_u16()));
    }
    let releases: Value = answer.body_mut().read_json().map_err(|e| e.to_string())?;
    Ok(newest(&releases, kind).filter(|r| numbers(&r.version) > numbers(now)))
}

impl Release {
    /// Downloads it into a folder that is only for this, unless it is there already.
    pub fn fetch(&self, agent: &Agent, dir: &Path, stop: &AtomicBool, progress: impl FnMut(u64)) -> Result<PathBuf, String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        tidy(dir, Some(&self.name));
        let file = dir.join(&self.name);
        if sum(&file).as_ref() != Some(&self.sha256) {
            crate::file(agent, &self.url, &file, self.size, &self.sha256, stop, progress)?;
        }
        Ok(file)
    }
}

fn sum(file: &Path) -> Option<String> {
    let (mut hash, mut file) = (Sha256::new(), std::fs::File::open(file).ok()?);
    let mut buffer = vec![0; 1 << 16];
    loop {
        match std::io::Read::read(&mut file, &mut buffer).ok()? {
            0 => return Some(crate::hex(hash)),
            n => hash.update(&buffer[..n]),
        }
    }
}

/// Removes what earlier versions have left in the folder.
pub fn tidy(dir: &Path, keep: Option<&str>) {
    for file in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if file.file_name().to_str() != keep {
            let _ = std::fs::remove_file(file.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn asset(name: &str) -> Value {
        json!({ "name": name, "size": 3, "digest": format!("sha256:{ABC}"), "browser_download_url": format!("https://x/{name}") })
    }

    #[test]
    fn compares_versions_as_numbers() {
        assert!(numbers("0.10.0") > numbers("0.9.9"));
        assert_eq!(numbers("0.8"), numbers("0.8.0"));
        for bad in ["", "1.", "1.x", "0.7.1-ertflix", "+1", "1.2.3.4.5", "99999999999"] {
            assert_eq!(numbers(bad), None, "{bad}");
        }
    }

    #[test]
    fn finds_the_newest_file_for_each_system() {
        let mut unsigned = asset("kplayer-9.0.0.apk");
        unsigned["digest"] = Value::Null;
        let releases = json!([
            { "draft": true, "assets": [asset("kplayer-setup-9.0.0.exe")] },
            { "prerelease": true, "assets": [asset("kplayer-setup-8.0.0.exe")] },
            { "assets": [asset("kplayer-0.9.0.apk"), asset("kplayer-0.10.0-test.apk"), asset("kplayer-../../9.apk"), unsigned] },
            { "assets": [asset("kplayer-setup-0.10.0.exe"), asset("kplayer-0.8.0.apk")] },
            { "assets": [asset("kplayer-setup-0.9.0.exe")] },
        ]);
        assert_eq!(newest(&releases, WINDOWS).unwrap().version, "0.10.0");
        assert_eq!(newest(&releases, ANDROID).unwrap().version, "0.9.0");
        assert_eq!(newest(&json!({ "message": "Not Found" }), WINDOWS), None);
        assert_eq!(newest(&json!([]), WINDOWS), None);
    }

    #[test]
    fn looks_and_downloads_once() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", server.local_addr().unwrap());
        let mut new = asset("kplayer-0.9.0.apk");
        new["browser_download_url"] = format!("{address}/file").into();
        let list = json!([{ "assets": [new] }]).to_string();
        let files = Arc::new(AtomicUsize::new(0));
        let count = files.clone();
        std::thread::spawn(move || {
            for stream in server.incoming() {
                let mut stream = stream.unwrap();
                let mut request = [0; 4096];
                let n = stream.read(&mut request).unwrap_or(0);
                let body = if request[..n].starts_with(b"GET /file") {
                    count.fetch_add(1, Ordering::Relaxed);
                    "abc"
                } else {
                    list.as_str()
                };
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        let dir = std::env::temp_dir().join(format!("kplayer-release-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("kplayer-0.8.0.apk"), "old").unwrap();
        // Half of it, from a computer that was switched off.
        std::fs::write(dir.join("kplayer-0.9.0.apk"), "ab").unwrap();
        let agent = crate::agent(None);
        let same = newer(&agent, &address, ANDROID, "0.9").unwrap();
        let release = newer(&agent, &address, ANDROID, "0.8.0").unwrap().unwrap();
        let fetch = || release.fetch(&agent, &dir, &AtomicBool::new(false), |_| {}).unwrap();
        let file = fetch();
        fetch();
        let text = std::fs::read_to_string(&file).unwrap();
        let left = std::fs::read_dir(&dir).unwrap().count();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(same, None);
        assert_eq!((text.as_str(), left, files.load(Ordering::Relaxed)), ("abc", 1, 1));
    }
}
