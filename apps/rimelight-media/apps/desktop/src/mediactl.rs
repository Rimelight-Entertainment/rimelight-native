//! The player: open, play, seek, volume, audio and subtitle tracks, repeat, frame snapshots and trimming.
//! Each open song or video has a tab and a `Play`: its state, and its row (slot) in the lists the window draws.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use slint::{ComponentHandle as _, Model as _, ModelRc, SharedString, VecModel};

use crate::app::{self, App, post, remember, toast, update_title, with_app};
use crate::files;
use crate::ui;
use media_nav::Route;
use rimelight_keymap::Chord;
use rimelight_media::engine::player::{self, MediaInfo, Player, SUB_EXTERNAL, SUB_OFF};
use rimelight_media::engine::{export, subs};
use rimelight_ui_kit::toast::Tone;

#[derive(Clone, PartialEq)]
enum SubChoice {
    Off,
    Stream(usize),
    File(PathBuf),
}

pub struct MediaState {
    pub path: Option<PathBuf>,
    info: Option<MediaInfo>,
    player: Option<Player>,
    audio_track: Option<usize>,
    sub: SubChoice,
    sub_files: Vec<PathBuf>,
    preview: Option<f32>,
    /// When the seek bar was last dragged. A drag that never got its release drops the preview after a while.
    preview_at: Option<Instant>,
    trim: (u64, u64),
    /// Earlier trim ranges to return to (undo), and ranges undone (redo).
    trim_undo: Vec<(u64, u64)>,
    trim_redo: Vec<(u64, u64)>,
    /// When the trim was last edited (edits close together are one undo step).
    trim_edit_at: Option<Instant>,
    /// When the trim loop last sought back to the start. Until the seek settles, the loop does not seek again.
    trim_wrap_at: Option<Instant>,
    /// Repeat: 0 off, 1 once more, 2 forever.
    loop_mode: i32,
    /// Repeat-once has played its extra time.
    repeated: bool,
    last_pos_text: String,
    last_size: (u32, u32),
    generation: u64,
    speed: f32,
    sub_delay_ms: i64,
    sub_scale: f32,
    /// The picture subtitle on screen (by address), so it is only converted once.
    shown_sub_picture: usize,
    /// The subtitle choice before V turned them off.
    sub_before_off: Option<SubChoice>,
    /// Markers saved beside the file (the voice recorder's <name>.json), in milliseconds, in the order shown.
    markers: Vec<u64>,
    /// Background threads that open the file (probe, waveform): each with its cancel flag. Cancelled when the player
    /// is taken, so no file stays open.
    tasks: Vec<(Arc<AtomicBool>, JoinHandle<()>)>,
    /// The playlist: the files opened together (mediactl::open_set), or the audio or video files in a single opened
    /// file's folder (files::sibling_media), and the open file's place in it.
    playlist: Vec<PathBuf>,
    playlist_index: usize,
    /// Whether the playlist panel is shown. Kept across the files of the tab.
    playlist_on: bool,
}

/// Keeps a background thread so take_player can cancel and join it; finished ones are forgotten.
fn track(m: &mut MediaState, cancel: Arc<AtomicBool>, handle: JoinHandle<()>) {
    m.tasks.retain(|(_, h)| !h.is_finished());
    m.tasks.push((cancel, handle));
}

/// Playback speeds: the flyout's presets, also the steps of the step keys.
const SPEEDS: [f32; 9] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 2.5, 3.0];

/// Trim edits within this long of each other (a drag) count as one undo step.
const TRIM_STEP_GAP: Duration = Duration::from_millis(500);

/// After the trim loop seeks back to the start, it waits this long before it may seek again, so a position that is still
/// the old one is not taken as a new wrap.
const TRIM_WRAP_GUARD: Duration = Duration::from_millis(150);

/// How many bars the waveform track draws.
const WAVE_BARS: usize = 300;

/// The speed as the button shows it: always two decimals ("1.00×", "1.25×").
fn speed_label(s: f32) -> String {
    format!("{s:.2}×")
}

impl Default for MediaState {
    fn default() -> Self {
        MediaState {
            path: None,
            info: None,
            player: None,
            audio_track: None,
            sub: SubChoice::Off,
            sub_files: Vec::new(),
            preview: None,
            preview_at: None,
            trim: (0, 0),
            trim_undo: Vec::new(),
            trim_redo: Vec::new(),
            trim_edit_at: None,
            trim_wrap_at: None,
            loop_mode: 0,
            repeated: false,
            last_pos_text: String::new(),
            last_size: (0, 0),
            generation: 0,
            speed: 1.0,
            sub_delay_ms: 0,
            sub_scale: 1.0,
            shown_sub_picture: 0,
            sub_before_off: None,
            markers: Vec::new(),
            tasks: Vec::new(),
            playlist: Vec::new(),
            playlist_index: 0,
            playlist_on: false,
        }
    }
}

impl MediaState {
    /// Closes the player (and its sound device), stops the background threads that hold the file, and waits briefly
    /// for them all to let go of it.
    pub fn take_player(&mut self) {
        if let Some(pl) = self.player.take() {
            pl.release();
        }
        for (cancel, _) in &self.tasks {
            cancel.store(true, Relaxed);
        }
        let handles: Vec<JoinHandle<()>> = self.tasks.drain(..).map(|(_, h)| h).collect();
        player::join_within(handles, Duration::from_millis(500));
    }
}

/// The lists of the open files, one row each.
fn lists(app: &Rc<App>) -> ui::Player<'_> {
    app.ui.global::<ui::Player>()
}

/// One open song or video: the app, its row (slot) in the window's lists, and its state.
#[derive(Clone)]
pub struct Play {
    app: Rc<App>,
    pub slot: usize,
    pub media: Rc<RefCell<MediaState>>,
}

impl std::ops::Deref for Play {
    type Target = Rc<App>;

    fn deref(&self) -> &Rc<App> {
        &self.app
    }
}

/// The song or video in `slot`, if one is open there.
pub fn play(app: &Rc<App>, slot: usize) -> Option<Play> {
    let media = app.players.borrow().get(slot)?.clone()?;
    Some(Play {
        app: Rc::clone(app),
        slot,
        media,
    })
}

/// Every open song and video.
pub fn plays(app: &Rc<App>) -> Vec<Play> {
    let count = app.players.borrow().len();
    (0..count).filter_map(|slot| play(app, slot)).collect()
}

/// Runs `f` on the file in `slot`, if it is still open (UI thread only).
fn with_play(slot: i32, f: impl FnOnce(&Play)) {
    with_app(|a| {
        if let Some(play) = play(a, slot.max(0) as usize) {
            f(&play);
        }
    });
}

/// As `with_play`, for a click in the file's pane or in its toolbar: the pane takes the focus first.
fn act(slot: i32, f: impl FnOnce(&Play)) {
    with_play(slot, |play| {
        app::focus_page(play, Route::Player(play.slot));
        f(play);
    });
}

/// The window's row of one open song or video.
struct PlayRow<'a> {
    all: ui::Player<'a>,
    slot: usize,
}

impl PlayRow<'_> {
    ui::row_fields! { get_docs:
        get get_has_video has_video: bool;
        set set_has_video has_video: bool;
        get get_playing playing: bool;
        set set_playing playing: bool;
        get get_muted muted: bool;
        set set_muted muted: bool;
        get get_auto_next auto_next: bool;
        set set_auto_next auto_next: bool;
        set set_loop_mode loop_mode: i32;
        set set_audio_tracks audio_tracks: ModelRc<ui::MenuItem>;
        set set_subtitle_tracks subtitle_tracks: ModelRc<ui::MenuItem>;
        set set_media_title media_title: SharedString;
        set set_media_detail media_detail: SharedString;
        get get_show_info show_info: bool;
        set set_show_info show_info: bool;
        set set_info_name info_name: SharedString;
        set set_info_detail info_detail: SharedString;
        get get_error error: SharedString;
        set set_error error: SharedString;
        get get_buffering buffering: bool;
        set set_buffering buffering: bool;
        get get_trim_mode trim_mode: bool;
        set set_trim_mode trim_mode: bool;
        get get_exporting exporting: bool;
        set set_exporting exporting: bool;
        set set_can_undo can_undo: bool;
        set set_can_redo can_redo: bool;
        set set_trim_dirty trim_dirty: bool;
        get get_video_w video_w: i32;
        set set_video_w video_w: i32;
        get get_video_h video_h: i32;
        set set_video_h video_h: i32;
        get get_speed_text speed_text: SharedString;
        set set_speed_text speed_text: SharedString;
        get get_speed_value speed_value: f32;
        set set_speed_value speed_value: f32;
        set set_meta_text meta_text: SharedString;
        set set_wave_bars wave_bars: ModelRc<f32>;
        set set_has_wave has_wave: bool;
        set set_marker_ticks marker_ticks: ModelRc<f32>;
        set set_marker_labels marker_labels: ModelRc<SharedString>;
        set set_sub_delay_text sub_delay_text: SharedString;
        set set_sub_scale sub_scale: f32;
        set set_has_sub_picture has_sub_picture: bool;
        set set_sub_picture sub_picture: slint::Image;
        set set_sub_x sub_x: f32;
        set set_sub_y sub_y: f32;
        set set_sub_w sub_w: f32;
        set set_sub_h sub_h: f32;
        set set_playlist playlist: ModelRc<ui::ListRow>;
        set set_playlist_on playlist_on: bool;
        set set_has_prev has_prev: bool;
        set set_has_next has_next: bool;
    }

    ui::row_fields! { get_live:
        get get_volume volume: f32;
        set set_volume volume: f32;
        get get_position position: f32;
        set set_position position: f32;
        set set_time_text time_text: SharedString;
        get get_subtitle subtitle: SharedString;
        set set_subtitle subtitle: SharedString;
        set set_trim_start trim_start: f32;
        set set_trim_end trim_end: f32;
        set set_trim_text trim_text: SharedString;
    }

    fn set_frame(&self, picture: slint::Image) {
        self.all.get_frames().set_row_data(self.slot, picture);
    }
}

fn player_ui(app: &Play) -> PlayRow<'_> {
    PlayRow {
        all: lists(app),
        slot: app.slot,
    }
}

/// The rows of a file that has just been opened, or closed.
fn reset_rows(app: &Rc<App>, slot: usize) {
    let p = lists(app);
    p.get_docs().set_row_data(
        slot,
        ui::PlayDoc {
            video_w: 16,
            video_h: 9,
            speed_text: speed_label(1.0).into(),
            speed_value: 1.0,
            sub_delay_text: "0 ms".into(),
            sub_scale: 1.0,
            auto_next: true,
            ..Default::default()
        },
    );
    p.get_live().set_row_data(
        slot,
        ui::PlayLive {
            volume: app.prefs.borrow().volume,
            trim_end: 1.0,
            ..Default::default()
        },
    );
    p.get_frames().set_row_data(slot, slint::Image::default());
}

/// A new, empty player: it has no tab yet (app::show opens one).
fn add(app: &Rc<App>) -> Play {
    let p = lists(app);
    let (slot, added) = app::take_slot(&app.players);
    if added {
        app::push_row(&p.get_docs());
        app::push_row(&p.get_live());
        app::push_row(&p.get_frames());
    }
    reset_rows(app, slot);
    play(app, slot).expect("the slot was just filled")
}

pub fn wire(app: &Rc<App>) {
    let p = lists(app);
    p.on_toggle_play(|slot| act(slot, toggle_play));
    p.on_seek(|slot, f| {
        act(slot, move |a| {
            a.media.borrow_mut().preview = None;
            // Show the new spot at once, so the handle and the waveform do not jump back while the seek runs.
            player_ui(a).set_position(f);
            seek_fraction(a, f);
        })
    });
    p.on_seek_preview(|slot, f| {
        with_play(slot, move |a| {
            {
                let mut m = a.media.borrow_mut();
                m.preview = Some(f);
                m.preview_at = Some(Instant::now());
            }
            let dur = a.media.borrow().info.as_ref().map_or(0, |i| i.duration_ms);
            let at = files::clock((f64::from(f) * dur as f64) as u64);
            player_ui(a).set_time_text(format!("{at} / {}", files::clock(dur)).into());
        })
    });
    p.on_seek_marker(|slot, i| act(slot, move |a| seek_marker(a, i as usize)));
    p.on_skip(|slot, secs| act(slot, move |a| skip(a, i64::from(secs) * 1000)));
    p.on_step_frame(|slot, forward| act(slot, move |a| step_frame(a, forward)));
    p.on_set_volume(|slot, v| act(slot, move |a| set_volume(a, v)));
    p.on_toggle_mute(|slot| act(slot, toggle_mute));
    p.on_toggle_info(|slot| act(slot, toggle_info));
    p.on_toggle_loop(|slot| act(slot, cycle_loop));
    p.on_pick_audio(|slot, id| {
        let id = id.to_string();
        act(slot, move |a| {
            if let Ok(i) = id.parse::<usize>() {
                pick_audio(a, i);
            }
        })
    });
    p.on_pick_subtitle(|slot, id| {
        let id = id.to_string();
        act(slot, move |a| {
            if let Ok(i) = id.parse::<usize>() {
                pick_subtitle(a, i);
            }
        })
    });
    p.on_load_subtitle_file(|slot| act(slot, load_subtitle_file));
    p.on_delete_current(|slot| act(slot, delete_current));
    p.on_snapshot(|slot| act(slot, snapshot));
    p.on_trim_set(|slot, start| act(slot, move |a| trim_set(a, start)));
    p.on_trim_save(|slot| act(slot, trim_save));
    p.on_save_in_place(|slot| act(slot, save_in_place));
    p.on_trim_undo(|slot| act(slot, |a| trim_step(a, true)));
    p.on_trim_redo(|slot| act(slot, |a| trim_step(a, false)));
    p.on_trim_discard(|slot| act(slot, trim_discard));
    p.on_share(|slot| act(slot, share));
    p.on_toggle_playlist(|slot| act(slot, toggle_playlist));
    p.on_play_item(|slot, i| act(slot, move |a| play_item(a, i.max(0) as usize)));
    p.on_play_next(|slot| act(slot, |a| play_step(a, 1)));
    p.on_play_prev(|slot| act(slot, |a| play_step(a, -1)));
    p.on_toggle_auto_next(|slot| act(slot, toggle_auto_next));
    p.on_open_folder(|slot| {
        act(slot, |a| {
            let path = a.media.borrow().path.clone();
            if let Some(path) = path {
                files::reveal(&path);
            }
        })
    });
    // The speed flyout (slider and presets): a speed from 0.25x to 3x, rounded to steps of 0.05. No toast.
    p.on_set_speed(|slot, s| {
        act(slot, move |a| {
            let speed = ((s.clamp(0.25, 3.0) / 0.05).round() * 0.05).clamp(0.25, 3.0);
            apply_speed(a, speed);
        })
    });
    p.on_trim_drag(|slot, start, frac| with_play(slot, move |a| trim_drag(a, start, frac)));
    p.on_trim_restart(|slot| act(slot, trim_restart));
    p.on_sub_delay(|slot, ms| act(slot, move |a| sub_delay(a, i64::from(ms))));
    p.on_sub_size(|slot, d| act(slot, move |a| sub_size(a, d)));

    app.tick
        .start(slint::TimerMode::Repeated, Duration::from_millis(8), || {
            with_app(|a| plays(a).iter().for_each(tick))
        });
}

/// Opens one file in a tab of its own, or goes to the tab that has it. The playlist is the folder's files of the same kind
/// (files::sibling_media), so Next and Previous walk the folder.
pub fn open(app: &Rc<App>, path: &Path) {
    let opened = plays(app)
        .into_iter()
        .find(|p| p.media.borrow().path.as_deref() == Some(path));
    let play = opened.unwrap_or_else(|| {
        let play = add(app);
        open_in(&play, path);
        play
    });
    app::show(app, Route::Player(play.slot));
}

/// Opens one file in this tab, also when it is the file already there (it was renamed or trimmed).
pub fn open_in(app: &Play, path: &Path) {
    app.media.borrow_mut().playlist = match files::kind_of(path) {
        Some(kind @ (files::Kind::Audio | files::Kind::Video)) => files::sibling_media(path, kind),
        _ => vec![path.to_path_buf()],
    };
    load(app, path);
}

/// Opens several audio or video files picked or dropped together. The playlist is exactly these files, of the first
/// file's kind (others are ignored), in the order given. They share one new tab.
pub fn open_set(app: &Rc<App>, paths: &[PathBuf]) {
    let Some(first) = paths.first() else { return };
    let Some(kind) = files::kind_of(first) else {
        return;
    };
    let mut list: Vec<PathBuf> = Vec::new();
    for p in paths {
        if files::kind_of(p) == Some(kind) && !list.contains(p) {
            list.push(p.clone());
        }
    }
    let play = add(app);
    play.media.borrow_mut().playlist = list;
    load(&play, first);
    app::show(app, Route::Player(play.slot));
}

/// Starts a file that is already in the playlist: sets its place and loads it. Shared by open, open_set, the panel,
/// Next and Previous, and auto-advance.
fn load(app: &Play, path: &Path) {
    // Stop what was playing.
    let generation = {
        let mut m = app.media.borrow_mut();
        m.take_player();
        m.generation = app::next_ticket();
        m.path = Some(path.to_path_buf());
        m.info = None;
        m.playlist_index = m.playlist.iter().position(|p| p == path).unwrap_or(0);
        m.generation
    };
    refresh_playlist(app);
    let p = player_ui(app);
    p.set_buffering(true);
    p.set_error(SharedString::new());
    p.set_subtitle(SharedString::new());
    p.set_meta_text(SharedString::new());
    p.set_has_wave(false);
    p.set_wave_bars(ModelRc::default());
    set_markers(app, &[], 1);
    p.set_playing(false);
    p.set_position(0.0);
    p.set_trim_mode(false);
    p.set_exporting(false);
    p.set_has_sub_picture(false);
    p.set_frame(slint::Image::default());
    p.set_media_title(files::file_name(path).into());
    p.set_media_detail(SharedString::new());
    p.set_info_name(files::file_name(path).into());
    p.set_info_detail(SharedString::new());
    p.set_has_video(files::kind_of(path) == Some(files::Kind::Video));
    update_title(app);
    let slot = app.slot as i32;
    let path = path.to_path_buf();
    let cancel = Arc::new(AtomicBool::new(false));
    let probe_cancel = Arc::clone(&cancel);
    let handle = std::thread::spawn(move || {
        if probe_cancel.load(Relaxed) {
            return;
        }
        let result = player::probe(&path);
        post(move |_| {
            with_play(slot, |a| {
                if a.media.borrow().generation != generation {
                    return;
                }
                match result {
                    Ok(info) => start(a, &path, info),
                    Err(e) => {
                        let p = player_ui(a);
                        p.set_buffering(false);
                        p.set_error(e.into());
                    }
                }
            });
        });
    });
    track(&mut app.media.borrow_mut(), cancel, handle);
}

/// Whether the trim range was moved from the whole file (an edit not yet saved or discarded).
fn trim_dirty(m: &MediaState) -> bool {
    m.info
        .as_ref()
        .is_some_and(|i| m.trim != (0, i.duration_ms))
}

/// Pushes the playlist to the Player page: the items, which one is current, the panel's state and whether Previous
/// and Next have a target.
fn refresh_playlist(app: &Play) {
    let (items, index, on) = {
        let m = app.media.borrow();
        // One shared List row per file; the row's position is its playlist index (a pick plays that index).
        let items: Vec<ui::ListRow> = m
            .playlist
            .iter()
            .enumerate()
            .map(|(i, p)| ui::ListRow {
                label: files::file_name(p).into(),
                selected: i == m.playlist_index,
            })
            .collect();
        (items, m.playlist_index, m.playlist_on)
    };
    let len = items.len();
    let p = player_ui(app);
    p.set_playlist(ModelRc::new(VecModel::from(items)));
    p.set_has_prev(index > 0);
    p.set_has_next(index + 1 < len);
    p.set_playlist_on(on);
}

fn toggle_playlist(app: &Play) {
    {
        let mut m = app.media.borrow_mut();
        m.playlist_on = !m.playlist_on;
    }
    refresh_playlist(app);
}

/// The Continue button: whether the next item plays when one ends.
fn toggle_auto_next(app: &Play) {
    let p = player_ui(app);
    p.set_auto_next(!p.get_auto_next());
}

/// Opens the playlist item at `i`, if there is one (the panel's rows, Next and Previous).
fn play_item(app: &Play, i: usize) {
    let path = app.media.borrow().playlist.get(i).cloned();
    if let Some(path) = path {
        load(app, &path);
        remember(app, &path);
    }
}

/// Next (+1) or Previous (-1). No wrap: at either end nothing happens.
fn play_step(app: &Play, delta: isize) {
    let target = {
        let m = app.media.borrow();
        let i = m.playlist_index as isize + delta;
        (i >= 0 && (i as usize) < m.playlist.len()).then_some(i as usize)
    };
    if let Some(i) = target {
        play_item(app, i);
    }
}

/// The size the frames are decoded for, in pixels: the pane that shows the file, or the window while no pane does.
fn output_size(app: &Play) -> (u32, u32) {
    let window = app.ui.window();
    let (w, h) = app::pane_size(app, Route::Player(app.slot)).unwrap_or_else(|| {
        let s = window.size();
        (s.width, s.height)
    });
    (w.max(320), h.max(240))
}

fn start(app: &Play, path: &Path, info: MediaInfo) {
    let p = player_ui(app);
    p.set_has_video(info.video.is_some());
    p.set_video_w(info.width.max(1) as i32);
    p.set_video_h(info.height.max(1) as i32);
    p.set_has_sub_picture(false);
    p.set_media_title(info.title.clone().into());
    let mut detail = info.detail.clone();
    if info.video.is_some() {
        detail = format!("{} × {}", info.width, info.height);
    }
    p.set_media_detail(detail.into());
    p.set_time_text(format!("{} / {}", files::clock(0), files::clock(info.duration_ms)).into());
    p.set_meta_text(meta_text(path, &info).into());
    p.set_info_detail(info_detail(path, &info).into());
    // Markers saved beside the file: ticks on the seek bar.
    let markers = read_markers(path, info.duration_ms);
    set_markers(app, &markers, info.duration_ms);
    app.media.borrow_mut().markers = markers;
    // The waveform is decoded in the background, from the sound track that plays (video files included).
    if let Some(idx) = info
        .audio
        .iter()
        .find(|t| t.default)
        .or(info.audio.first())
        .map(|t| t.index)
    {
        let slot = app.slot as i32;
        let wave_path = path.to_path_buf();
        let cancel = Arc::new(AtomicBool::new(false));
        let wave_cancel = Arc::clone(&cancel);
        let handle = std::thread::spawn(move || {
            // Only a track with real sound gets a waveform (an all-silent or undecodable track keeps none).
            if let Ok(peaks) = player::peaks(&wave_path, idx, WAVE_BARS, &wave_cancel)
                && peaks.iter().any(|v| *v > 0.0)
            {
                post(move |_| {
                    with_play(slot, |a| {
                        if a.media.borrow().path.as_deref() == Some(wave_path.as_path()) {
                            let p = player_ui(a);
                            p.set_wave_bars(ModelRc::new(VecModel::from(peaks)));
                            p.set_has_wave(true);
                        }
                    });
                });
            }
        });
        track(&mut app.media.borrow_mut(), cancel, handle);
    }
    let sub_files = subs::files_beside(path);
    // A default subtitle stream, or a file beside the video, is not turned on by itself (VLC-like: off unless marked
    // as forced/default). Default-marked text streams are turned on.
    let default_sub = info
        .subtitles
        .iter()
        .find(|t| t.default && !t.bitmap)
        .map(|t| t.index);
    let size = output_size(app);
    let volume = p.get_volume();
    match Player::open(path, &info, None, 0, size) {
        Ok(pl) => {
            pl.set_volume(volume);
            {
                let m = app.media.borrow();
                pl.set_muted(player_ui(app).get_muted());
                pl.set_looping(m.loop_mode == 2);
            }
            {
                let m = app.media.borrow();
                pl.set_speed(m.speed);
                pl.set_sub_delay(m.sub_delay_ms);
            }
            pl.play();
            let mut m = app.media.borrow_mut();
            m.shown_sub_picture = 0;
            m.repeated = false;
            m.audio_track = info
                .audio
                .iter()
                .find(|t| t.default)
                .or(info.audio.first())
                .map(|t| t.index);
            m.trim = (0, info.duration_ms);
            m.trim_undo.clear();
            m.trim_redo.clear();
            m.trim_edit_at = None;
            m.sub_files = sub_files;
            m.sub = SubChoice::Off;
            m.last_size = size;
            m.player = Some(pl);
            m.info = Some(info);
        }
        Err(e) => {
            p.set_buffering(false);
            p.set_error(e.into());
            return;
        }
    }
    if let Some(idx) = default_sub {
        set_sub(app, SubChoice::Stream(idx));
    }
    refresh_tracks(app);
    update_trim_text(app);
    // The file decides whether it is a song or a video (a .mkv with only sound is music).
    app::sync(app);
}

fn tick(app: &Play) {
    // While trimming, the trim range is the loop (the engine's own loop would go to the file's start instead).
    let trimming = player_ui(app).get_trim_mode();
    let mut m = app.media.borrow_mut();
    if m.preview.is_some()
        && m.preview_at
            .is_some_and(|t| t.elapsed() > Duration::from_millis(400))
    {
        m.preview = None;
        m.preview_at = None;
    }
    // A tab that no pane shows keeps the size it had.
    let shown = app::pane_size(app, Route::Player(app.slot)).is_some();
    let size = if shown { output_size(app) } else { m.last_size };
    let Some(pl) = m.player.as_ref() else { return };
    if size != m.last_size {
        pl.set_output_size(size.0, size.1);
    }
    pl.set_looping(m.loop_mode == 2 && !trimming);
    // Repeat once: play it one more time after it ends (not while trimming: the trim loop takes over).
    let replay = m.loop_mode == 1 && !m.repeated && pl.ended() && !trimming;
    if replay {
        pl.play();
    }
    // Rebuilds the sound output if the device was lost (cheap when nothing is wrong).
    pl.check_output();
    let frame = pl.take_frame();
    let pos = pl.position_ms();
    let dur = pl.duration_ms().max(1);
    let playing = pl.is_playing();
    let buffering = pl.is_buffering() && playing;
    let ended = pl.ended();
    let (subtitle, sub_picture) = pl.subtitle_now();
    let error = pl.error();
    // The trim loop: while trimming and playing, reaching the trim end (or the file's end, when that is the trim end) or
    // being before the trim start sends playback back to the start, and it keeps playing. A paused player stays paused.
    // The seek is asynchronous, so the loop waits TRIM_WRAP_GUARD after a seek before it seeks again.
    let (trim_s, trim_e) = m.trim;
    let guarded = m
        .trim_wrap_at
        .is_some_and(|t| t.elapsed() < TRIM_WRAP_GUARD);
    let wrap = trimming
        && !guarded
        && trim_e > trim_s
        && (ended || (playing && (pos >= trim_e || pos < trim_s)));
    if wrap {
        pl.seek(trim_s);
        pl.play();
    }
    let (pos, playing, ended) = if wrap {
        (trim_s, true, false)
    } else {
        (pos, playing, ended)
    };
    // Auto-advance: when the item ends, and nothing repeats it or waits on an unsaved trim, the next item plays.
    let advance = if ended
        && player_ui(app).get_auto_next()
        && m.loop_mode == 0
        && !trimming
        && !trim_dirty(&m)
    {
        m.playlist.get(m.playlist_index + 1).cloned()
    } else {
        None
    };
    m.last_size = size;
    if replay {
        m.repeated = true;
    }
    if wrap {
        m.trim_wrap_at = Some(Instant::now());
    }
    let preview = m.preview;
    let text = format!("{} / {}", files::clock(pos), files::clock(dur));
    let text_changed = text != m.last_pos_text;
    if text_changed {
        m.last_pos_text = text.clone();
    }
    drop(m);

    let p = player_ui(app);
    if let Some(f) = frame {
        p.set_frame(f.picture.into_slint_image());
    }
    if preview.is_none() {
        // At the end the clock can stop a few ms short of the length; show the whole track as played.
        let frac = if ended {
            1.0
        } else {
            (pos as f64 / dur as f64) as f32
        };
        if (p.get_position() - frac).abs() > 0.0005 {
            p.set_position(frac);
        }
        if text_changed {
            p.set_time_text(text.into());
        }
    }
    if p.get_playing() != playing {
        p.set_playing(playing);
    }
    if p.get_buffering() != buffering {
        p.set_buffering(buffering);
    }
    if p.get_subtitle().as_str() != subtitle {
        p.set_subtitle(subtitle.into());
    }
    show_sub_picture(app, sub_picture);
    if let Some(e) = error {
        if p.get_error().as_str() != e {
            p.set_error(e.into());
        }
    } else if p.get_error().starts_with("Sound output") {
        // The output recovered: its error goes away (other errors stay until the next file).
        p.set_error(Default::default());
    }
    if let Some(next) = advance {
        load(app, &next);
        remember(app, &next);
    }
}

fn toggle_play(app: &Play) {
    let m = app.media.borrow();
    if let Some(pl) = m.player.as_ref() {
        if pl.is_playing() {
            pl.pause()
        } else {
            pl.play()
        }
    }
}

/// The file has a picture track (its extension says so until it has been read).
pub fn is_video(app: &Play) -> bool {
    player_ui(app).get_has_video()
}

/// The file is playing now.
pub fn is_playing(app: &Play) -> bool {
    player_ui(app).get_playing()
}

/// No pane shows the file any more: it keeps playing, and full screen ends.
pub fn leaving(app: &Play) {
    if app.ui.global::<ui::WindowCtl>().get_full_screen() {
        app::toggle_full_screen(app);
    }
}

/// The markers saved beside a recording (`<name>.json`, written by the voice recorder): their times in milliseconds,
/// those within the file's length. Missing or unreadable files give none.
fn read_markers(path: &Path, duration_ms: u64) -> Vec<u64> {
    let Ok(text) = std::fs::read_to_string(path.with_extension("json")) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    v.get("markers")
        .and_then(|m| m.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|m| m.get("ms").and_then(|ms| ms.as_u64()))
                .filter(|ms| *ms <= duration_ms)
                .collect()
        })
        .unwrap_or_default()
}

/// Pushes the marker ticks (place on the seek bar, and label) to the player page.
fn set_markers(app: &Play, markers: &[u64], duration_ms: u64) {
    let dur = duration_ms.max(1) as f64;
    let ticks: Vec<f32> = markers.iter().map(|ms| (*ms as f64 / dur) as f32).collect();
    let labels: Vec<SharedString> = markers
        .iter()
        .enumerate()
        .map(|(i, ms)| format!("Marker {} · {}", i + 1, files::clock(*ms)).into())
        .collect();
    let p = player_ui(app);
    p.set_marker_ticks(ModelRc::new(VecModel::from(ticks)));
    p.set_marker_labels(ModelRc::new(VecModel::from(labels)));
}

/// Clicking a marker: seeks to its time.
fn seek_marker(app: &Play, i: usize) {
    let ms = app.media.borrow().markers.get(i).copied();
    let Some(ms) = ms else { return };
    {
        let mut m = app.media.borrow_mut();
        m.preview = None;
        if let Some(pl) = m.player.as_ref() {
            pl.seek(ms);
        }
    }
}

fn seek_fraction(app: &Play, f: f32) {
    let m = app.media.borrow();
    if let Some(pl) = m.player.as_ref() {
        pl.seek((f64::from(f.clamp(0.0, 1.0)) * pl.duration_ms() as f64) as u64);
    }
}

/// One frame forward (`forward`) or back, and pauses (the `,` and `.` keys and the buttons). Audio-only files do
/// nothing. The picture and the position update on the next UI tick.
fn step_frame(app: &Play, forward: bool) {
    let m = app.media.borrow();
    if let Some(pl) = m.player.as_ref()
        && pl.has_video()
    {
        pl.step_frame(forward);
    }
}

fn skip(app: &Play, delta_ms: i64) {
    let m = app.media.borrow();
    if let Some(pl) = m.player.as_ref() {
        let to = (pl.position_ms() as i64 + delta_ms).clamp(0, pl.duration_ms() as i64);
        pl.seek(to as u64);
    }
}

fn toggle_mute(app: &Play) {
    let p = player_ui(app);
    let muted = !p.get_muted();
    p.set_muted(muted);
    if let Some(pl) = app.media.borrow().player.as_ref() {
        pl.set_muted(muted);
    }
}

/// Sets the volume of this file. The last volume set is the one the next opened file starts with.
fn set_volume(app: &Play, volume: f32) {
    player_ui(app).set_volume(volume);
    app.prefs.borrow_mut().volume = volume;
    if let Some(pl) = app.media.borrow().player.as_ref() {
        pl.set_volume(volume);
    }
}

fn change_volume(app: &Play, delta: f32) {
    let v = (player_ui(app).get_volume() + delta).clamp(0.0, 1.0);
    set_volume(app, v);
    toast(Tone::Info, format!("Volume {}%", (v * 100.0).round()), "");
}

/// One track row of a shared Menu: its position in the list is its id, the current track is checked.
fn track_item(id: usize, label: String, detail: String, checked: bool) -> ui::MenuItem {
    ui::MenuItem {
        id: id.to_string().into(),
        kind: ui::MenuItemKind::Action,
        label: label.into(),
        icon: Default::default(),
        mark: ui::UiPalette::None,
        shortcut: Default::default(),
        kbds: Default::default(),
        value: Default::default(),
        group: Default::default(),
        description: detail.into(),
        open: false,
        color: ui::UiPalette::None,
        checked: if checked {
            ui::CheckState::Checked
        } else {
            ui::CheckState::Unchecked
        },
        disabled: false,
        slot: Default::default(),
        parent: Default::default(),
        href: Default::default(),
        target: Default::default(),
    }
}

fn refresh_tracks(app: &Play) {
    let m = app.media.borrow();
    let Some(info) = m.info.as_ref() else { return };
    let audio: Vec<ui::MenuItem> = info
        .audio
        .iter()
        .enumerate()
        .map(|(i, t)| {
            track_item(
                i,
                t.label.clone(),
                t.detail.clone(),
                m.audio_track == Some(t.index),
            )
        })
        .collect();
    // (label, detail, selected) of every subtitle row, in list order; the position is the row's id.
    let mut subs: Vec<(String, String, bool)> =
        vec![("Off".into(), String::new(), m.sub == SubChoice::Off)];
    for t in &info.subtitles {
        subs.push((
            t.label.clone(),
            t.detail.clone(),
            m.sub == SubChoice::Stream(t.index),
        ));
    }
    for f in &m.sub_files {
        subs.push((
            files::file_name(f),
            "File beside the video".into(),
            m.sub == SubChoice::File(f.clone()),
        ));
    }
    if let SubChoice::File(f) = &m.sub
        && !m.sub_files.contains(f)
    {
        subs.push((files::file_name(f), "Subtitle file".into(), true));
    }
    subs.push((
        "Add a subtitle file…".into(),
        "SRT, VTT, ASS or SSA".into(),
        false,
    ));
    let subs: Vec<ui::MenuItem> = subs
        .into_iter()
        .enumerate()
        .map(|(i, (label, detail, selected))| track_item(i, label, detail, selected))
        .collect();
    let p = player_ui(app);
    p.set_audio_tracks(ModelRc::new(VecModel::from(audio)));
    p.set_subtitle_tracks(ModelRc::new(VecModel::from(subs)));
}

fn pick_audio(app: &Play, i: usize) {
    let (path, info, pos, playing, idx) = {
        let m = app.media.borrow();
        let (Some(path), Some(info), Some(pl)) =
            (m.path.clone(), m.info.clone(), m.player.as_ref())
        else {
            return;
        };
        let Some(t) = info.audio.get(i) else { return };
        (
            path,
            info.clone(),
            pl.position_ms(),
            pl.is_playing(),
            t.index,
        )
    };
    let size = output_size(app);
    // A new player on the other track, from the same spot.
    app.media.borrow_mut().take_player();
    match Player::open(&path, &info, Some(idx), pos, size) {
        Ok(pl) => {
            let mut m = app.media.borrow_mut();
            pl.set_volume(player_ui(app).get_volume());
            pl.set_muted(player_ui(app).get_muted());
            pl.set_looping(m.loop_mode == 2);
            pl.set_speed(m.speed);
            pl.set_sub_delay(m.sub_delay_ms);
            if playing {
                pl.play();
            }
            m.audio_track = Some(idx);
            m.player = Some(pl);
            let sub = m.sub.clone();
            drop(m);
            set_sub(app, sub);
        }
        Err(e) => player_ui(app).set_error(e.into()),
    }
    refresh_tracks(app);
}

fn set_sub(app: &Play, choice: SubChoice) {
    let mut m = app.media.borrow_mut();
    let Some(pl) = m.player.as_ref() else { return };
    match &choice {
        SubChoice::Off => pl.set_subtitles(SUB_OFF, Vec::new()),
        SubChoice::Stream(idx) => pl.set_subtitles(*idx as i64, Vec::new()),
        SubChoice::File(f) => match subs::load_file(f) {
            Ok(cues) => pl.set_subtitles(SUB_EXTERNAL, cues),
            Err(e) => {
                drop(m);
                toast(Tone::Danger, "Could not read the subtitles", e.to_string());
                return;
            }
        },
    }
    m.sub = choice;
}

fn pick_subtitle(app: &Play, i: usize) {
    let choice = {
        let m = app.media.borrow();
        let Some(info) = m.info.as_ref() else { return };
        let n_streams = info.subtitles.len();
        if i == 0 {
            Some(SubChoice::Off)
        } else if i <= n_streams {
            Some(SubChoice::Stream(info.subtitles[i - 1].index))
        } else if i - 1 - n_streams < m.sub_files.len() {
            Some(SubChoice::File(m.sub_files[i - 1 - n_streams].clone()))
        } else if matches!(&m.sub, SubChoice::File(f) if !m.sub_files.contains(f))
            && i == 1 + n_streams + m.sub_files.len()
        {
            None
        } else {
            drop(m);
            load_subtitle_file(app);
            return;
        }
    };
    if let Some(c) = choice {
        set_sub(app, c);
    }
    refresh_tracks(app);
}

fn load_subtitle_file(app: &Play) {
    let dir = app
        .media
        .borrow()
        .path
        .as_ref()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let mut d = rfd::FileDialog::new()
        .set_title("Add subtitles")
        .add_filter("Subtitles", files::SUBTITLE_EXTS);
    if let Some(dir) = dir {
        d = d.set_directory(dir);
    }
    if let Some(f) = d.pick_file() {
        set_sub(app, SubChoice::File(f));
        refresh_tracks(app);
    }
}

/// Delete: the file goes to the Recycle Bin, with its markers, and the next one of the playlist plays (else the one before). With
/// none left the tab closes.
fn delete_current(app: &Play) {
    if player_ui(app).get_exporting() {
        return;
    }
    let (path, next, marked) = {
        let m = app.media.borrow();
        let Some(path) = m.path.clone() else { return };
        let at = m.playlist_index;
        let before = || at.checked_sub(1).and_then(|i| m.playlist.get(i));
        let next = m.playlist.get(at + 1).or_else(before).cloned();
        (path, next, !m.markers.is_empty())
    };
    // The file is let go first, so Windows lets it move.
    app.media.borrow_mut().take_player();
    if !app::recycle(app, &path) {
        load(app, &path);
        return;
    }
    if marked {
        let _ = rimelight_platform::recycle(&path.with_extension("json"));
    }
    if path.starts_with(&app.prefs.borrow().voice_dir) {
        crate::capturectl::refresh_takes(app);
    }
    app.media.borrow_mut().playlist.retain(|p| *p != path);
    match next.filter(|n| n.exists()) {
        Some(next) => {
            load(app, &next);
            remember(app, &next);
        }
        None => close(app),
    }
}

fn snapshot(app: &Play) {
    let (path, pos) = {
        let m = app.media.borrow();
        let (Some(path), Some(pl)) = (m.path.clone(), m.player.as_ref()) else {
            return;
        };
        (path, pl.position_ms())
    };
    let dir = app.prefs.borrow().screenshot_dir.clone();
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Video")
        .to_string();
    std::thread::spawn(move || {
        let result = player::frame_at(&path, pos).and_then(|pic| {
            let out = files::free_path(
                &dir,
                &format!("{stem} {}", files::clock(pos).replace(':', "-")),
                "png",
            );
            let pic = rimelight_picture::Picture {
                w: pic.width,
                h: pic.height,
                rgba: pic.bytes().to_vec(),
            };
            rimelight_picture::save(&pic, &out).map(|()| out)
        });
        post(move |_| match result {
            Ok(out) => toast(Tone::Success, "Frame saved", files::file_name(&out)),
            Err(e) => toast(Tone::Danger, "Could not save the frame", e.to_string()),
        });
    });
}

fn update_trim_text(app: &Play) {
    let m = app.media.borrow();
    let dur = m.info.as_ref().map_or(1, |i| i.duration_ms.max(1));
    let (s, e) = m.trim;
    let p = player_ui(app);
    p.set_trim_start((s as f64 / dur as f64) as f32);
    p.set_trim_end((e as f64 / dur as f64) as f32);
    p.set_trim_text(
        format!(
            "Keep {} to {} ({})",
            files::clock(s),
            files::clock(e),
            files::clock(e.saturating_sub(s))
        )
        .into(),
    );
    p.set_can_undo(!m.trim_undo.is_empty());
    p.set_can_redo(!m.trim_redo.is_empty());
    p.set_trim_dirty(
        m.info
            .as_ref()
            .is_some_and(|i| (s, e) != (0, i.duration_ms)),
    );
}

/// Remembers the trim before an edit, so undo can return to it. Edits close together (a drag) are one step.
/// `force` always records (for discard).
fn record_trim(m: &mut MediaState, force: bool) {
    let now = Instant::now();
    let new_step = m
        .trim_edit_at
        .is_none_or(|t| now.duration_since(t) > TRIM_STEP_GAP);
    if force || new_step {
        m.trim_undo.push(m.trim);
        m.trim_redo.clear();
    }
    m.trim_edit_at = Some(now);
}

fn trim_set(app: &Play, start: bool) {
    {
        let mut m = app.media.borrow_mut();
        let Some(pos) = m.player.as_ref().map(Player::position_ms) else {
            return;
        };
        let dur = m.info.as_ref().map_or(0, |i| i.duration_ms);
        let (s, e) = m.trim;
        let new = if start {
            (pos.min(e.saturating_sub(100)), e)
        } else {
            (s, pos.max(s + 100).min(dur))
        };
        if new != m.trim {
            record_trim(&mut m, false);
            m.trim = new;
        }
    }
    update_trim_text(app);
}

/// Undo (back) or redo (forward) of the trim range.
fn trim_step(app: &Play, undo: bool) {
    {
        let mut m = app.media.borrow_mut();
        let popped = if undo {
            m.trim_undo.pop()
        } else {
            m.trim_redo.pop()
        };
        let Some(prev) = popped else { return };
        let current = m.trim;
        if undo {
            m.trim_redo.push(current);
        } else {
            m.trim_undo.push(current);
        }
        m.trim = prev;
        m.trim_edit_at = None;
    }
    update_trim_text(app);
}

/// Discard: the trim goes back to the whole file (undoable).
fn trim_discard(app: &Play) {
    {
        let mut m = app.media.borrow_mut();
        let dur = m.info.as_ref().map_or(0, |i| i.duration_ms);
        if m.trim != (0, dur) {
            record_trim(&mut m, true);
            m.trim = (0, dur);
        }
    }
    update_trim_text(app);
}

fn share(app: &Play) {
    let Some(path) = app.media.borrow().path.clone() else {
        return;
    };
    if let Err(e) =
        rimelight_platform::share_file(app::main_hwnd(app), &path, &files::file_name(&path))
    {
        toast(Tone::Danger, "Could not share", e.to_string());
    }
}

/// Save: replaces the open file with the trimmed range, after a question (the same native dialog as the viewer's).
fn save_in_place(app: &Play) {
    let (path, (s, e)) = {
        let m = app.media.borrow();
        let Some(path) = m.path.clone() else { return };
        (path, m.trim)
    };
    let play = app.clone();
    app::ask(
        app,
        "Replace the original?",
        &files::file_name(&path),
        "The file is replaced by the trimmed version. The cut parts can't be brought back.",
        "Replace",
        "",
        move |_, choice| {
            if choice == 0 {
                replace_with_trim(&play, path, s, e);
            }
        },
    );
}

fn replace_with_trim(app: &Play, path: PathBuf, s: u64, e: u64) {
    let ext = files::ext_of(&path);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Clip")
        .to_string();
    let tmp = path.with_file_name(format!("{stem} (trimming).{ext}"));
    // The file is let go first, so it can be replaced.
    let generation = {
        let mut m = app.media.borrow_mut();
        m.take_player();
        m.generation = app::next_ticket();
        m.generation
    };
    let slot = app.slot as i32;
    player_ui(app).set_exporting(true);
    std::thread::spawn(move || {
        let result = export::trim(&path, &tmp, s, e)
            .and_then(|()| std::fs::rename(&tmp, &path).map_err(|err| err.to_string()));
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        post(move |_| {
            match result {
                Ok(()) => toast(Tone::Success, "Saved", files::file_name(&path)),
                // Nothing was replaced: the player comes back on the same file.
                Err(err) => toast(Tone::Danger, "Could not save", err.to_string()),
            }
            with_play(slot, |a| {
                // The tab may have been closed, or shows another file by now.
                if a.media.borrow().generation == generation {
                    player_ui(a).set_exporting(false);
                    open_in(a, &path);
                }
            });
        });
    });
}

fn trim_save(app: &Play) {
    let (path, (s, e)) = {
        let m = app.media.borrow();
        let Some(path) = m.path.clone() else { return };
        (path, m.trim)
    };
    let ext = files::ext_of(&path);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Clip")
        .to_string();
    let suggested = format!("{stem} (trimmed).{ext}");
    let mut d = rfd::FileDialog::new()
        .set_title("Save trimmed copy")
        .set_file_name(&suggested)
        .add_filter(ext.to_uppercase(), &[ext.as_str()]);
    if let Some(dir) = path.parent() {
        d = d.set_directory(dir);
    }
    let Some(out) = d.save_file() else { return };
    if out == path {
        toast(
            Tone::Warning,
            "Pick another name",
            "The trimmed copy can't replace the file that is open.",
        );
        return;
    }
    player_ui(app).set_exporting(true);
    let slot = app.slot as i32;
    let generation = app.media.borrow().generation;
    std::thread::spawn(move || {
        let result = export::trim(&path, &out, s, e);
        post(move |a| {
            with_play(slot, |play| {
                if play.media.borrow().generation == generation {
                    player_ui(play).set_exporting(false);
                    if result.is_ok() {
                        player_ui(play).set_trim_mode(false);
                    }
                }
            });
            match result {
                Ok(()) => {
                    toast(Tone::Success, "Saved", files::file_name(&out));
                    remember(a, &out);
                }
                Err(err) => toast(Tone::Danger, "Could not trim", err.to_string()),
            }
        });
    });
}

/// The audio and video keys (the focused player). MediaShell.key sends each key as a keymap chord, and each binding is an action of
/// the `player` scope. Ctrl keys are not the player's. Returns true when the key was used.
pub fn on_key(app: &Play, chord: &Chord) -> bool {
    if chord.mods.ctrl {
        return false;
    }
    let keymap = rimelight_keymap::current();
    let Some(id) = keymap.lookup(&[crate::keymap::PLAYER_SCOPE], chord) else {
        return false;
    };
    // Shift makes a seek 30 seconds rather than 5.
    let step = if chord.mods.shift { 30_000 } else { 5_000 };
    match id {
        "media.player.toggle-play" => {
            toggle_play(app);
        }
        "media.player.seek-back" => {
            skip(app, -step);
        }
        "media.player.seek-forward" => {
            skip(app, step);
        }
        "media.player.volume-up" => {
            change_volume(app, 0.05);
        }
        "media.player.volume-down" => {
            change_volume(app, -0.05);
        }
        "media.player.slower" => {
            speed_step(app, -1);
        }
        "media.player.faster" => {
            speed_step(app, 1);
        }
        "media.player.normal-speed" => {
            set_speed(app, 1.0);
        }
        "media.player.subs-earlier" => {
            sub_delay(app, -100);
        }
        "media.player.subs-later" => {
            sub_delay(app, 100);
        }
        "media.player.subs-smaller" => {
            sub_size(app, -1);
        }
        "media.player.subs-larger" => {
            sub_size(app, 1);
        }
        "media.player.subs-toggle" => {
            toggle_subs(app);
        }
        "media.player.mute" => {
            toggle_mute(app);
        }
        "media.player.fullscreen" => {
            app::toggle_full_screen(app);
        }
        "media.player.info" => {
            toggle_info(app);
        }
        "media.player.loop" => {
            cycle_loop(app);
        }
        "media.player.next" => {
            play_step(app, 1);
        }
        "media.player.previous" => {
            play_step(app, -1);
        }
        "media.player.frame-back" => {
            step_frame(app, false);
        }
        "media.player.frame-forward" => {
            step_frame(app, true);
        }
        "media.player.start" => {
            seek_fraction(app, 0.0);
        }
        _ => return false,
    }
    true
}

/// Pushes the speed to the control's label and value. Each is set only when it differs, so the slider in the
/// flyout is not reset by its own change.
fn refresh_speeds(app: &Play) {
    let current = app.media.borrow().speed;
    let p = player_ui(app);
    let text = speed_label(current);
    if p.get_speed_text().as_str() != text {
        p.set_speed_text(text.into());
    }
    if (p.get_speed_value() - current).abs() > 0.0001 {
        p.set_speed_value(current);
    }
}

/// Sets the speed without a message (the flyout's slider and presets call this). Does nothing when it is unchanged.
fn apply_speed(app: &Play, speed: f32) {
    {
        let mut m = app.media.borrow_mut();
        if (m.speed - speed).abs() < 0.001 {
            return;
        }
        m.speed = speed;
        if let Some(pl) = m.player.as_ref() {
            pl.set_speed(speed);
        }
    }
    refresh_speeds(app);
}

fn set_speed(app: &Play, speed: f32) {
    apply_speed(app, speed);
    toast(Tone::Info, format!("Speed {}", speed_label(speed)), "");
}

/// Moves the start or the end of the trim range to a fraction of the timeline (from a drag on a handle).
fn trim_drag(app: &Play, start: bool, frac: f32) {
    {
        let mut m = app.media.borrow_mut();
        let dur = m.info.as_ref().map_or(0, |i| i.duration_ms);
        let ms = (f64::from(frac.clamp(0.0, 1.0)) * dur as f64) as u64;
        let (s, e) = m.trim;
        let new = if start {
            (ms.min(e.saturating_sub(100)), e)
        } else {
            (s, ms.max(s + 100).min(dur))
        };
        if new != m.trim {
            record_trim(&mut m, false);
            m.trim = new;
        }
    }
    update_trim_text(app);
}

/// The start handle was clicked or dragged: plays again from the trim start.
fn trim_restart(app: &Play) {
    let mut m = app.media.borrow_mut();
    let start = m.trim.0;
    if let Some(pl) = m.player.as_ref() {
        pl.seek(start);
        pl.play();
    }
    m.trim_wrap_at = Some(Instant::now());
}

/// The speaker layout of a channel count ("stereo", "5.1", or "3 ch").
fn channel_name(n: u16) -> String {
    match n {
        0 => String::new(),
        1 => "mono".to_string(),
        2 => "stereo".to_string(),
        6 => "5.1".to_string(),
        8 => "7.1".to_string(),
        n => format!("{n} ch"),
    }
}

/// The Details panel text: one "Label: value" line per fact the file has, then the folder and the date changed.
/// Audio and video files share it; a video file also shows its picture's codec and size.
fn info_detail(path: &Path, info: &MediaInfo) -> String {
    let mut lines: Vec<String> = Vec::new();
    if !info.container.is_empty() {
        lines.push(format!("Format: {}", info.container.to_uppercase()));
    }
    if info.video.is_some() {
        if !info.video_codec.is_empty() {
            lines.push(format!("Video codec: {}", info.video_codec));
        }
        lines.push(format!("Resolution: {} × {}", info.width, info.height));
        if info.fps > 0.0 {
            lines.push(format!("Frame rate: {:.2} fps", info.fps));
        }
    }
    lines.push(format!("Duration: {}", files::clock(info.duration_ms)));
    if info.bitrate > 0 {
        lines.push(format!("Bitrate: {} kbps", info.bitrate / 1000));
    }
    if !info.audio_codec.is_empty() {
        lines.push(format!("Audio codec: {}", info.audio_codec));
        if info.sample_rate > 0 {
            lines.push(format!(
                "Sample rate: {} kHz",
                f64::from(info.sample_rate) / 1000.0
            ));
        }
        if info.channels > 0 {
            lines.push(format!("Channels: {}", channel_name(info.channels)));
        }
    }
    for (label, value) in &info.tags {
        lines.push(format!("{label}: {value}"));
    }
    if let Ok(meta) = std::fs::metadata(path) {
        lines.push(format!("Size: {}", files::human_size(meta.len())));
        if let Ok(modified) = meta.modified()
            && let Ok(age) = modified.elapsed()
        {
            let days = age.as_secs() / 86_400;
            lines.push(match days {
                0 => "Changed today".to_string(),
                1 => "Changed yesterday".to_string(),
                d => format!("Changed {d} days ago"),
            });
        }
    }
    lines.push(String::new());
    lines.push(files::folder_name(path));
    lines.join("\n")
}

/// Shows or hides the Details panel (the info button, or the I key).
fn toggle_info(app: &Play) {
    let p = player_ui(app);
    p.set_show_info(!p.get_show_info());
}

/// The status bar text: codec, bitrate, sample rate and channels (or resolution and fps), duration and size.
fn meta_text(path: &Path, info: &MediaInfo) -> String {
    let mut parts: Vec<String> = Vec::new();
    if info.video.is_some() {
        parts.push(info.video_codec.clone());
        parts.push(format!("{} × {}", info.width, info.height));
        if info.fps > 0.0 {
            parts.push(format!("{:.2} fps", info.fps));
        }
    }
    if !info.audio_codec.is_empty() {
        parts.push(info.audio_codec.clone());
        if info.sample_rate > 0 {
            parts.push(format!("{} kHz", f64::from(info.sample_rate) / 1000.0));
        }
        parts.push(channel_name(info.channels));
    }
    if info.bitrate > 0 {
        parts.push(format!("{} kbps", info.bitrate / 1000));
    }
    parts.push(files::clock(info.duration_ms));
    if let Ok(meta) = std::fs::metadata(path) {
        parts.push(files::human_size(meta.len()));
    }
    parts.retain(|s| !s.is_empty());
    parts.join("  |  ")
}

fn speed_step(app: &Play, delta: i32) {
    let current = app.media.borrow().speed;
    let i = SPEEDS
        .iter()
        .position(|s| (*s - current).abs() < 0.001)
        .unwrap_or(3) as i32;
    let next = (i + delta).clamp(0, SPEEDS.len() as i32 - 1) as usize;
    set_speed(app, SPEEDS[next]);
}

fn sub_delay(app: &Play, change_ms: i64) {
    let ms = {
        let mut m = app.media.borrow_mut();
        m.sub_delay_ms = if change_ms == 0 {
            0
        } else {
            (m.sub_delay_ms + change_ms).clamp(-600_000, 600_000)
        };
        if let Some(pl) = m.player.as_ref() {
            pl.set_sub_delay(m.sub_delay_ms);
        }
        m.sub_delay_ms
    };
    let text = if ms == 0 {
        "0 ms".to_string()
    } else {
        format!("{ms:+} ms")
    };
    player_ui(app).set_sub_delay_text(text.clone().into());
    toast(Tone::Info, format!("Subtitle delay {text}"), "");
}

fn sub_size(app: &Play, delta: i32) {
    let scale = {
        let mut m = app.media.borrow_mut();
        m.sub_scale = if delta == 0 {
            1.0
        } else {
            (m.sub_scale + 0.1 * delta as f32).clamp(0.5, 3.0)
        };
        m.sub_scale
    };
    player_ui(app).set_sub_scale(scale);
    toast(
        Tone::Info,
        format!("Subtitle size {}%", (scale * 100.0).round()),
        "",
    );
}

/// V: subtitles off, and back to the last choice.
fn toggle_subs(app: &Play) {
    let (current, before) = {
        let m = app.media.borrow();
        (m.sub.clone(), m.sub_before_off.clone())
    };
    if current != SubChoice::Off {
        app.media.borrow_mut().sub_before_off = Some(current);
        set_sub(app, SubChoice::Off);
        toast(Tone::Info, "Subtitles off", "");
    } else if let Some(b) = before {
        set_sub(app, b);
        toast(Tone::Info, "Subtitles on", "");
    } else {
        // Nothing chosen yet: the first text track, else a file beside the video.
        let first = {
            let m = app.media.borrow();
            let stream = m
                .info
                .as_ref()
                .and_then(|i| i.subtitles.first().map(|t| SubChoice::Stream(t.index)));
            stream.or_else(|| m.sub_files.first().map(|f| SubChoice::File(f.clone())))
        };
        match first {
            Some(c) => {
                set_sub(app, c);
                toast(Tone::Info, "Subtitles on", "");
            }
            None => toast(
                Tone::Warning,
                "This video has no subtitles",
                "Add a file from the subtitles menu.",
            ),
        }
    }
    refresh_tracks(app);
}

fn show_sub_picture(
    app: &Play,
    picture: Option<std::sync::Arc<rimelight_media::engine::bitmap_sub::SubPicture>>,
) {
    let p = player_ui(app);
    let key = picture
        .as_ref()
        .map_or(0, |pic| std::sync::Arc::as_ptr(pic) as usize);
    if app.media.borrow().shown_sub_picture == key {
        return;
    }
    app.media.borrow_mut().shown_sub_picture = key;
    let Some(pic) = picture else {
        p.set_has_sub_picture(false);
        return;
    };
    let (vw, vh) = (p.get_video_w().max(1) as f32, p.get_video_h().max(1) as f32);
    let buf =
        slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&pic.rgba, pic.w, pic.h);
    p.set_sub_picture(slint::Image::from_rgba8(buf));
    p.set_sub_x(pic.x as f32 / vw);
    p.set_sub_y(pic.y as f32 / vh);
    p.set_sub_w(pic.w as f32 / vw);
    p.set_sub_h(pic.h as f32 / vh);
    p.set_has_sub_picture(true);
}
/// Repeat: off, then once more, then forever.
fn cycle_loop(app: &Play) {
    let mode = {
        let mut m = app.media.borrow_mut();
        m.loop_mode = (m.loop_mode + 1) % 3;
        m.repeated = false;
        if let Some(pl) = m.player.as_ref() {
            pl.set_looping(m.loop_mode == 2);
        }
        m.loop_mode
    };
    player_ui(app).set_loop_mode(mode);
    toast(
        Tone::Info,
        ["Repeat off", "Repeat once", "Repeat forever"][mode as usize],
        "",
    );
}

/// Closes the file's tab: stops playback and frees the player and its pictures.
pub fn close(app: &Play) {
    let path = app.media.borrow().path.clone();
    app.media.borrow_mut().take_player();
    app::remove_tab(app, Route::Player(app.slot), path);
    app.media.replace(MediaState::default());
    app::free_slot(&app.players, app.slot);
    reset_rows(app, app.slot);
}
