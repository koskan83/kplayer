//! Exercises the real libmpv from `vendor/mpv`, without opening a window.

use kplayer_mpv::{Event, Mpv};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn library() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/mpv/libmpv-2.dll")
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(20), "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Encodes a 20 s clip with a picture and a silent audio track.
fn make_sample(out: &Path) {
    let mpv = Mpv::new(
        &library(),
        &[
            ("o", &out.to_string_lossy()),
            ("of", "matroska"),
            ("ovc", "mpeg4"),
            ("oac", "aac"),
            ("audio-files", "av://lavfi:sine=duration=20,volume=0"),
        ],
    )
    .unwrap();
    mpv.command(&["loadfile", "av://lavfi:testsrc2=duration=20:size=640x360:rate=24"]).unwrap();
    let mut loaded = false;
    wait("encoding", || {
        for e in mpv.poll_events() {
            match e {
                Event::FileLoaded => loaded = true,
                other => panic!("{other:?}"),
            }
        }
        loaded && mpv.get_bool("idle-active") == Some(true)
    });
}

#[test]
fn plays_seeks_and_reads_windows_greek_subtitles() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let video = dir.join("sample.mkv");
    make_sample(&video);
    // "Καλημέρα" in Windows-1253, as found in old .srt files.
    let mut srt = b"1\r\n00:00:00,000 --> 00:00:19,000\r\n".to_vec();
    srt.extend([0xCA, 0xE1, 0xEB, 0xE7, 0xEC, 0xDD, 0xF1, 0xE1]);
    srt.extend(b"\r\n\r\n");
    std::fs::write(dir.join("sample.el.srt"), srt).unwrap();

    let mpv = Mpv::new(
        &library(),
        &[
            ("vo", "null"),
            ("ao", "null"),
            ("pause", "yes"),
            ("sub-auto", "fuzzy"),
            ("slang", "el"),
            ("sub-codepage", "cp1253"),
        ],
    )
    .unwrap();
    mpv.command(&["loadfile", &video.to_string_lossy()]).unwrap();
    wait("load", || mpv.poll_events().contains(&Event::FileLoaded));
    let duration = mpv.get_f64("duration").unwrap();
    assert!((19.0..21.0).contains(&duration), "duration {duration}");
    assert_eq!(mpv.get_string("current-tracks/sub/lang").as_deref(), Some("el"));

    mpv.command(&["seek", "10", "absolute+exact"]).unwrap();
    wait("seek", || mpv.get_f64("time-pos").is_some_and(|t| (t - 10.0).abs() < 0.2));
    wait("subtitle", || mpv.get_string("sub-text").as_deref() == Some("Καλημέρα"));

    mpv.command(&["add", "sub-delay", "0.1"]).unwrap();
    assert!((mpv.get_f64("sub-delay").unwrap() - 0.1).abs() < 1e-6);

    mpv.set("pause", "no").unwrap();
    wait("playing", || mpv.get_f64("time-pos").is_some_and(|t| t > 10.4));

    mpv.command(&["script-message", "kplayer", "επόμενο"]).unwrap();
    wait("message", || mpv.poll_events().contains(&Event::Message(vec!["kplayer".into(), "επόμενο".into()])));

    mpv.command(&["loadfile", "no-such-file.mkv"]).unwrap();
    wait("error event", || {
        mpv.poll_events().iter().any(|e| matches!(e, Event::PlaybackFailed(_)))
    });
}
