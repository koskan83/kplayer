//! Web requests, and downloads that are only kept when their checksum is right.

pub mod release;

use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
pub use ureq::{Agent, Error};
use ureq::tls::{RootCerts, TlsConfig};

/// Trusts what Windows trusts. Error answers are answers, not errors.
pub fn agent(limit: Option<Duration>) -> Agent {
    Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(limit)
        .http_status_as_error(false)
        .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
        .build()
        .into()
}

/// Puts a file in place once all of it is there and correct. `progress` gets the bytes so far.
pub fn file(
    agent: &Agent,
    url: &str,
    to: &Path,
    limit: u64,
    sha256: &str,
    stop: &AtomicBool,
    progress: impl FnMut(u64),
) -> Result<(), String> {
    let part = to.with_added_extension("part");
    let result = receive(agent, url, &part, limit, sha256, stop, progress)
        .and_then(|()| std::fs::rename(&part, to).map_err(|e| e.to_string()));
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

fn receive(
    agent: &Agent,
    url: &str,
    part: &Path,
    limit: u64,
    sha256: &str,
    stop: &AtomicBool,
    mut progress: impl FnMut(u64),
) -> Result<(), String> {
    let mut response = agent.get(url).call().map_err(|e| e.to_string())?;
    if response.status() != 200 {
        return Err(format!("ο server απάντησε {}", response.status().as_u16()));
    }
    // One byte more than allowed is enough to notice a wrong file.
    let mut body = response.body_mut().as_reader().take(limit + 1);
    let mut file = std::fs::File::create(part).map_err(|e| e.to_string())?;
    let (mut hash, mut done, mut buffer) = (Sha256::new(), 0, vec![0; 1 << 16]);
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err("ακυρώθηκε".into());
        }
        let n = body.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        file.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
        hash.update(&buffer[..n]);
        done += n as u64;
        progress(done);
    }
    if done > limit || hex(hash) != sha256 {
        return Err("το αρχείο δεν ήρθε σωστά".into());
    }
    file.sync_all().map_err(|e| e.to_string())
}

fn hex(hash: Sha256) -> String {
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_good_files() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", server.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in server.incoming() {
                let mut stream = stream.unwrap();
                let _ = stream.read(&mut [0; 2048]);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc");
            }
        });
        let dir = std::env::temp_dir().join(format!("kplayer-fetch-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let agent = agent(None);
        let get = |name: &str, limit, sum, stop| {
            let mut last = 0;
            (file(&agent, &url, &dir.join(name), limit, sum, &AtomicBool::new(stop), |n| last = n).is_ok(), last)
        };
        let results = [get("stopped", 3, ABC, true), get("bad", 3, "00", false), get("long", 2, ABC, false), get("good", 3, ABC, false)];
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|f| f.unwrap().file_name()).collect();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(results.map(|r| r.0), [false, false, false, true]);
        assert_eq!(results[3].1, 3);
        assert_eq!(left, ["good"]);
    }
}
