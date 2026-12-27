//! Makes small videos in many formats and plays each one with the real libmpv from `vendor/mpv`.

use kplayer_mpv::{Event, Mpv};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Ending, container, codec of the picture and of the sound (none where it is empty).
const FORMATS: [(&str, &str, &str, &str); 35] = [
    ("mkv", "matroska", "libx265", "flac"),
    ("mk3d", "matroska", "libx264", "eac3"),
    ("webm", "webm", "libvpx-vp9", "libopus"),
    ("vp8.webm", "webm", "libvpx", "libvorbis"),
    ("mp4", "mp4", "libx264", "aac"),
    ("av1.mp4", "mp4", "libsvtav1", "aac"),
    ("m4v", "mp4", "mpeg4", "aac"),
    ("mov", "mov", "prores_ks", "pcm_s16le"),
    ("qt", "mov", "qtrle", "pcm_s16le"),
    ("mjpeg.mov", "mov", "mjpeg", "alac"),
    ("avi", "avi", "mpeg4", "libmp3lame"),
    ("divx", "avi", "msmpeg4", "ac3"),
    ("huff.avi", "avi", "huffyuv", "pcm_s16le"),
    ("cinepak.avi", "avi", "cinepak", "adpcm_ms"),
    ("wmv", "asf", "wmv2", "wmav2"),
    ("asf", "asf", "wmv1", "wmav1"),
    ("flv", "flv", "flv", "libmp3lame"),
    ("f4v", "f4v", "libx264", "aac"),
    ("ts", "mpegts", "libx264", "ac3"),
    ("m2ts", "mpegts", "libx265", "dca"),
    ("mpg", "mpeg", "mpeg1video", "mp2"),
    ("vob", "vob", "mpeg2video", "ac3"),
    ("m2v", "mpeg2video", "mpeg2video", ""),
    ("ogv", "ogg", "libvpx", "libvorbis"),
    ("3gp", "3gp", "mpeg4", "aac"),
    ("3g2", "3g2", "libx264", "aac"),
    ("rm", "rm", "rv20", "ac3"),
    ("nut", "nut", "ffv1", "pcm_s16le"),
    ("ivf", "ivf", "libvpx", ""),
    ("h264", "h264", "libx264", ""),
    ("hevc", "hevc", "libx265", ""),
    ("mjpeg", "mjpeg", "mjpeg", ""),
    ("y4m", "yuv4mpegpipe", "wrapped_avframe", ""),
    // The name says nothing, or something else than what is inside.
    ("unknown", "matroska", "mpeg4", "aac"),
    ("wrong.avi", "mp4", "libx264", "aac"),
];

fn library() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/mpv/libmpv-2.dll")
}

fn until(mut done: impl FnMut() -> Result<bool, String>) -> Result<(), String> {
    let start = Instant::now();
    while !done()? {
        if start.elapsed() > Duration::from_secs(40) {
            return Err("timed out".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

fn make(out: &str, container: &str, picture: &str, sound: &str) -> Result<(), String> {
    let mut options = vec![("o", out), ("of", container), ("ovc", picture), ("audio-samplerate", "48000"), ("audio-channels", "stereo")];
    // The oldest formats have few sizes, rates and colours.
    let colours = match picture {
        "huffyuv" => "yuv422p",
        "mjpeg" => "yuvj420p",
        _ => "yuv420p",
    };
    let filter = format!("format={colours}");
    if !matches!(picture, "prores_ks" | "qtrle" | "cinepak") {
        options.push(("vf", &filter));
    }
    match sound {
        "" => options.push(("audio", "no")),
        sound => options.extend([("oac", sound), ("audio-files", "av://lavfi:sine=duration=1")]),
    }
    if sound == "dca" {
        options.push(("oacopts", "strict=-2"));
    }
    if picture == "mjpeg" {
        options.push(("ovcopts", "strict=unofficial"));
    }
    let mpv = Mpv::new(&library(), &options).map_err(|e| e.0)?;
    mpv.command(&["loadfile", "av://lavfi:testsrc2=duration=1:size=352x288:rate=25"]).map_err(|e| e.0)?;
    let (mut loaded, mut said) = (false, String::new());
    until(|| {
        for event in mpv.poll_events() {
            match event {
                Event::FileLoaded => loaded = true,
                Event::Error(line) => said += &line,
                Event::PlaybackFailed(e) => return Err(format!("not made: {e} {said}")),
                _ => {}
            }
        }
        Ok(loaded && mpv.get_bool("idle-active") == Some(true))
    })
}

fn play(path: &str, has_sound: bool) -> Result<(), String> {
    let mpv = Mpv::new(&library(), &[("vo", "null"), ("ao", "null"), ("keep-open", "yes")]).map_err(|e| e.0)?;
    mpv.command(&["loadfile", path]).map_err(|e| e.0)?;
    until(|| {
        if let Some(Event::PlaybackFailed(e)) = mpv.poll_events().into_iter().find(|e| matches!(e, Event::PlaybackFailed(_))) {
            return Err(format!("not played: {e}"));
        }
        let moving = mpv.get_f64("time-pos").is_some_and(|t| t > 0.5) || mpv.get_bool("eof-reached") == Some(true);
        Ok(moving && mpv.get_f64("video-params/w") == Some(352.0))
    })?;
    let sound = mpv.get_f64("audio-params/samplerate").is_some();
    if sound == has_sound { Ok(()) } else { Err(format!("sound: {sound}")) }
}

#[test]
fn plays_every_kind_of_video() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("formats");
    std::fs::create_dir_all(&dir).unwrap();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let problems = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| {
                while let Some((name, container, picture, sound)) = FORMATS.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let path = dir.join(format!("δείγμα.{name}"));
                    let _ = std::fs::remove_file(&path);
                    let path = path.to_string_lossy();
                    if let Err(e) = make(&path, container, picture, sound).and_then(|()| play(&path, !sound.is_empty())) {
                        problems.lock().unwrap().push(format!("{name}: {e}"));
                    }
                }
            });
        }
    });
    let problems = problems.into_inner().unwrap();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
