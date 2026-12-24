//! Saves videos of YouTube as files, with yt-dlp and ffmpeg. Both are fetched the first time they are
//! needed; yt-dlp also when there is a newer one, because YouTube changes often.

use crate::app::Msg;
use crate::store;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject,
};

const YT_DLP: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
/// How often to look for a newer yt-dlp.
const LOOK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// Far more than it needs, so that only something wrong is cut short.
const YT_DLP_LIMIT: u64 = 200_000_000;
/// ffmpeg as the imageio project packs it: one exact version, so that the checksum holds.
const FFMPEG: &str = "https://files.pythonhosted.org/packages/d9/07/73b19acba7237928a8199c5526d9370b842bf51db457c4cbe835d7d2b9cd/imageio_ffmpeg-0.8.2-py3-none-win_amd64.whl";
const FFMPEG_SIZE: u64 = 38_893_844;
const FFMPEG_SHA256: &str = "c5d528e1daa9c17c71d7a600c31e1a0983ca739a20dd014159b2b7431b0b1ea7";
/// Starts the lines that are meant for us.
const MARK: &str = "kplayer";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Quality {
    Best,
    P1080,
    P720,
    Mp3,
}

impl Quality {
    /// In the order of the buttons in library.slint.
    pub fn from_index(index: i32) -> Self {
        [Quality::Best, Quality::P1080, Quality::P720, Quality::Mp3].get(index as usize).copied().unwrap_or(Quality::Best)
    }

    fn format(self) -> &'static str {
        match self {
            Quality::Best => "bestvideo*+bestaudio/best",
            Quality::P1080 => "bestvideo*[height<=1080]+bestaudio/best[height<=1080]/best",
            Quality::P720 => "bestvideo*[height<=720]+bestaudio/best[height<=720]/best",
            Quality::Mp3 => "bestaudio/best",
        }
    }
}

/// What a page of YouTube shows that can be saved.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    video: Option<String>,
    list: Option<String>,
}

impl Target {
    pub fn of(url: &str) -> Option<Self> {
        let rest = url.strip_prefix("https://")?;
        let (host, rest) = rest.split_once('/')?;
        if !matches!(host, "www.youtube.com" | "youtube.com" | "m.youtube.com" | "music.youtube.com") {
            return None;
        }
        let rest = rest.split('#').next()?;
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let id = |s: &str| {
            let good = !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
            good.then(|| s.to_string())
        };
        let value = |name: &str| query.split('&').filter_map(|p| p.split_once('=')).find(|p| p.0 == name).and_then(|p| id(p.1));
        let video = match path.trim_end_matches('/').split_once('/') {
            Some(("shorts" | "live", video)) => id(video),
            None if path == "watch" => value("v"),
            _ => None,
        };
        // Mixes never end; "watch later" and the likes are only for who is signed in.
        let list = value("list").filter(|l| matches!(path, "watch" | "playlist") && !l.starts_with("RD") && l != "WL" && l != "LL");
        (video.is_some() || list.is_some()).then_some(Self { video, list })
    }

    /// There is a choice between the video and the whole list.
    pub fn has_both(&self) -> bool {
        self.video.is_some() && self.list.is_some()
    }

    /// The address to save, and whether it is a list.
    fn address(&self, whole: bool) -> (String, bool) {
        match (&self.video, &self.list) {
            (Some(video), list) if !whole || list.is_none() => (format!("https://www.youtube.com/watch?v={video}"), false),
            (_, Some(list)) => (format!("https://www.youtube.com/playlist?list={list}"), true),
            _ => unreachable!("a target has a video or a list"),
        }
    }
}

pub enum Update {
    /// What is happening, and how much of it is done where that is known, 0 to 1.
    Status(String, Option<f32>),
    /// One more file is in its place.
    File(PathBuf),
    /// Ended by itself, with what went wrong.
    Done(Option<String>),
}

/// Ends everything in it when it is closed: yt-dlp starts other programs. Windows closes it too, when
/// kplayer ends in any way.
struct Group(HANDLE);

// SAFETY: a handle of a job may be used from any thread.
unsafe impl Send for Group {}

impl Group {
    fn with(child: &Child) -> std::io::Result<Self> {
        // SAFETY: the structure is plain data that may be zero, and is passed with its own size.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            let group = Self(job);
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let size = size_of_val(&info) as u32;
            if SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const info).cast(), size) == 0
                || AssignProcessToJobObject(job, child.as_raw_handle() as HANDLE) == 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(group)
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and is closed once.
        unsafe { CloseHandle(self.0) };
    }
}

/// A download in progress. It stops when this is dropped.
pub struct Job {
    stop: Arc<AtomicBool>,
    running: Arc<Mutex<Option<Group>>>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.running.lock().unwrap().take();
    }
}

impl Job {
    /// The updates carry the number, so that those of a stopped download can be told apart.
    pub fn start(number: u64, target: &Target, whole: bool, quality: Quality, folder: PathBuf, tx: &Sender<Msg>) -> Self {
        let job = Self { stop: Arc::default(), running: Arc::default() };
        let (stop, running, tx) = (job.stop.clone(), job.running.clone(), tx.clone());
        let address = target.address(whole);
        std::thread::spawn(move || {
            let send = |update| drop(tx.send(Msg::Download(number, update)));
            let tools = store::data_dir().join("tools");
            // Each has its own, as a stopped one may still be ending.
            let temp = tools.join(format!("temp-{}-{number}", std::process::id()));
            let result = prepare(&tools, &stop, &send).and_then(|()| {
                std::fs::create_dir_all(&folder).map_err(|e| format!("Δεν γράφεται ο φάκελος: {e}"))?;
                let args = arguments(&address.0, address.1, quality, &folder, &temp, &tools);
                run(&tools.join("yt-dlp.exe"), &args, &stop, &running, &send)
            });
            remove(&temp);
            send(Update::Done(result.err()));
        });
        job
    }
}

/// Programs that were just ended may hold their files for a moment.
fn remove(dir: &Path) {
    for _ in 0..20 {
        if !dir.exists() || std::fs::remove_dir_all(dir).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// The checksum of a file in the list that comes with a release.
fn checksum(list: &str, name: &str) -> Option<String> {
    let sum = list.lines().filter_map(|l| l.split_once(char::is_whitespace)).find(|l| l.1.trim() == name)?.0;
    (sum.len() == 64 && sum.chars().all(|c| c.is_ascii_hexdigit())).then(|| sum.to_ascii_lowercase())
}

/// Fetches the programs that are missing or old.
fn prepare(tools: &Path, stop: &AtomicBool, send: &impl Fn(Update)) -> Result<(), String> {
    std::fs::create_dir_all(tools).map_err(|e| e.to_string())?;
    let agent = kplayer_fetch::agent(None);
    let fetch = |url: &str, to: &Path, size: u64, sum: &str, name: &str| {
        let mut shown = u64::MAX;
        kplayer_fetch::file(&agent, url, to, size, sum, stop, |bytes| {
            if bytes >> 20 != shown {
                shown = bytes >> 20;
                send(Update::Status(format!("Ετοιμασία: κατεβαίνει το {name}, {shown} MB"), None));
            }
        })
        .map_err(|e| format!("Δεν κατέβηκε το {name}: {e}"))
    };

    // The checksum of what is here is kept next to it; its age tells when we last looked.
    let (program, note) = (tools.join("yt-dlp.exe"), tools.join("yt-dlp.sha256"));
    let age = std::fs::metadata(&note).and_then(|m| m.modified()).ok().and_then(|m| m.elapsed().ok());
    if !program.is_file() || age.is_none_or(|a| a > LOOK_EVERY) {
        send(Update::Status("Έλεγχος για νεότερο yt-dlp…".into(), None));
        let from = store::address("KPLAYER_YT_DLP", YT_DLP);
        let look = || {
            let quick = kplayer_fetch::agent(Some(Duration::from_secs(20)));
            let mut answer = quick.get(format!("{from}/SHA2-256SUMS")).call().map_err(|e| e.to_string())?;
            let list = answer.body_mut().read_to_string().map_err(|e| e.to_string())?;
            checksum(&list, "yt-dlp.exe").ok_or("η απάντηση δεν ήταν η αναμενόμενη".to_string())
        };
        let result = look().map_err(|e| format!("Δεν κατέβηκε το yt-dlp: {e}")).and_then(|sum| {
            if !program.is_file() || std::fs::read_to_string(&note).ok().as_ref() != Some(&sum) {
                fetch(&format!("{from}/yt-dlp.exe"), &program, YT_DLP_LIMIT, &sum, "yt-dlp")?;
            }
            std::fs::write(&note, sum).map_err(|e| e.to_string())
        });
        match result {
            // The one that is here may still do.
            Err(e) if program.is_file() && !stop.load(Ordering::Relaxed) => eprintln!("yt-dlp: {e}"),
            other => other?,
        }
    }

    let ffmpeg = tools.join("ffmpeg.exe");
    if !ffmpeg.is_file() {
        let package = tools.join("ffmpeg.zip");
        fetch(FFMPEG, &package, FFMPEG_SIZE, FFMPEG_SHA256, "ffmpeg")?;
        let result = unpack(&package, &ffmpeg).map_err(|e| format!("Δεν άνοιξε το πακέτο του ffmpeg: {e}"));
        let _ = std::fs::remove_file(&package);
        result?;
    }
    Ok(())
}

/// Takes ffmpeg out of its package, with the tar that comes with Windows.
fn unpack(package: &Path, to: &Path) -> Result<(), String> {
    let dir = to.with_extension("new");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let windows = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let result = (|| {
        let output = Command::new(windows.join(r"System32\tar.exe"))
            .arg("-xf").arg(package).arg("-C").arg(&dir)
            .args(["--strip-components", "2", "imageio_ffmpeg/binaries/ffmpeg-*.exe"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
        }
        let found = std::fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten().next().ok_or("λείπει το ffmpeg")?;
        std::fs::rename(found.path(), to).map_err(|e| e.to_string())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

fn arguments(url: &str, list: bool, quality: Quality, folder: &Path, temp: &Path, tools: &Path) -> Vec<OsString> {
    let name = "%(title).120s %(height&{}p |)s[%(id)s].%(ext)s";
    // The videos of a list get a folder of their own and keep their order.
    let name = if list { format!("%(playlist_title,playlist_id).100s/%(playlist_index&{{:03d}} - |)s{name}") } else { name.into() };
    let place = |kind: &str, path: &Path| {
        let mut place = OsString::from(kind);
        place.push(path);
        place
    };
    let mut args: Vec<OsString> = [
        "--ignore-config", "--no-colors", "--windows-filenames", "--encoding", "utf-8",
        // Deno is looked for anyway.
        "--js-runtimes", "node",
        "--quiet", "--no-warnings", "--progress", "--newline",
    ].map(Into::into).into();
    args.extend([
        "--progress-template".into(),
        format!(
            "download:{MARK}\tdownload\t%(progress.downloaded_bytes)s\t%(progress.total_bytes,progress.total_bytes_estimate)s\
             \t%(progress.speed)s\t%(info.vcodec)s\t%(info.playlist_index)s\t%(info.n_entries)s\t%(info.title)s"
        ).into(),
        "--progress-template".into(),
        format!("postprocess:{MARK}\twork\t%(progress.postprocessor)s").into(),
        "--print".into(),
        format!("after_move:{MARK}\tfile\t%(filepath)s").into(),
        "--paths".into(), place("home:", folder),
        "--paths".into(), place("temp:", temp),
        "--output".into(), name.into(),
        "--ffmpeg-location".into(), tools.into(),
        "--format".into(), quality.format().into(),
        if list { "--yes-playlist" } else { "--no-playlist" }.into(),
    ]);
    let kind: &[&str] = match quality {
        Quality::Mp3 => &["--extract-audio", "--audio-format", "mp3", "--audio-quality", "192K"],
        // H.264 and AAC, where there is a choice, play on every device.
        _ => &["--merge-output-format", "mp4", "--format-sort", "res,vcodec:h264,acodec:m4a"],
    };
    args.extend(kind.iter().map(Into::into));
    args.extend(["--".into(), url.into()]);
    args
}

fn run(
    program: &Path,
    args: &[OsString],
    stop: &AtomicBool,
    running: &Mutex<Option<Group>>,
    send: &impl Fn(Update),
) -> Result<(), String> {
    send(Update::Status("Ξεκινάει…".into(), None));
    let mut child = Command::new(program)
        .args(args)
        .env("PYTHONIOENCODING", "utf-8")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Δεν ξεκίνησε το yt-dlp: {e}"))?;
    match Group::with(&child) {
        Ok(group) => *running.lock().unwrap() = Some(group),
        Err(e) => {
            let _ = child.kill();
            return Err(format!("Δεν ξεκίνησε το yt-dlp: {e}"));
        }
    }
    // Stopped before there was anything to end.
    if stop.load(Ordering::Relaxed) {
        running.lock().unwrap().take();
    }
    let (lines, incoming) = channel();
    let out = child.stdout.take().map(|o| Box::new(o) as Box<dyn Read + Send>);
    let err = child.stderr.take().map(|e| Box::new(e) as Box<dyn Read + Send>);
    for stream in [out, err].into_iter().flatten() {
        let lines = lines.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stream).split(b'\n').map_while(Result::ok) {
                let _ = lines.send(String::from_utf8_lossy(&line).trim_end().to_string());
            }
        });
    }
    drop(lines);
    let mut problem = None;
    for line in incoming {
        match read_line(&line) {
            Some(update) => send(update),
            None if line.starts_with("ERROR:") => problem = Some(explain(&line)),
            None if !line.is_empty() && !line.starts_with(MARK) => eprintln!("yt-dlp: {line}"),
            None => {}
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    running.lock().unwrap().take();
    // What is ended together with its group looks like a success.
    if stop.load(Ordering::Relaxed) {
        return Err("ακυρώθηκε".into());
    }
    match problem {
        Some(problem) => Err(problem),
        None if !status.success() => Err("Το yt-dlp σταμάτησε απρόσμενα.".into()),
        None => Ok(()),
    }
}

/// A line that yt-dlp wrote for us.
fn read_line(line: &str) -> Option<Update> {
    let (kind, rest) = line.strip_prefix(MARK)?.strip_prefix('\t')?.split_once('\t')?;
    match kind {
        "file" => Some(Update::File(rest.into())),
        "work" => {
            let text = match rest {
                r if r.contains("Merger") => "Ενώνεται η εικόνα με τον ήχο…",
                r if r.contains("ExtractAudio") => "Μετατρέπεται σε MP3…",
                _ => return None,
            };
            Some(Update::Status(text.into(), None))
        }
        "download" => {
            let parts: Vec<_> = rest.splitn(7, '\t').collect();
            let [done, total, speed, video, index, count, title] = parts[..] else { return None };
            let number = |s: &str| s.parse::<f64>().ok();
            let share = number(done).zip(number(total)).filter(|n| n.1 > 0.0).map(|(d, t)| (d / t).clamp(0.0, 1.0) as f32);
            let mut text = match (number(index), number(count)) {
                (Some(index), Some(count)) => format!("{index}/{count} · "),
                _ => String::new(),
            };
            // The picture and the sound come one after the other.
            text += if video == "none" { "Ήχος" } else { "Βίντεο" };
            if let Some(share) = share {
                text += &format!(" {:.0}%", share * 100.0);
            }
            if let Some(speed) = number(speed) {
                text += &format!(" · {:.1} MB/s", speed / 1_048_576.0);
            }
            Some(Update::Status(format!("{text} · {title}"), share))
        }
        _ => None,
    }
}

fn explain(error: &str) -> String {
    let e = error.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| e.contains(w));
    let text = if has(&["private video"]) {
        "Το βίντεο είναι ιδιωτικό."
    } else if has(&["confirm your age"]) {
        "Το βίντεο έχει περιορισμό ηλικίας και δεν κατεβαίνει."
    } else if has(&["not a bot"]) {
        "Το YouTube ζητά επιβεβαίωση ότι δεν είσαι ρομπότ. Δοκίμασε αργότερα."
    } else if has(&["video unavailable", "not available"]) {
        "Το βίντεο δεν είναι διαθέσιμο."
    } else if has(&["no space left"]) {
        "Δεν υπάρχει αρκετός χώρος στον δίσκο."
    } else if has(&["getaddrinfo", "timed out", "unable to download"]) {
        "Πρόβλημα σύνδεσης στο διαδίκτυο. Δοκίμασε ξανά."
    } else {
        return error.trim_start_matches("ERROR:").trim().into();
    };
    text.into()
}

/// The folder of Windows for downloads, wherever the user has moved it.
pub fn usual_folder() -> PathBuf {
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath};
    let mut path = std::ptr::null_mut();
    // SAFETY: on success the path is a string that ends in a zero; it is ours to free either way.
    let found = unsafe {
        let result = SHGetKnownFolderPath(&FOLDERID_Downloads, 0, std::ptr::null_mut(), &mut path);
        let found = (result == 0 && !path.is_null()).then(|| {
            let length = (0..).take_while(|&i| *path.add(i) != 0).count();
            String::from_utf16_lossy(std::slice::from_raw_parts(path, length))
        });
        CoTaskMemFree(path.cast());
        found
    };
    found.map(PathBuf::from).unwrap_or_else(|| std::env::home_dir().unwrap_or_default().join("Downloads"))
}

pub fn show_folder(folder: &Path) {
    if let Err(e) = Command::new("explorer.exe").arg(folder).spawn() {
        eprintln!("explorer: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(url: &str, whole: bool) -> Option<(String, bool)> {
        Target::of(url).map(|t| t.address(whole))
    }

    #[test]
    fn finds_what_a_page_shows() {
        let video = Some(("https://www.youtube.com/watch?v=aqz-KE-bpKQ".to_string(), false));
        for url in [
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
            "https://www.youtube.com/watch?app=desktop&v=aqz-KE-bpKQ&t=10s#x",
            "https://www.youtube.com/shorts/aqz-KE-bpKQ",
            "https://www.youtube.com/live/aqz-KE-bpKQ?feature=share",
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ&list=RDaqz-KE-bpKQ&start_radio=1",
        ] {
            assert_eq!(address(url, true), video, "{url}");
        }
        let both = "https://www.youtube.com/watch?v=aqz-KE-bpKQ&list=PL12&index=2";
        assert!(Target::of(both).unwrap().has_both());
        assert_eq!(address(both, false), video);
        let list = Some(("https://www.youtube.com/playlist?list=PL12".to_string(), true));
        assert_eq!(address(both, true), list);
        assert_eq!(address("https://www.youtube.com/playlist?list=PL12", false), list);
    }

    #[test]
    fn other_pages_have_nothing_to_save() {
        for url in [
            "https://www.youtube.com/",
            "https://www.youtube.com/results?search_query=watch",
            "https://www.youtube.com/@channel/videos",
            "https://www.youtube.com/watch?v=",
            "https://www.youtube.com/watch?v=a%22b",
            "https://www.youtube.com/playlist?list=WL",
            "https://accounts.google.com/watch?v=aqz-KE-bpKQ",
        ] {
            assert_eq!(Target::of(url), None, "{url}");
        }
    }

    #[test]
    fn reads_progress() {
        let line = "kplayer\tdownload\t50\t200\t2097152.0\tnone\t2\t9\tΤίτλος\tμε κενό";
        let Some(Update::Status(text, share)) = read_line(line) else { panic!() };
        assert_eq!((text.as_str(), share), ("2/9 · Ήχος 25% · 2.0 MB/s · Τίτλος\tμε κενό", Some(0.25)));
        let Some(Update::Status(text, share)) = read_line("kplayer\tdownload\t50\tNA\tNA\tavc1\tNA\tNA\tΑ") else { panic!() };
        assert_eq!((text.as_str(), share), ("Βίντεο · Α", None));
        assert!(matches!(read_line("kplayer\tfile\tD:\\Α.mp4"), Some(Update::File(f)) if f == Path::new("D:\\Α.mp4")));
        assert!(read_line("[download] 5%").is_none());
        assert!(read_line("kplayer\twork\tMoveFiles").is_none());
    }

    #[test]
    fn finds_checksums() {
        let sum = "4ECF269cf8d492df9a1e5c8b52658a2b531bb18cb7739045229707fa3d8c76b6";
        let list = format!("{}  yt-dlp\n{sum}  yt-dlp.exe\r\nxx  yt-dlp_x86.exe\n", "0".repeat(64));
        assert_eq!(checksum(&list, "yt-dlp.exe"), Some(sum.to_lowercase()));
        assert_eq!(checksum(&list, "yt-dlp_x86.exe"), None);
        assert_eq!(checksum("<html>", "yt-dlp.exe"), None);
    }

    #[test]
    fn takes_ffmpeg_out_of_its_package() {
        let dir = std::env::temp_dir().join(format!("kplayer-unpack-{}", std::process::id()));
        let inside = dir.join("imageio_ffmpeg").join("binaries");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::write(inside.join("ffmpeg-win-x86_64-v7.1.exe"), "program").unwrap();
        std::fs::write(inside.join("README.md"), "other").unwrap();
        let package = dir.join("package.zip");
        let tar = Command::new(r"C:\Windows\System32\tar.exe").current_dir(&dir).args(["-a", "-cf", "package.zip", "imageio_ffmpeg"]).status();
        assert!(tar.unwrap().success());
        let ffmpeg = dir.join("ffmpeg.exe");
        unpack(&package, &ffmpeg).unwrap();
        assert_eq!(std::fs::read_to_string(&ffmpeg).unwrap(), "program");
        assert!(!dir.join("ffmpeg.new").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn stopping_ends_what_was_started() {
        // It would take half a minute by itself, in a program started by another.
        let args: Vec<OsString> = ["/c", "ping -n 30 127.0.0.1"].map(Into::into).into();
        let job = Job { stop: Arc::default(), running: Arc::default() };
        let (stop, running) = (job.stop.clone(), job.running.clone());
        let started = std::time::Instant::now();
        let work = std::thread::spawn(move || run(Path::new("cmd.exe"), &args, &stop, &running, &|_| {}));
        std::thread::sleep(Duration::from_millis(700));
        drop(job);
        assert!(work.join().unwrap().is_err());
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
