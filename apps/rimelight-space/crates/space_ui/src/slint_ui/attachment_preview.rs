//! Attachment previews for Home > Mail (desktop only: web and Android have no player, see `slint_ui/mod.rs`).
//!
//! A port of Rimelight Personal's preview (apps/rimelight-personal/.../pages/mail_preview.rs). The pure rules (type,
//! limits, text, temporary names) are in `mail_ui::preview`, shared with Personal. Pictures decode off the event loop
//! after a pixel check. Audio and video play with `rimelight_media::Player` from a private temporary file, deleted
//! after the player drops. Files are never opened by another program.
//!
//! The download goes through a hook, [`Download`], that the Home area supplies (it asks the live session's Mail
//! controller). A result that arrives after the preview closed, or after the session changed, is ignored.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use mail_ui::preview::{
    Kind, check_pixels, detect, extension_hint, is_preview_file_name, temp_file_name, text_preview,
};
use rimelight_media::{Player, PlayerOptions};
use slint::{
    ComponentHandle as _, Image, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode,
};

use super::{AppWindow, MailState};

/// The prefix of every temporary file this app writes. Start-up cleanup removes only files with this prefix.
const FILE_PREFIX: &str = "rimelight-space-preview-";
/// The folder under the system temporary directory that holds this app's preview files.
const PREVIEW_DIR: &str = "rimelight-space-preview";
/// The frame interval while a preview is open (about 60 frames a second).
const FRAME_INTERVAL: Duration = Duration::from_millis(16);

/// Starts a download of an attachment of the open conversation, through the live session. `done` gets the file name and
/// the bytes, or a message. Returns false when there is no session (then `done` is not called).
pub type Download =
    Rc<dyn Fn(&str, &str, Box<dyn FnOnce(Result<(String, Vec<u8>), String>) + Send>) -> bool>;

/// What a downloaded file turned into. Built on the download's thread.
#[derive(Debug)]
enum Outcome {
    Image {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    Text(String),
    Media {
        path: PathBuf,
        video: bool,
    },
    Unsupported,
    Failed(String),
}

/// A download after classification. `bytes` are kept for Save and wiped when the preview closes.
#[derive(Debug)]
struct Loaded {
    filename: String,
    bytes: Vec<u8>,
    outcome: Outcome,
}

fn decode_image(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let (width, height) = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .into_dimensions()
        .map_err(|e| e.to_string())?;
    check_pixels(width, height)?;
    let picture = rimelight_picture::load_bytes(bytes)?;
    Ok((picture.w, picture.h, picture.rgba))
}

fn load_attachment(filename: String, bytes: Vec<u8>) -> Loaded {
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

fn preview_dir() -> PathBuf {
    std::env::temp_dir().join(PREVIEW_DIR)
}

/// A new file no one else can read. `create_new` never follows a link (it fails on any existing path).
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

/// Writes `bytes` to a new file in the preview folder, named by a random id and the type's fixed extension.
fn write_temp(bytes: &[u8], ext: &str) -> Result<PathBuf, String> {
    use std::io::Write;
    let dir = preview_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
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

fn media_outcome(bytes: &[u8], kind: Kind) -> Outcome {
    match write_temp(bytes, kind.extension()) {
        Ok(path) => Outcome::Media {
            path,
            video: kind.is_video(),
        },
        Err(e) => Outcome::Failed(e),
    }
}

fn player_options() -> PlayerOptions {
    PlayerOptions {
        max_width: 960,
        max_height: 540,
        audio: true,
    }
}

/// The open player and its temporary file. The file is removed only after the player is dropped.
struct Playing {
    player: Player,
    path: PathBuf,
}

/// Removes this app's leftover preview files (after a crash). Only regular files with the exact prefix.
fn remove_stale_files() {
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

/// The window-side state of the one open preview. Only the event loop touches it.
#[derive(Default)]
struct Session {
    open: bool,
    /// Bumped on every open and close. A download that finishes with another number is ignored.
    generation: u64,
    ready: bool,
    filename: String,
    bytes: Vec<u8>,
    /// Kept across previews while the app is open.
    volume: f32,
    error_shown: bool,
    last: Option<(i32, i32, bool)>,
    playing: Option<Playing>,
}

thread_local! {
    static SESSION: RefCell<Session> = RefCell::new(Session {
        volume: 1.0,
        ..Session::default()
    });
    /// The installed preview, so the session driver can close it on sign-out.
    static CURRENT: RefCell<Option<Preview>> = const { RefCell::new(None) };
}

struct Inner {
    ui: slint::Weak<AppWindow>,
    timer: Timer,
    alive: Cell<bool>,
    download: Download,
}

/// The attachment preview of Home > Mail. Dropping it closes any open preview and stops its callbacks.
pub struct Preview {
    inner: Rc<Inner>,
}

impl Preview {
    /// Closes the preview. Safe to call more than once.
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

/// Installs the preview on the window (the event loop thread, once), replacing any earlier one. Call it after the Mail
/// page is wired, so these callbacks replace the page's "next update" notice for the preview events.
pub fn install(ui: &AppWindow, download: Download) {
    remove_stale_files();
    let preview = wire(ui, download);
    CURRENT.with(|cell| {
        let old = cell.borrow_mut().replace(preview);
        drop(old);
    });
}

/// Closes the open preview, if any. The session driver calls it on sign-out and on a user switch, so an attachment of
/// one person is never on screen for another.
pub fn close_current() {
    CURRENT.with(|cell| {
        if let Some(preview) = cell.borrow().as_ref() {
            preview.close();
        }
    });
}

fn wire(ui: &AppWindow, download: Download) -> Preview {
    let inner = Rc::new(Inner {
        ui: ui.as_weak(),
        timer: Timer::default(),
        alive: Cell::new(true),
        download,
    });
    let state = ui.global::<MailState>();

    let i = inner.clone();
    state.on_attachment_previewed(move |message_id, id| {
        if i.alive.get() {
            open_preview(&i, message_id.as_str(), id.as_str());
        }
    });

    let i = inner.clone();
    state.on_preview_closed(move || {
        if i.alive.get() {
            close_preview(&i);
        }
    });

    state.on_preview_saved(move || {
        let saved = SESSION.with(|cell| {
            let s = cell.borrow();
            s.ready.then(|| (s.filename.clone(), s.bytes.clone()))
        });
        if let Some((name, bytes)) = saved {
            save_file(&name, bytes);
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

/// Saves the downloaded bytes where the person chooses. The file is written, never opened.
fn save_file(name: &str, bytes: Vec<u8>) {
    if let Some(path) = rfd::FileDialog::new().set_file_name(name).save_file() {
        let _ = std::fs::write(path, bytes);
    }
}

fn open_preview(inner: &Inner, message_id: &str, id: &str) {
    close_preview(inner);
    let Some(ui) = inner.ui.upgrade() else {
        return;
    };
    let (generation, volume) = SESSION.with(|cell| {
        let mut s = cell.borrow_mut();
        s.open = true;
        s.generation = s.generation.wrapping_add(1);
        (s.generation, s.volume)
    });

    let state = ui.global::<MailState>();
    let mut p = state.get_preview();
    p.kind = SharedString::default();
    p.title = SharedString::from("Attachment");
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
    let started = (inner.download)(
        message_id,
        id,
        Box::new(move |result| {
            // Classification and decoding happen here, on the download's thread.
            let loaded = match result {
                Ok((name, bytes)) => Ok(load_attachment(name, bytes)),
                Err(message) => Err(message),
            };
            let _ = weak.upgrade_in_event_loop(move |ui| finish(&ui, generation, loaded));
        }),
    );
    if !started {
        finish(
            &ui,
            generation,
            Err("Sign in to open attachments.".to_owned()),
        );
    }
}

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
    // The preview is itself held in a thread local, so it can be dropped while the thread ends, after SESSION is already
    // gone. There is nothing left to close then (and the window must not be touched).
    let Ok(playing) = SESSION.try_with(|cell| {
        let mut s = cell.borrow_mut();
        s.open = false;
        s.ready = false;
        s.generation = s.generation.wrapping_add(1);
        s.filename.clear();
        wipe(&mut s.bytes);
        s.error_shown = false;
        s.last = None;
        s.playing.take()
    }) else {
        return;
    };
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
/// player error is shown once and pauses playback.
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
            Update {
                frame,
                position: media.player.position_ms() as i32,
                duration: media.player.duration_ms() as i32,
                playing: media.player.is_playing(),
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

fn picture_image(width: u32, height: u32, rgba: &[u8]) -> Image {
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(width, height);
    let bytes = buffer.make_mut_bytes();
    if bytes.len() == rgba.len() {
        bytes.copy_from_slice(rgba);
    }
    Image::from_rgba8(buffer)
}
