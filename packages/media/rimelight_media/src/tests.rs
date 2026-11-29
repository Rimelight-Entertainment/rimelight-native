//! Tests against the 2 s fixture clip (160x90, 10 fps, AAC stereo) and the shared samples in
//! `packages/media/samples/`. They need no audio device.

use std::path::Path;
use std::time::{Duration, Instant};

use crate::engine::{export, player as engine_player};
use crate::{Player, PlayerOptions, VideoFrame, poster, probe};

fn clip() -> &'static Path {
    Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/clip.mp4"
    ))
}

fn sample(name: &str) -> std::path::PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../samples")).join(name)
}

fn silent_player(max: u32) -> Player {
    let options = PlayerOptions {
        max_width: max,
        max_height: max,
        audio: false,
    };
    Player::open(clip(), options).expect("the fixture opens")
}

/// Calls `take_frame` every 10 ms until `done` returns true for a frame or the time runs out.
fn pump_until(
    player: &Player,
    limit: Duration,
    mut done: impl FnMut(&VideoFrame) -> bool,
) -> Option<VideoFrame> {
    let start = Instant::now();
    while start.elapsed() < limit {
        if let Some(frame) = player.take_frame()
            && done(&frame)
        {
            return Some(frame);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

#[test]
fn probe_reads_the_clip() {
    let info = probe(clip()).expect("probe");
    assert_eq!((info.width, info.height), (160, 90));
    assert!(
        (1900..=2100).contains(&info.duration_ms),
        "duration {} ms",
        info.duration_ms
    );
    assert!(info.has_audio);
    assert_eq!(info.mime, "video/mp4");
}

/// The sound-only samples in `packages/media/samples` (no picture stream).
const AUDIO_ONLY: &[&str] = &[
    "sample.mp3",
    "sample.m4a",
    "sample.flac",
    "sample.wav",
    "sample.ogg",
    "sample.aac",
];

#[test]
fn probe_media_reads_sound_only_files() {
    for name in AUDIO_ONLY {
        let info = crate::probe_media(&sample(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!((info.width, info.height), (0, 0), "{name}");
        assert!(info.duration_ms > 0, "{name} has no length");
        assert!(info.has_audio, "{name} has no sound");
        assert!(info.mime.starts_with("audio/"), "{name}: {}", info.mime);
        // The video-only probe still refuses these.
        assert_eq!(
            probe(&sample(name)),
            Err(crate::MediaError::NoVideo),
            "{name}"
        );
    }
}

#[test]
fn sound_only_file_with_sound_off_is_refused() {
    let options = PlayerOptions {
        max_width: 960,
        max_height: 540,
        audio: false,
    };
    assert_eq!(
        Player::open(&sample("sample.mp3"), options).err(),
        Some(crate::MediaError::NoSound)
    );
}

#[test]
fn sound_only_file_plays_from_its_audio_clock() {
    let options = PlayerOptions {
        max_width: 960,
        max_height: 540,
        audio: true,
    };
    let path = sample("sample.wav");
    let player = match Player::open(&path, options) {
        Ok(player) => player,
        // A machine with no sound device must say so, not play silently.
        Err(crate::MediaError::NoOutput) => return,
        Err(e) => panic!("sample.wav: {e}"),
    };
    assert!(!player.has_video(), "sound only");
    assert!(player.duration_ms() > 0);
    player.play();
    let start = Instant::now();
    while player.position_ms() < 200 && start.elapsed() < Duration::from_secs(5) {
        assert!(player.take_frame().is_none(), "no frames for sound only");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(player.position_ms() >= 200, "the audio clock did not move");
    player.pause();
    let paused_at = player.position_ms();
    std::thread::sleep(Duration::from_millis(150));
    assert!(
        player.position_ms() <= paused_at + 50,
        "pause did not stop the clock"
    );
    player.seek(0);
    assert!(player.position_ms() < 200, "seek did not move back");
}

#[test]
fn poster_is_scaled_and_has_a_picture() {
    let picture = poster(clip(), 0.5, 64).expect("poster");
    assert_eq!((picture.width, picture.height), (64, 36));
    let bytes = picture.bytes();
    assert_eq!(bytes.len(), 64 * 36 * 4);
    let first = &bytes[..4];
    assert!(
        bytes.as_chunks::<4>().0.iter().any(|px| px != first),
        "the poster is one flat colour"
    );
}

#[test]
fn player_plays_frames_in_order_without_audio() {
    let player = silent_player(80);
    player.play();
    let mut frames = Vec::new();
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(1500) {
        if let Some(frame) = player.take_frame() {
            frames.push(frame);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(frames.len() >= 5, "only {} frames arrived", frames.len());
    assert!(
        frames.windows(2).all(|w| w[0].pts_ms < w[1].pts_ms),
        "frame times do not increase"
    );
    // Aspect 16:9 at 80 px wide gives 45 px high, but sides must be even, so 44.
    assert!(
        frames
            .iter()
            .all(|f| (f.picture.width, f.picture.height) == (80, 44))
    );
    assert!(
        player.position_ms() > 500,
        "position {} ms",
        player.position_ms()
    );
}

#[test]
fn seek_while_playing_jumps_forward() {
    let player = silent_player(80);
    player.play();
    std::thread::sleep(Duration::from_millis(300));
    player.seek(1500);
    let frame =
        pump_until(&player, Duration::from_secs(4), |_| true).expect("a frame after the seek");
    assert!(
        frame.pts_ms >= 1400,
        "first frame after seek was at {} ms",
        frame.pts_ms
    );
}

#[test]
fn playing_to_the_end_sets_ended() {
    let player = silent_player(80);
    player.play();
    let start = Instant::now();
    while !player.ended() {
        assert!(
            start.elapsed() < Duration::from_secs(4),
            "playback did not end"
        );
        let _ = player.take_frame();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!player.is_playing());
}

// ── Trim ───────────────────────────────────────────────────────────────────────

#[test]
fn trim_produces_a_readable_clip() {
    let input = sample("sample.mkv");
    let output = std::env::temp_dir().join("rimelight_media_test_trim.mkv");
    let _ = std::fs::remove_file(&output);
    export::trim(&input, &output, 1_000, 3_000).expect("trim");
    let info = engine_player::probe(&output).expect("trimmed file is readable");
    // A 2 s slice from a 1 s start should land between 1.5 s and 2.5 s.
    assert!(
        (1_500..=2_500).contains(&info.duration_ms),
        "trimmed duration {} ms is out of range",
        info.duration_ms
    );
}

// ── Codec coverage ─────────────────────────────────────────────────────────────

/// Video formats: probe succeeds and `frame_at` returns a non-trivial picture.
#[test]
fn video_codecs_open_and_yield_a_frame() {
    const VIDEO_EXTS: &[&str] = &[
        "mkv", "mp4", "mov", "avi", "mpg", "ogv", "wmv", "webm", "flv", "3gp",
    ];
    let samples_dir = sample("");
    let mut files: Vec<_> = std::fs::read_dir(&samples_dir)
        .expect("samples dir")
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|x| x.to_str())
                .is_some_and(|x| VIDEO_EXTS.contains(&x.to_ascii_lowercase().as_str()))
        })
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no video sample files found");
    let mut failures = Vec::new();
    for f in &files {
        let name = f
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        match engine_player::frame_at(f, 500) {
            Ok(frame) => assert!(
                frame.width > 0 && frame.height > 0,
                "{name}: frame has zero size"
            ),
            Err(e) => failures.push(format!("{name}: {e}")),
        }
    }
    assert!(
        failures.is_empty(),
        "video codec failures:\n{}",
        failures.join("\n")
    );
}

/// Audio formats: probe succeeds and at least one audio sample can be decoded.
#[test]
fn audio_codecs_open_and_decode_samples() {
    use ffmpeg_next as ff;
    const AUDIO_EXTS: &[&str] = &[
        "mp3", "flac", "wav", "ogg", "oga", "opus", "m4a", "aac", "wma", "ac3",
    ];
    let samples_dir = sample("");
    let mut files: Vec<_> = std::fs::read_dir(&samples_dir)
        .expect("samples dir")
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|x| x.to_str())
                .is_some_and(|x| AUDIO_EXTS.contains(&x.to_ascii_lowercase().as_str()))
        })
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no audio sample files found");
    let mut failures = Vec::new();
    for f in &files {
        let name = f
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        match decode_some_audio(f) {
            Ok(n) => assert!(n > 0, "{name}: decoded 0 samples"),
            Err(e) => failures.push(format!("{name}: {e}")),
        }
    }
    assert!(
        failures.is_empty(),
        "audio codec failures:\n{}",
        failures.join("\n")
    );

    fn decode_some_audio(path: &std::path::Path) -> Result<usize, String> {
        let mut ictx = engine_player::open_input(path)?;
        let (idx, ctx) = {
            let st = ictx
                .streams()
                .best(ff::media::Type::Audio)
                .ok_or("no audio track")?;
            (
                st.index(),
                ff::codec::context::Context::from_parameters(st.parameters())
                    .map_err(|e| e.to_string())?,
            )
        };
        let mut dec = ctx.decoder().audio().map_err(|e| e.to_string())?;
        let mut frame = ff::frame::Audio::empty();
        let mut total = 0usize;
        for (st, pkt) in ictx.packets() {
            if st.index() != idx {
                continue;
            }
            dec.send_packet(&pkt).map_err(|e| e.to_string())?;
            while dec.receive_frame(&mut frame).is_ok() {
                total += frame.samples();
            }
            if total > 48_000 {
                break;
            }
        }
        if total == 0 {
            Err("no samples decoded".into())
        } else {
            Ok(total)
        }
    }
}
