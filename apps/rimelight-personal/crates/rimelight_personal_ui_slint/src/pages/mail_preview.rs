//! Attachment previews for the Mail page.
//!
//! The type of a downloaded file comes from its magic bytes. The file name's extension is only a hint, used where the
//! bytes alone are not enough (raw MPEG and ADTS audio). Pictures the app's decoder reads (PNG, JPEG, WebP, GIF, BMP and
//! ICO) are decoded off the event loop, after their header is checked against a pixel limit. Text is UTF-8 and is cut at
//! 1 MB. HTML and SVG are only ever shown as text. Audio and video play through `rimelight_media::Player` on desktop
//! (from a private temporary file); the web shows the player's "not available" message, as the old viewer did.
//! Nothing is ever opened with another program, and no file name or content is logged.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use mail_ui::{MailController, MailView};
use rimelight_media::{MediaError, Player, PlayerOptions};
use slint::{
    ComponentHandle as _, Image, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode,
};

use crate::AppWindow;
use crate::generated::MailState;

use mail_ui::preview::{
    Kind, check_pixels, detect, extension_hint, is_preview_file_name, temp_file_name, text_preview,
};

/// The prefix of every temporary file this app writes. Start-up cleanup removes only files with this prefix.
pub(crate) const FILE_PREFIX: &str = "rimelight-preview-";
/// The folder under the system temporary directory that holds this app's preview files.
pub(crate) const PREVIEW_DIR: &str = "rimelight-personal-preview";

/// What a downloaded file turned into. Built on the download's thread, so it holds no UI types.
#[derive(Debug)]
pub(crate) enum Outcome {
    /// A decoded picture, straight RGBA.
    Image {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    /// Text to show (already cut to the limit, with its note).
    Text(String),
    /// Audio or video, written to a private temporary file for the player.
    Media { path: PathBuf, video: bool },
    /// A type this app does not preview (Save still works).
    Unsupported,
    /// A reason shown to the person.
    Failed(String),
}

/// A download after it was classified. `bytes` are kept for Save and are wiped when the preview closes.
#[derive(Debug)]
pub(crate) struct Loaded {
    pub filename: String,
    pub bytes: Vec<u8>,
    pub outcome: Outcome,
}

/// Decodes a picture. The header's size is checked against `MAX_PIXELS` before the pixels are decoded.
pub(crate) fn decode_image(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let (width, height) = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .into_dimensions()
        .map_err(|e| e.to_string())?;
    check_pixels(width, height)?;
    let picture = rimelight_picture::load_bytes(bytes)?;
    Ok((picture.w, picture.h, picture.rgba))
}

/// Classifies and prepares downloaded bytes. Runs on the download's thread (decoding is slow).
pub(crate) fn load_attachment(filename: String, bytes: Vec<u8>) -> Loaded {
    let kind = detect(&bytes, &extension_hint(&filename));
    let outcome = if kind == Kind::Text {
        match text_preview(&bytes) {
            Some(text) => Outcome::Text(text),
            None => Outcome::Unsupported,
        }
    } else if kind.is_image() {
        match decode_image(&bytes) {
            Ok((width, height, rgba)) => Outcome::Image {
                width,
                height,
                rgba,
            },
            Err(e) => Outcome::Failed(e),
        }
    } else if kind.is_audio() || kind.is_video() {
        media_outcome(&bytes, kind)
    } else {
        Outcome::Unsupported
    };
    Loaded {
        filename,
        bytes,
        outcome,
    }
}

/// The folder for preview files, under the system temporary directory.
fn preview_dir() -> PathBuf {
    std::env::temp_dir().join(PREVIEW_DIR)
}

/// Creates a new file that no one else can read, and never follows a link: `create_new` fails on an existing path,
/// symlinks included.
fn create_private(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// Writes `bytes` to a new file in the preview folder, named by a random id and the type's fixed extension. Returns
/// its path. The file is removed again if the write fails.
pub(crate) fn write_temp(bytes: &[u8], ext: &str) -> Result<PathBuf, String> {
    use std::io::Write;
    let dir = preview_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // A link in place of the folder is refused, not followed.
    let meta = std::fs::symlink_metadata(&dir).map_err(|e| e.to_string())?;
    if !meta.file_type().is_dir() {
        return Err("The preview folder could not be used.".to_owned());
    }
    let random = uuid::Uuid::new_v4().simple().to_string();
    let path = dir.join(temp_file_name(FILE_PREFIX, &random, ext));
    let mut file = create_private(&path).map_err(|e| e.to_string())?;
    if let Err(e) = file.write_all(bytes) {
        drop(file);
        let _ = std::fs::remove_file(&path);
        return Err(e.to_string());
    }
    Ok(path)
}

/// Audio and video: on desktop, a temporary file for the player. The web has no player and shows the player's
/// "not available" message, as the old viewer did.
fn media_outcome(bytes: &[u8], kind: Kind) -> Outcome {
    if cfg!(target_arch = "wasm32") {
        return Outcome::Failed(MediaError::Unsupported.to_string());
    }
    match write_temp(bytes, kind.extension()) {
        Ok(path) => Outcome::Media {
            path,
            video: kind.is_video(),
        },
        Err(e) => Outcome::Failed(e),
    }
}

/// The player's settings for previews: frames scaled to fit 960 x 540, with sound.
pub(crate) fn player_options() -> PlayerOptions {
    PlayerOptions {
        max_width: 960,
        max_height: 540,
        audio: true,
    }
}

/// The open player and the temporary file it reads. The file is removed only after the player is dropped.
pub(crate) struct Playing {
    pub player: Player,
    pub path: PathBuf,
}

/// Removes this app's leftover preview files (after a crash). Only regular files that carry the exact prefix, in the
/// app's own folder. Links are never followed or removed.
pub(crate) fn remove_stale_files() {
    let Ok(entries) = std::fs::read_dir(preview_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if is_preview_file_name(FILE_PREFIX, name)
            && matches!(entry.file_type(), Ok(t) if t.is_file())
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The frame interval while a preview is open (about 60 frames a second).
const FRAME_INTERVAL: Duration = Duration::from_millis(16);

/// The window-side state of the one open preview. Only the event loop touches it.
#[derive(Default)]
struct Session {
    open: bool,
    /// Bumped on every open and close. A download that finishes with another number is ignored.
    generation: u64,
    /// True once the bytes are downloaded (Save needs them).
    ready: bool,
    filename: String,
    bytes: Vec<u8>,
    /// Kept across previews while the app is open.
    volume: f32,
    error_shown: bool,
    /// The last position, length and play state written to the window (skips unchanged updates).
    last: Option<(i32, i32, bool)>,
    playing: Option<Playing>,
}

thread_local! {
    static SESSION: RefCell<Session> = RefCell::new(Session {
        volume: 1.0,
        ..Session::default()
    });
}

/// Everything `Preview` shares with the window's callbacks. Callbacks hold it weakly through `alive`.
struct Inner {
    ui: slint::Weak<AppWindow>,
    timer: Timer,
    alive: Cell<bool>,
}

/// The attachment preview of the Mail page. Keep it alive as long as the window; dropping it closes any open preview
/// and stops its callbacks.
pub struct Preview {
    inner: Rc<Inner>,
}

impl Preview {
    /// Closes the preview: stops playback, drops the player, removes its temporary file, wipes the bytes and clears
    /// the picture. Safe to call more than once.
    pub fn close(&self) {
        close_preview(&self.inner);
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.inner.alive.set(false);
        close_preview(&self.inner);
    }
}

/// Connects the Mail page's preview callbacks to `ui`. `save` gets the file name and the downloaded bytes when Save is
/// pressed. Call once, on the event loop thread, when the window is built.
pub fn wire(
    ui: &AppWindow,
    controller: MailController,
    save: Rc<dyn Fn(String, Vec<u8>)>,
) -> Preview {
    if !cfg!(target_arch = "wasm32") {
        remove_stale_files();
    }
    let inner = Rc::new(Inner {
        ui: ui.as_weak(),
        timer: Timer::default(),
        alive: Cell::new(true),
    });
    let state = ui.global::<MailState>();

    let (i, c) = (inner.clone(), controller.clone());
    state.on_attachment_previewed(move |message_id, id| {
        if i.alive.get() {
            open_preview(&i, &c, message_id.as_str(), id.as_str());
        }
    });

    let i = inner.clone();
    state.on_preview_closed(move || {
        if i.alive.get() {
            close_preview(&i);
        }
    });

    let i = inner.clone();
    state.on_preview_saved(move || {
        if !i.alive.get() {
            return;
        }
        let saved = SESSION.with(|cell| {
            let s = cell.borrow();
            s.ready.then(|| (s.filename.clone(), s.bytes.clone()))
        });
        if let Some((name, bytes)) = saved {
            (*save)(name, bytes);
        }
    });

    let i = inner.clone();
    state.on_preview_play_toggled(move || {
        if !i.alive.get() {
            return;
        }
        SESSION.with(|cell| {
            if let Some(media) = cell.borrow().playing.as_ref() {
                if media.player.is_playing() {
                    media.player.pause();
                } else {
                    media.player.play();
                }
            }
        });
    });

    let i = inner.clone();
    state.on_preview_seeked(move |ms| {
        if !i.alive.get() {
            return;
        }
        SESSION.with(|cell| {
            if let Some(media) = cell.borrow().playing.as_ref() {
                media.player.seek(ms.max(0) as u64);
            }
        });
    });

    let i = inner.clone();
    state.on_preview_volume_changed(move |v| {
        if !i.alive.get() {
            return;
        }
        let v = v.clamp(0.0, 1.0);
        SESSION.with(|cell| {
            let mut s = cell.borrow_mut();
            s.volume = v;
            if let Some(media) = s.playing.as_ref() {
                media.player.set_volume(v);
            }
        });
    });

    Preview { inner }
}

/// Starts a preview: opens the dialog in its loading state, then downloads the attachment. A result that arrives after
/// a close or another open is ignored.
fn open_preview(inner: &Inner, controller: &MailController, message_id: &str, id: &str) {
    close_preview(inner);
    let Some(ui) = inner.ui.upgrade() else {
        return;
    };
    let view: MailView = controller.view();
    let title = view
        .messages
        .iter()
        .flat_map(|m| m.attachments.iter())
        .find(|a| a.id == id)
        .map(|a| a.name.clone())
        .unwrap_or_else(|| "Attachment".to_owned());

    let (generation, volume) = SESSION.with(|cell| {
        let mut s = cell.borrow_mut();
        s.open = true;
        s.generation = s.generation.wrapping_add(1);
        (s.generation, s.volume)
    });

    let state = ui.global::<MailState>();
    let mut p = state.get_preview();
    p.kind = SharedString::default();
    p.title = SharedString::from(title);
    p.text = SharedString::default();
    p.picture = Image::default();
    p.loading = true;
    p.error = SharedString::default();
    p.playing = false;
    p.position_ms = 0;
    p.duration_ms = 0;
    p.volume = volume;
    state.set_preview(p);
    state.set_preview_open(true);

    let weak = inner.ui.clone();
    inner
        .timer
        .start(TimerMode::Repeated, FRAME_INTERVAL, move || {
            if let Some(ui) = weak.upgrade() {
                tick(&ui);
            }
        });

    let weak = inner.ui.clone();
    controller.attachment_opened(
        message_id,
        id,
        Box::new(move |result| {
            // Classification and decoding happen here, on the download's thread.
            let loaded = match result {
                Ok((name, bytes)) => Ok(load_attachment(name, bytes)),
                Err(e) => Err(if e.message.is_empty() {
                    "Could not download this file.".to_owned()
                } else {
                    e.message
                }),
            };
            let _ = weak.upgrade_in_event_loop(move |ui| finish(&ui, generation, loaded));
        }),
    );
}

/// Shows a download's result on the event loop. A stale result is discarded with its temporary file.
fn finish(ui: &AppWindow, generation: u64, loaded: Result<Loaded, String>) {
    let current = SESSION.with(|cell| {
        let s = cell.borrow();
        s.open && s.generation == generation
    });
    if !current {
        if let Ok(loaded) = loaded {
            discard(loaded);
        }
        return;
    }
    let state = ui.global::<MailState>();
    let loaded = match loaded {
        Ok(loaded) => loaded,
        Err(message) => {
            let mut p = state.get_preview();
            p.loading = false;
            p.error = SharedString::from(message);
            state.set_preview(p);
            return;
        }
    };

    let Loaded {
        filename,
        bytes,
        outcome,
    } = loaded;
    SESSION.with(|cell| {
        let mut s = cell.borrow_mut();
        s.filename = filename.clone();
        s.bytes = bytes;
        s.ready = true;
    });

    let mut p = state.get_preview();
    p.title = SharedString::from(filename);
    p.loading = false;
    p.error = SharedString::default();
    match outcome {
        Outcome::Image {
            width,
            height,
            rgba,
        } => {
            p.kind = "image".into();
            p.picture = picture_image(width, height, &rgba);
        }
        Outcome::Text(text) => {
            p.kind = "text".into();
            p.text = SharedString::from(text);
        }
        Outcome::Unsupported => {
            p.kind = "unsupported".into();
        }
        Outcome::Failed(message) => {
            p.kind = SharedString::default();
            p.error = SharedString::from(message);
        }
        Outcome::Media { path, video } => {
            let kind: &str = if video { "video" } else { "audio" };
            p.kind = kind.into();
            match Player::open(&path, player_options()) {
                Ok(player) => {
                    // The player decides: a file without a picture is audio, even if its bytes said video.
                    let kind: &str = if player.has_video() { "video" } else { "audio" };
                    p.kind = kind.into();
                    let volume = SESSION.with(|cell| cell.borrow().volume);
                    player.set_volume(volume);
                    player.play();
                    p.volume = volume;
                    p.playing = true;
                    p.position_ms = 0;
                    p.duration_ms = player.duration_ms() as i32;
                    SESSION.with(|cell| {
                        cell.borrow_mut().playing = Some(Playing { player, path });
                    });
                }
                Err(e) => {
                    let _ = std::fs::remove_file(&path);
                    p.error = SharedString::from(e.to_string());
                }
            }
        }
    }
    state.set_preview(p);
}

/// Drops a result nobody will show: wipes its bytes and removes its temporary file.
fn discard(loaded: Loaded) {
    let Loaded {
        mut bytes, outcome, ..
    } = loaded;
    wipe(&mut bytes);
    if let Outcome::Media { path, .. } = outcome {
        let _ = std::fs::remove_file(path);
    }
}

fn wipe(bytes: &mut Vec<u8>) {
    bytes.fill(0);
    bytes.clear();
}

/// Closes whatever is open. The player is dropped before its file is removed (Windows keeps open files locked).
fn close_preview(inner: &Inner) {
    inner.timer.stop();
    let playing = SESSION.with(|cell| {
        let mut s = cell.borrow_mut();
        s.open = false;
        s.ready = false;
        s.generation = s.generation.wrapping_add(1);
        s.filename.clear();
        wipe(&mut s.bytes);
        s.error_shown = false;
        s.last = None;
        s.playing.take()
    });
    if let Some(Playing { player, path }) = playing {
        // Its own block, so the player closes here on every platform (off Windows it is a stand-in with no `Drop`).
        {
            let _closing = player;
        }
        let _ = std::fs::remove_file(path);
    }
    if let Some(ui) = inner.ui.upgrade() {
        let state = ui.global::<MailState>();
        state.set_preview_open(false);
        let mut p = state.get_preview();
        p.kind = SharedString::default();
        p.title = SharedString::default();
        p.text = SharedString::default();
        p.picture = Image::default();
        p.loading = false;
        p.error = SharedString::default();
        p.playing = false;
        p.position_ms = 0;
        p.duration_ms = 0;
        state.set_preview(p);
    }
}

/// Runs every 16 ms while a preview is open: the newest video frame, and the position, length and play state. A
/// player error is shown once, and pauses playback.
fn tick(ui: &AppWindow) {
    struct Update {
        frame: Option<Image>,
        position: i32,
        duration: i32,
        playing: bool,
        changed: bool,
        error: Option<String>,
    }
    let update = SESSION.with(|cell| {
        let mut s = cell.borrow_mut();
        if !s.open {
            return None;
        }
        let error_shown = s.error_shown;
        let mut new_error = None;
        let update = {
            let media = s.playing.as_mut()?;
            let frame = media
                .player
                .take_frame()
                .map(|f| f.picture.into_slint_image());
            if !error_shown && let Some(e) = media.player.error() {
                media.player.pause();
                new_error = Some(e);
            }
            let position = media.player.position_ms() as i32;
            let duration = media.player.duration_ms() as i32;
            let playing = media.player.is_playing();
            Update {
                frame,
                position,
                duration,
                playing,
                changed: false,
                error: None,
            }
        };
        let changed = s.last != Some((update.position, update.duration, update.playing));
        s.last = Some((update.position, update.duration, update.playing));
        if new_error.is_some() {
            s.error_shown = true;
        }
        Some(Update {
            changed,
            error: new_error,
            ..update
        })
    });
    let Some(update) = update else {
        return;
    };
    if update.frame.is_none() && !update.changed && update.error.is_none() {
        return;
    }
    let state = ui.global::<MailState>();
    let mut p = state.get_preview();
    if let Some(frame) = update.frame {
        p.picture = frame;
    }
    p.position_ms = update.position;
    p.duration_ms = update.duration;
    p.playing = update.playing;
    if let Some(e) = update.error {
        p.error = SharedString::from(e);
    }
    state.set_preview(p);
}

/// A decoded picture as a Slint image (the bytes are copied into a shared buffer on the event loop).
fn picture_image(width: u32, height: u32, rgba: &[u8]) -> Image {
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(width, height);
    let bytes = buffer.make_mut_bytes();
    if bytes.len() == rgba.len() {
        bytes.copy_from_slice(rgba);
    }
    Image::from_rgba8(buffer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn one_pixel_png() -> Vec<u8> {
        let mut png = Vec::new();
        image::ImageEncoder::write_image(
            image::codecs::png::PngEncoder::new(&mut png),
            &[0, 0, 0, 255],
            1,
            1,
            image::ExtendedColorType::Rgba8,
        )
        .expect("encode");
        png
    }

    #[test]
    fn a_small_png_decodes() {
        let (w, h, rgba) = decode_image(&one_pixel_png()).expect("decodes");
        assert_eq!((w, h), (1, 1));
        assert_eq!(rgba.len(), 4);
    }

    #[test]
    fn a_header_claiming_too_many_pixels_is_refused_before_decoding() {
        // The IHDR width and height become 10000 x 10000 (100 megapixels) with a fresh CRC.
        let mut png = one_pixel_png();
        png[16..20].copy_from_slice(&10_000u32.to_be_bytes());
        png[20..24].copy_from_slice(&10_000u32.to_be_bytes());
        let crc = crc32(&png[12..29]);
        png[29..33].copy_from_slice(&crc.to_be_bytes());
        let err = decode_image(&png).expect_err("refused");
        assert!(err.contains("too large"), "{err}");
    }

    #[test]
    fn html_named_png_loads_as_text() {
        let loaded = load_attachment("evil.png".to_owned(), b"<h1>hi</h1>".to_vec());
        assert!(matches!(loaded.outcome, Outcome::Text(ref t) if t == "<h1>hi</h1>"));
    }
}
