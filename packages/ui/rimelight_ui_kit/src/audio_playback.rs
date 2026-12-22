//! Playback behind the native Audio component (`rimelight_ui/ui/components/audio.slint`). The component draws the player and
//! handles input; this module plays the sound. It is the Media app's own player (`rimelight_media::Player`: FFmpeg decode,
//! cpal output), so there is one engine for every app.
//!
//! Only apps that play sound enable the `audio-playback` feature of this crate, so FFmpeg is not pulled into the others.
//!
//! The app owns the wiring, because the Audio component is an instance, not a global. In the app's window code:
//!
//! - Component callbacks call into [`AudioPlayback`]: `play` → `play()`, `pause` → `pause()`, `seek(t)` → `seek(t)`,
//!   `update-volume(v, m)` → `set_volume(v, m)`, `update-repeat-mode(mode)` → `set_repeat_one(mode == AudioRepeatMode::One)`,
//!   `track-change(index, track)` → `load(path of track.src)`. The component does not report a change of its single-track
//!   `src` prop, so the app loads that `src` itself when it changes.
//! - A timer (about every 50 ms) calls [`AudioPlayback::poll`] and sets the component's `playing`, `current-time` and
//!   `duration` from the result. When `track_ended` is set, the app calls the component's `track-ended()`.
//! - The timer also copies the component's `playback-rate` into [`AudioPlayback::set_speed`] when it changed.
//! - The app does not need to load anything at start: `load` is called from `track-change` or from the app's own open.

use std::path::Path;

use rimelight_media::{MediaError, Player, PlayerOptions};

/// The lowest and highest playback speed, the same range as the Media app's engine.
const MIN_SPEED: f32 = 0.25;
const MAX_SPEED: f32 = 4.0;

/// Frames of a video file are scaled to this size. Audio files have no picture, and the Audio component shows none, so
/// the smallest allowed picture keeps the decoder cheap.
const OPTIONS: PlayerOptions = PlayerOptions {
    max_width: 16,
    max_height: 16,
    audio: true,
};

/// The playback state the component shows, read by [`AudioPlayback::poll`].
#[derive(Debug, Clone, PartialEq)]
pub struct AudioState {
    /// True while the sound plays.
    pub playing: bool,
    /// Playhead position in seconds.
    pub current_time: f32,
    /// Track length in seconds (0 when no track is loaded).
    pub duration: f32,
    /// True once, when the track reaches its end. The app then calls the component's `track-ended()`.
    pub track_ended: bool,
    /// The last decode or output error, if any.
    pub error: Option<String>,
}

/// One track's playback, plus the settings the component owns (volume, mute, speed, repeat). The settings survive a
/// `load`, so changing the track keeps the volume and speed the user chose.
pub struct AudioPlayback {
    player: Option<Player>,
    volume: f32,
    muted: bool,
    speed: f32,
    repeat_one: bool,
    /// The end was already reported to the app, so `poll` reports it once per end.
    reported_end: bool,
}

impl AudioPlayback {
    /// No track loaded, full volume, unmuted, normal speed, no repeat.
    pub fn new() -> Self {
        Self {
            player: None,
            volume: 1.0,
            muted: false,
            speed: 1.0,
            repeat_one: false,
            reported_end: false,
        }
    }

    /// Opens a track (paused, at 0) with the current settings. On error the previous track is gone and nothing plays.
    /// A file with no sound is `MediaError::NoMedia`, and a sound-only file with no output device is `NoOutput`.
    pub fn load(&mut self, path: &Path) -> Result<(), MediaError> {
        self.player = None;
        self.reported_end = false;
        let player = Player::open(path, OPTIONS)?;
        player.set_volume(self.volume);
        player.set_muted(self.muted);
        player.set_speed(self.speed);
        player.set_looping(self.repeat_one);
        self.player = Some(player);
        Ok(())
    }

    /// Drops the loaded track and stops its output.
    pub fn unload(&mut self) {
        self.player = None;
        self.reported_end = false;
    }

    /// Starts or resumes playback. A track that ended starts again from the beginning.
    pub fn play(&mut self) {
        self.reported_end = false;
        if let Some(player) = &self.player {
            player.play();
        }
    }

    /// Pauses playback. The position is kept.
    pub fn pause(&self) {
        if let Some(player) = &self.player {
            player.pause();
        }
    }

    /// Moves the playhead to `seconds` (clamped to the track). Keeps playing or paused as it was.
    pub fn seek(&self, seconds: f32) {
        if let Some(player) = &self.player {
            let ms = (seconds.max(0.0) * 1000.0) as u64;
            player.seek(ms);
        }
    }

    /// Sets the volume (0 to 1) and the mute state, from the component's `update-volume` callback.
    pub fn set_volume(&mut self, volume: f32, muted: bool) {
        self.volume = volume.clamp(0.0, 1.0);
        self.muted = muted;
        if let Some(player) = &self.player {
            player.set_volume(self.volume);
            player.set_muted(self.muted);
        }
    }

    /// Sets the playback speed (0.25 to 4). The sound keeps its pitch.
    pub fn set_speed(&mut self, rate: f32) {
        self.speed = rate.clamp(MIN_SPEED, MAX_SPEED);
        if let Some(player) = &self.player {
            player.set_speed(self.speed);
        }
    }

    /// Repeat one: the engine loops the track itself, so it never reports an end. Repeat all and repeat off are the
    /// component's job: its `track-ended()` steps through the playlist or stops.
    pub fn set_repeat_one(&mut self, on: bool) {
        self.repeat_one = on;
        if let Some(player) = &self.player {
            player.set_looping(on);
        }
    }

    /// The state to show. Call from the app's timer. It also drains decoded frames, which the engine needs to detect the
    /// end of a track.
    pub fn poll(&mut self) -> AudioState {
        let Some(player) = &self.player else {
            return AudioState {
                playing: false,
                current_time: 0.0,
                duration: 0.0,
                track_ended: false,
                error: None,
            };
        };
        let _ = player.take_frame();
        let ended = player.ended();
        let track_ended = ended && !self.reported_end;
        self.reported_end = ended;
        AudioState {
            playing: player.is_playing(),
            current_time: player.position_ms() as f32 / 1000.0,
            duration: player.duration_ms() as f32 / 1000.0,
            track_ended,
            error: player.error(),
        }
    }
}

impl Default for AudioPlayback {
    fn default() -> Self {
        Self::new()
    }
}
