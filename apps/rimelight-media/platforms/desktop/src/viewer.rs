//! The picture page: open (in the background), browse the folder, zoom, crop, rotate, flip, resize, markup and save.
//! The canvas (Ctrl+N) is a new blank picture with no file: it uses the same markup engine. Each open picture has a tab and
//! a `Pic`: its state, and its row (slot) in the lists the window draws.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use slint::{ComponentHandle as _, Model as _, ModelRc, SharedString, VecModel};

use crate::app::{self, App, post, remember, toast, update_title, with_app};
use crate::files;
use crate::picture;
use crate::ui;
use media_nav::Route;
use rimelight_keymap::Chord;
use rimelight_picture::{Mark, Picture};
use rimelight_ui_kit::toast::Tone;

/// A mark being moved, or one of its box handles dragged to resize it.
#[derive(Clone)]
struct Grab {
    index: usize,
    /// The handle held: -1 left or top, 0 middle, 1 right or bottom, for x and y, or ROTATE for the rotate knob (None
    /// moves the mark).
    handle: Option<(i8, i8)>,
    start: (f32, f32),
    origin: Mark,
    /// Shift was held when the handle was pressed: a corner drag keeps the box's proportions.
    keep_ratio: bool,
}

/// The code of a mark's rotate knob, where a resize handle's code is (-1..=1, -1..=1).
const ROTATE: (i8, i8) = (9, 9);

/// How far above the box the rotate knob sits, in reach units (the reach is a handle's hit radius).
const ROTATE_GAP: f32 = 1.5;

/// The handles of a mark, in its unrotated frame: the resize squares (the 4 corners and the 4 edge middles; an axis the box
/// has no extent along has none across it) and the rotate knob above the box. Each has its code and its position.
fn local_handles(m: &Mark, reach: f32) -> Vec<((i8, i8), (f32, f32))> {
    let (bx, by, bw, bh) = m.bounds();
    let mut out = Vec::new();
    for hx in -1i8..=1 {
        for hy in -1i8..=1 {
            if (hx == 0 && hy == 0) || (hx != 0 && bw < 1.0) || (hy != 0 && bh < 1.0) {
                continue;
            }
            let px = bx + bw * (hx + 1) as f32 / 2.0;
            let py = by + bh * (hy + 1) as f32 / 2.0;
            out.push(((hx, hy), (px, py)));
        }
    }
    out.push((ROTATE, (bx + bw / 2.0, by - reach * ROTATE_GAP)));
    out
}

/// The handle of a mark's box under (x, y), if any, within `reach`: a resize square, or ROTATE for the rotate knob. The
/// pointer is taken into the mark's unrotated frame, where the handles sit.
fn handle_at(m: &Mark, x: f32, y: f32, reach: f32) -> Option<(i8, i8)> {
    if m.points.is_empty() {
        return None;
    }
    let (lx, ly) = m.to_local(x, y);
    let mut best = None;
    let mut best_d = reach;
    for (code, (px, py)) in local_handles(m, reach) {
        let d = (px - lx).hypot(py - ly);
        if d <= best_d {
            best_d = d;
            best = Some(code);
        }
    }
    best
}

/// A picture-space drag taken into a mark's unrotated frame (the frame turns back by the mark's angle).
fn unturn(m: &Mark, dx: f32, dy: f32) -> (f32, f32) {
    let (s, c) = (-m.angle).sin_cos();
    (dx * c - dy * s, dx * s + dy * c)
}

/// The point of a mark's unrotated box that stays put while a resize handle drags: the side or corner opposite it.
fn anchor_of(m: &Mark, hx: i8, hy: i8) -> (f32, f32) {
    let (x, y, w, h) = m.bounds();
    let ax = match hx {
        -1 => x + w,
        1 => x,
        _ => x + w / 2.0,
    };
    let ay = match hy {
        -1 => y + h,
        1 => y,
        _ => y + h / 2.0,
    };
    (ax, ay)
}

/// The mark's box outline (turned with it) and the stalk from its top edge to the rotate knob: a path in picture pixels.
fn box_commands(m: &Mark, reach: f32) -> String {
    let (x, y, w, h) = m.bounds();
    let at = |px: f32, py: f32| {
        let (wx, wy) = m.to_world(px, py);
        format!("{wx:.1} {wy:.1}")
    };
    format!(
        "M {} L {} L {} L {} Z M {} L {}",
        at(x, y),
        at(x + w, y),
        at(x + w, y + h),
        at(x, y + h),
        at(x + w / 2.0, y),
        at(x + w / 2.0, y - reach * ROTATE_GAP)
    )
}

/// The resize cursor for a handle of a mark turned by `angle`: the nearest of the four resize cursors to the handle's
/// direction on screen (1 ew, 2 ns, 3 nwse, 4 nesw; the Viewer.hover-cursor codes).
fn resize_cursor(angle: f32, hx: i8, hy: i8) -> i32 {
    let (dx, dy) = (f32::from(hx), f32::from(hy));
    let (s, c) = angle.sin_cos();
    let (vx, vy) = (dx * c - dy * s, dx * s + dy * c);
    // A resize line has no direction, so its angle is taken over half a turn.
    let deg = vy.atan2(vx).to_degrees().rem_euclid(180.0);
    let gap = |a: f32| {
        let d = (deg - a).abs();
        d.min(180.0 - d)
    };
    [(0.0, 1), (90.0, 2), (45.0, 3), (135.0, 4)]
        .into_iter()
        .min_by(|a, b| gap(a.0).total_cmp(&gap(b.0)))
        .map_or(0, |a| a.1)
}

/// The pixel of `pic` under the picture-space point (x, y), if it is inside the picture.
fn pixel_at(pic: &Picture, x: f32, y: f32) -> Option<[u8; 3]> {
    if x < 0.0 || y < 0.0 {
        return None;
    }
    let (px, py) = (x as u32, y as u32);
    if px >= pic.w || py >= pic.h {
        return None;
    }
    let i = ((py * pic.w + px) * 4) as usize;
    Some([pic.rgba[i], pic.rgba[i + 1], pic.rgba[i + 2]])
}

/// The mark resized by dragging its handle (hx, hy) by (dx, dy) picture pixels: the opposite side stays put and every
/// point scales within the box. Strokes and shapes keep their stroke width; text scales its font size instead.
/// With `keep` (Shift held) a corner drag keeps the box's own proportions: the height follows the width.
fn resized(origin: &Mark, hx: i8, hy: i8, dx: f32, dy: f32, keep: bool) -> Mark {
    let (x0, y0, w, h) = origin.bounds();
    let (mut nl, mut nr, mut nt, mut nb) = (x0, x0 + w, y0, y0 + h);
    match hx {
        -1 => nl = (nl + dx).min(nr - 1.0),
        1 => nr = (nr + dx).max(nl + 1.0),
        _ => {}
    }
    match hy {
        -1 => nt = (nt + dy).min(nb - 1.0),
        1 => nb = (nb + dy).max(nt + 1.0),
        _ => {}
    }
    if keep && hx != 0 && hy != 0 && w >= 1.0 && h >= 1.0 {
        // The opposite corner stays put; the dragged side moves to the height the width gives at the original ratio.
        let nh = (nr - nl) * h / w;
        if hy == 1 {
            nb = nt + nh;
        } else {
            nt = nb - nh;
        }
    }
    let (nw, nh) = (nr - nl, nb - nt);
    let mut m = origin.clone();
    if origin.kind == 4 {
        // Text: the font scales with the box (height for an edge, the mean of both for a corner).
        let (rx, ry) = (
            if w >= 1.0 { nw / w } else { 1.0 },
            if h >= 1.0 { nh / h } else { 1.0 },
        );
        let f = match (hx, hy) {
            (0, _) => ry,
            (_, 0) => rx,
            _ => (rx + ry) / 2.0,
        }
        .max(0.05);
        m.width = origin.width * f;
        if let Some(p) = m.points.first_mut() {
            *p = (
                if hx == -1 { nl } else { x0 },
                if hy == -1 { nt } else { y0 },
            );
        }
        return m;
    }
    let map_x = |px: f32| {
        if w >= 1.0 {
            nl + (px - x0) / w * nw
        } else {
            px + (nl - x0)
        }
    };
    let map_y = |py: f32| {
        if h >= 1.0 {
            nt + (py - y0) / h * nh
        } else {
            py + (nt - y0)
        }
    };
    m.points = origin
        .points
        .iter()
        .map(|&(px, py)| (map_x(px), map_y(py)))
        .collect();
    m
}

#[derive(Default)]
pub struct ViewState {
    pub path: Option<PathBuf>,
    /// What Revert goes back to, kept only when it isn't already held elsewhere: while it is None, the picture as opened
    /// is the oldest Undo step (history[0]), or `pic` itself when there is no Undo step. It is set when the Undo cap drops
    /// that oldest step (push_history), or for an animation frozen on a frame other than the first (freeze_anim). So an
    /// opened picture is held once, not twice.
    original: Option<Picture>,
    pic: Option<Picture>,
    folder: Vec<PathBuf>,
    /// `folder` is the pictures opened together, not the whole folder: browsing keeps the list.
    is_set: bool,
    index: usize,
    marks: Vec<Mark>,
    /// The marks before each markup change (Undo) and the ones taken back (Redo), newest last.
    marks_undo: Vec<Vec<Mark>>,
    marks_redo: Vec<Vec<Mark>>,
    drawing: Option<Mark>,
    text_at: Option<(f32, f32)>,
    generation: u64,
    file_size: u64,
    /// Frames of an animated GIF or WebP, their pictures for the screen (made on first show) and the one showing.
    anim: Option<Rc<rimelight_picture::Animation>>,
    anim_images: Vec<Option<slint::Image>>,
    anim_frame: usize,
    anim_playing: bool,
    anim_timer: slint::Timer,
    /// Earlier versions of the picture (Undo) and undone ones (Redo), newest last.
    history: Vec<Picture>,
    future: Vec<Picture>,
    /// Filmstrip: its thumbnails (for the folder in thumbs_dir) and the pictures picked to compare.
    thumbs: Option<Rc<VecModel<ui::Thumb>>>,
    thumbs_dir: Option<PathBuf>,
    thumbs_gen: u64,
    picked: Vec<usize>,
    /// Canvas: a new document with no file, and its background colour.
    pub canvas: bool,
    canvas_bg: [u8; 4],
    /// The rectangle selection (picture pixels: x, y, width, height), and a rectangle being dragged out.
    sel: Option<(f32, f32, f32, f32)>,
    selecting: Option<(f32, f32)>,
    /// The mark picked for moving or resizing, and the drag in progress.
    selected: Option<usize>,
    grab: Option<Grab>,
    /// The hand tool's drag on empty space: the press (picture space) and the pan it started from.
    pan_grab: Option<(f32, f32, f32, f32)>,
    /// Slint images of the picture marks (made once per picture, kept while the mark exists).
    mark_images: Vec<(Arc<Picture>, slint::Image)>,
    /// The eyedropper's picture: the rendered picture (marks burned in), flattened once when the tool is up and the
    /// picture or marks change, with its Slint image for the loupe. None when the eyedropper is not up.
    loupe: Option<(Picture, slint::Image)>,
    /// The slideshow: running (on) and the timer that moves on to the next picture every SLIDESHOW_SECS.
    slideshow: bool,
    slideshow_timer: slint::Timer,
    /// The committed pixel eraser strokes last burned into the picture (their count and point total), and whether the
    /// picture shows that composite now.
    erased: Cell<((usize, usize), bool)>,
}

/// Seconds each picture stays on screen in the slideshow.
const SLIDESHOW_SECS: u64 = 4;

/// Picture edits kept for Undo and Redo, capped by their total size (a large photo or canvas is tens of MB per step).
const HISTORY_BYTES: usize = 256 * 1024 * 1024;
/// Marks undo steps are small (vectors), so they are capped by count.
const MAX_MARKS_HISTORY: usize = 100;

/// Adds a picture to an undo or redo stack, dropping the oldest steps while the stack is over HISTORY_BYTES.
fn keep_picture(stack: &mut Vec<Picture>, pic: Picture) {
    stack.push(pic);
    let mut total: usize = stack.iter().map(|p| p.rgba.len()).sum();
    while total > HISTORY_BYTES && !stack.is_empty() {
        total -= stack.remove(0).rgba.len();
    }
}

/// Adds a picture to the Undo stack, like keep_picture. The first step the cap drops while `original` is empty is the
/// picture as opened: it is moved into `original` for Revert (no copy).
fn push_history(s: &mut ViewState, pic: Picture) {
    s.history.push(pic);
    let mut total: usize = s.history.iter().map(|p| p.rgba.len()).sum();
    while total > HISTORY_BYTES && !s.history.is_empty() {
        let old = s.history.remove(0);
        total -= old.rgba.len();
        if s.original.is_none() {
            s.original = Some(old);
        }
    }
}
/// Paint bucket: how far a pixel's colour may differ from the seed's (per channel).
const FILL_TOLERANCE: u8 = 16;

/// The tools and colours, shared by every open picture.
fn tools(app: &Rc<App>) -> ui::Viewer<'_> {
    app.ui.global::<ui::Viewer>()
}

/// One open picture: the app, its row (slot) in the window's lists, and its state.
#[derive(Clone)]
pub struct Pic {
    app: Rc<App>,
    pub slot: usize,
    pub view: Rc<RefCell<ViewState>>,
}

impl std::ops::Deref for Pic {
    type Target = Rc<App>;

    fn deref(&self) -> &Rc<App> {
        &self.app
    }
}

/// The picture in `slot`, if one is open there.
pub fn pic(app: &Rc<App>, slot: usize) -> Option<Pic> {
    let view = app.pics.borrow().get(slot)?.clone()?;
    Some(Pic {
        app: Rc::clone(app),
        slot,
        view,
    })
}

/// Every open picture.
pub fn pics(app: &Rc<App>) -> Vec<Pic> {
    let count = app.pics.borrow().len();
    (0..count).filter_map(|slot| pic(app, slot)).collect()
}

/// Runs `f` on the picture in `slot`, if it is still open (UI thread only).
fn with_pic(slot: i32, f: impl FnOnce(&Pic)) {
    with_app(|a| {
        if let Some(pic) = pic(a, slot.max(0) as usize) {
            f(&pic);
        }
    });
}

/// As `with_pic`, for a click in the picture's pane or in its toolbar: the pane takes the focus first.
fn act(slot: i32, f: impl FnOnce(&Pic)) {
    with_pic(slot, |pic| {
        app::focus_page(pic, Route::Image(pic.slot));
        f(pic);
    });
}

/// The window's row of one open picture. Everything else of the `Viewer` global is reached through it too.
struct ViewRow<'a> {
    all: ui::Viewer<'a>,
    slot: usize,
}

impl<'a> std::ops::Deref for ViewRow<'a> {
    type Target = ui::Viewer<'a>;

    fn deref(&self) -> &ui::Viewer<'a> {
        &self.all
    }
}

impl ViewRow<'_> {
    ui::row_fields! { get_docs:
        get get_pic_w pic_w: i32;
        set set_pic_w pic_w: i32;
        get get_pic_h pic_h: i32;
        set set_pic_h pic_h: i32;
        set set_loading loading: bool;
        set set_error error: SharedString;
        set set_position position: SharedString;
        set set_has_prev has_prev: bool;
        set set_has_next has_next: bool;
        get get_dirty dirty: bool;
        set set_dirty dirty: bool;
        get get_show_info show_info: bool;
        set set_show_info show_info: bool;
        set set_info_name info_name: SharedString;
        set set_info_detail info_detail: SharedString;
        get get_mode mode: SharedString;
        set set_mode mode: SharedString;
        set set_crop_aspect crop_aspect: f32;
        set set_canvas canvas: bool;
        set set_canvas_transparent canvas_transparent: bool;
        set set_can_undo can_undo: bool;
        set set_can_redo can_redo: bool;
        get get_resize_w resize_w: SharedString;
        set set_resize_w resize_w: SharedString;
        get get_resize_h resize_h: SharedString;
        set set_resize_h resize_h: SharedString;
        get get_resize_keep resize_keep: bool;
        get get_animated animated: bool;
        set set_animated animated: bool;
        set set_anim_playing anim_playing: bool;
        set set_facts_text facts_text: SharedString;
        set set_can_share can_share: bool;
        set set_thumbs thumbs: ModelRc<ui::Thumb>;
        get get_comparing comparing: bool;
        set set_comparing comparing: bool;
        get get_compare_images compare_images: ModelRc<slint::Image>;
        set set_compare_images compare_images: ModelRc<slint::Image>;
        set set_compare_cols compare_cols: i32;
        set set_compare_rows compare_rows: i32;
        set set_slideshow_on slideshow_on: bool;
    }

    ui::row_fields! { get_live:
        get get_fit fit: bool;
        set set_fit fit: bool;
        get get_scale scale: f32;
        set set_scale scale: f32;
        get get_pan_x pan_x: f32;
        set set_pan_x pan_x: f32;
        get get_pan_y pan_y: f32;
        set set_pan_y pan_y: f32;
        get get_crop_x crop_x: f32;
        set set_crop_x crop_x: f32;
        get get_crop_y crop_y: f32;
        set set_crop_y crop_y: f32;
        get get_crop_w crop_w: f32;
        set set_crop_w crop_w: f32;
        get get_crop_h crop_h: f32;
        set set_crop_h crop_h: f32;
        set set_marks marks: ModelRc<ui::Mark>;
        set set_has_sel has_sel: bool;
        set set_sel_x sel_x: f32;
        set set_sel_y sel_y: f32;
        set set_sel_w sel_w: f32;
        set set_sel_h sel_h: f32;
        set set_has_box has_box: bool;
        set set_box_commands box_commands: SharedString;
        set set_box_handles box_handles: ModelRc<ui::MarkHandle>;
        get get_hover_cursor hover_cursor: i32;
        set set_hover_cursor hover_cursor: i32;
        set set_loupe_hex loupe_hex: SharedString;
        set set_loupe_swatch loupe_swatch: slint::Color;
        set set_text_x text_x: f32;
        set set_text_y text_y: f32;
        set set_frame_text frame_text: SharedString;
        get get_fit_scale fit_scale: f32;
    }

    fn set_picture(&self, picture: slint::Image) {
        self.all.get_pictures().set_row_data(self.slot, picture);
    }

    fn set_loupe_image(&self, picture: slint::Image) {
        self.all.get_loupes().set_row_data(self.slot, picture);
    }
}

fn viewer(app: &Pic) -> ViewRow<'_> {
    ViewRow {
        all: tools(app),
        slot: app.slot,
    }
}

/// The rows of a picture that has just been opened, or closed.
fn reset_rows(app: &Rc<App>, slot: usize) {
    let v = tools(app);
    v.get_docs().set_row_data(
        slot,
        ui::ViewDoc {
            pic_w: 1,
            pic_h: 1,
            resize_keep: true,
            compare_cols: 1,
            compare_rows: 1,
            ..Default::default()
        },
    );
    v.get_live().set_row_data(
        slot,
        ui::ViewLive {
            fit: true,
            scale: 1.0,
            fit_scale: 1.0,
            crop_w: 1.0,
            crop_h: 1.0,
            text_x: -1.0,
            text_y: -1.0,
            ..Default::default()
        },
    );
    v.get_pictures().set_row_data(slot, slint::Image::default());
    v.get_loupes().set_row_data(slot, slint::Image::default());
}

/// A new, empty picture: it has no tab yet (app::show opens one).
fn add(app: &Rc<App>) -> Pic {
    let v = tools(app);
    let (slot, added) = app::take_slot(&app.pics);
    if added {
        app::push_row(&v.get_docs());
        app::push_row(&v.get_live());
        app::push_row(&v.get_pictures());
        app::push_row(&v.get_loupes());
    }
    reset_rows(app, slot);
    pic(app, slot).expect("the slot was just filled")
}

pub fn wire(app: &Rc<App>) {
    let v = tools(app);
    v.on_prev(|slot| act(slot, |a| step(a, -1)));
    v.on_next(|slot| act(slot, |a| step(a, 1)));
    v.on_rotate(|slot| act(slot, |a| edit(a, rimelight_picture::rotate_cw)));
    v.on_flip(|slot, lr| {
        act(slot, move |a| {
            edit(a, move |p| rimelight_picture::flip(p, lr))
        })
    });
    v.on_set_mode(|slot, m| act(slot, |a| set_mode(a, &m)));
    v.on_apply_crop(|slot| {
        act(slot, |a| {
            let v = viewer(a);
            let (x, y, w, h) = (
                v.get_crop_x(),
                v.get_crop_y(),
                v.get_crop_w(),
                v.get_crop_h(),
            );
            edit(a, move |p| rimelight_picture::crop(p, x, y, w, h));
            set_mode(a, "");
        })
    });
    v.on_crop_preset(|slot, aspect| act(slot, move |a| crop_preset(a, aspect)));
    v.on_resize_edited(|slot, width_changed| act(slot, move |a| resize_edited(a, width_changed)));
    v.on_apply_resize(|slot| {
        act(slot, |a| {
            let v = viewer(a);
            let (Ok(w), Ok(h)) = (
                v.get_resize_w().trim().parse::<u32>(),
                v.get_resize_h().trim().parse::<u32>(),
            ) else {
                toast(Tone::Warning, "Type a width and a height in pixels.", "");
                return;
            };
            if w == 0 || h == 0 || w > 30_000 || h > 30_000 {
                toast(
                    Tone::Warning,
                    "Width and height must be between 1 and 30000 pixels.",
                    "",
                );
                return;
            }
            edit(a, move |p| rimelight_picture::resize(p, w, h));
            set_mode(a, "");
        })
    });
    v.on_mark_begin(|slot, x, y| act(slot, move |a| mark_begin(a, x, y)));
    v.on_mark_move(|slot, x, y| with_pic(slot, move |a| mark_move(a, x, y)));
    v.on_mark_end(|slot| with_pic(slot, mark_end));
    v.on_mark_hover(|slot, x, y| with_pic(slot, move |a| mark_hover(a, x, y)));
    v.on_loupe_at(|slot, x, y| with_pic(slot, move |a| loupe_at(a, x, y)));
    v.on_commit_text(|slot| act(slot, commit_text));
    v.on_undo(|slot| act(slot, undo));
    v.on_redo(|slot| act(slot, redo));
    v.on_print(|slot| act(slot, print));
    v.on_share(|slot| act(slot, share));
    v.on_toggle_filmstrip(|slot| act(slot, |a| toggle_filmstrip(a)));
    v.on_toggle_slideshow(|slot| act(slot, slideshow_toggle));
    v.on_thumb_clicked(|slot, i, add| act(slot, move |a| thumb_clicked(a, i as usize, add)));
    v.on_close_compare(|slot| act(slot, close_compare));
    v.on_clear_marks(|slot| {
        act(slot, |a| {
            let mut s = a.view.borrow_mut();
            if !s.marks.is_empty() {
                snap_marks(&mut s);
                s.marks.clear();
            }
            s.selected = None;
            s.grab = None;
            drop(s);
            refresh_marks(a);
        })
    });
    v.on_apply_marks(|slot| {
        act(slot, |a| {
            let marks = std::mem::take(&mut a.view.borrow_mut().marks);
            if !marks.is_empty() {
                let on_canvas = a.view.borrow().canvas;
                edit(a, move |p| {
                    rimelight_picture::burn_marks(p, &marks, on_canvas)
                        .unwrap_or_else(|_| p.clone())
                });
            }
            set_mode(a, "");
        })
    });
    v.on_set_tool(|slot, t| act(slot, move |a| set_tool(a, t)));
    v.on_pick_colour(|slot, c| {
        act(slot, move |a| {
            pick_colour(a, [c.red(), c.green(), c.blue(), 255])
        })
    });
    v.on_pick_hex(|slot, t: SharedString| act(slot, move |a| pick_hex(a, &t)));
    v.on_picker_sync(|| with_app(picker_sync));
    v.on_picker_changed(|| with_app(picker_show));
    v.on_picker_use(|slot| act(slot, |a| picker_use(a)));
    v.on_picker_field(|i, t: SharedString| {
        with_app(move |a| picker_field(a, i.max(0) as usize, &t))
    });
    v.on_canvas_resize(
        |slot, w: SharedString, h: SharedString, transparent: bool| {
            act(slot, move |a| canvas_resize_typed(a, &w, &h, transparent));
        },
    );
    v.on_canvas_preset(|slot, p| act(slot, move |a| canvas_preset(a, p)));
    v.on_crop_selection(|slot| act(slot, crop_selection));
    v.on_cut_selection(|slot| act(slot, |a| remove_selection(a, true)));
    v.on_delete_selection(|slot| act(slot, |a| remove_selection(a, false)));
    v.on_save(|slot| act(slot, save));
    v.on_save_as(|slot| act(slot, save_as));
    v.on_copy(|slot| act(slot, copy));
    v.on_revert(|slot| {
        act(slot, |a| {
            // The X on a canvas closes it (after the in-app question when it has changes); a picture reverts its edits.
            if a.view.borrow().canvas {
                settle(a, close);
                return;
            }
            // The picture as opened: kept aside, else the oldest Undo step, else the picture showing (see `original`).
            let restored = {
                let mut s = a.view.borrow_mut();
                let orig = s
                    .original
                    .take()
                    .or_else(|| (!s.history.is_empty()).then(|| s.history.remove(0)));
                if let Some(p) = orig {
                    s.pic = Some(p);
                }
                if s.pic.is_some() {
                    clear_markup(&mut s);
                    s.history.clear();
                    s.future.clear();
                }
                s.pic.is_some()
            };
            if restored {
                show_picture(a, false);
                viewer(a).set_dirty(false);
                refresh_undo(a);
                refresh_marks(a);
            }
        })
    });
    v.on_toggle_info(|slot| {
        act(slot, |a| {
            viewer(a).set_show_info(!viewer(a).get_show_info())
        })
    });
    v.on_anim_toggle(|slot| act(slot, anim_toggle));
    v.on_anim_step(|slot, d| act(slot, move |a| anim_step(a, d)));
    v.on_save_frame(|slot| act(slot, save_frame));
    v.on_delete_current(|slot| act(slot, delete_current));
    v.on_open_folder(|slot| {
        act(slot, |a| {
            if let Some(p) = a.view.borrow().path.clone() {
                files::reveal(&p);
            }
        })
    });
    app.ui
        .global::<ui::MediaShell>()
        .on_new_canvas(|preset, w, h, transparent| {
            with_app(move |a| new_canvas(a, preset, &w, &h, transparent));
        });
}

/// Opens a picture file in a tab of its own, or goes to the tab that has it.
pub fn open(app: &Rc<App>, path: &Path) {
    open_new(app, path, None);
}

/// Opens several pictures at once, in one tab: the filmstrip shows only them, in the order given.
pub fn open_set(app: &Rc<App>, paths: &[PathBuf]) {
    if let Some(first) = paths.first() {
        open_new(app, first, Some(paths.to_vec()));
    }
}

fn open_new(app: &Rc<App>, path: &Path, set: Option<Vec<PathBuf>>) {
    let opened = pics(app)
        .into_iter()
        .find(|p| p.view.borrow().path.as_deref() == Some(path));
    let pic = match opened {
        // The file is open: its tab comes to the front, with its unsaved changes. A new set is shown in it.
        Some(pic) => {
            if let Some(set) = set {
                pic.view.borrow_mut().is_set = true;
                set_folder(&pic, path, set);
                update_position(&pic);
            }
            pic
        }
        None => {
            let pic = add(app);
            open_with(&pic, path, set);
            pic
        }
    };
    app::show(app, Route::Image(pic.slot));
}

/// The list of pictures that Next, Previous and the filmstrip walk, and the place of `path` in it.
fn set_folder(app: &Pic, path: &Path, folder: Vec<PathBuf>) {
    let mut s = app.view.borrow_mut();
    s.index = folder.iter().position(|p| p == path).unwrap_or(0);
    if s.folder != folder {
        // A new list of pictures: the filmstrip makes its thumbnails again.
        s.thumbs = None;
        s.thumbs_dir = None;
        s.thumbs_gen = app::next_ticket();
        s.picked.clear();
        s.folder = folder;
    }
}

/// Forgets the markup in progress and the marks (the picture itself stays).
/// Keeps the marks as they are now, as one Undo step (a new change clears Redo).
fn snap_marks(s: &mut ViewState) {
    let before = s.marks.clone();
    push_marks_undo(s, before);
}

/// Adds an Undo step holding the marks as they were before a change.
fn push_marks_undo(s: &mut ViewState, before: Vec<Mark>) {
    s.marks_undo.push(before);
    if s.marks_undo.len() > MAX_MARKS_HISTORY {
        s.marks_undo.remove(0);
    }
    s.marks_redo.clear();
}

fn clear_markup(s: &mut ViewState) {
    s.marks.clear();
    s.marks_undo.clear();
    s.marks_redo.clear();
    s.drawing = None;
    s.text_at = None;
    s.sel = None;
    s.selecting = None;
    s.selected = None;
    s.grab = None;
    s.mark_images.clear();
}

/// A canvas with changes not saved yet.
pub fn canvas_unsaved(app: &Pic) -> bool {
    let s = app.view.borrow();
    s.canvas && (viewer(app).get_dirty() || !s.marks.is_empty() || s.drawing.is_some())
}

/// Loads a picture file into this tab: the folder list is built at once, the pixels arrive from a worker thread.
fn open_with(app: &Pic, path: &Path, set: Option<Vec<PathBuf>>) {
    app.view.borrow_mut().is_set = set.is_some();
    set_folder(
        app,
        path,
        set.unwrap_or_else(|| files::sibling_pictures(path)),
    );
    let generation = {
        let mut s = app.view.borrow_mut();
        s.generation = app::next_ticket();
        s.canvas = false;
        s.path = Some(path.to_path_buf());
        s.pic = None;
        s.original = None;
        clear_markup(&mut s);
        s.file_size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        s.history.clear();
        s.future.clear();
        stop_anim(&mut s);
        s.generation
    };
    viewer(app).set_animated(false);
    viewer(app).set_canvas(false);
    let v = viewer(app);
    v.set_loading(true);
    v.set_error(SharedString::new());
    v.set_mode(SharedString::new());
    v.set_dirty(false);
    v.set_fit(true);
    v.set_pan_x(0.0);
    v.set_pan_y(0.0);
    v.set_info_name(files::file_name(path).into());
    update_position(app);
    refresh_marks(app);
    update_title(app);
    let slot = app.slot as i32;
    let p = path.to_path_buf();
    std::thread::spawn(move || {
        let animation = rimelight_picture::load_animation(&p);
        let result = match &animation {
            Some(anim) => Ok(anim.frames[0].0.clone()),
            None => rimelight_picture::load(&p),
        };
        post(move |_| {
            with_pic(slot, |a| {
                if a.view.borrow().generation != generation {
                    return;
                }
                viewer(a).set_loading(false);
                match result {
                    Ok(pic) => {
                        {
                            let mut s = a.view.borrow_mut();
                            s.original = None;
                            s.pic = Some(pic);
                        }
                        show_picture(a, true);
                        if let Some(anim) = animation {
                            start_anim(a, anim);
                        }
                    }
                    Err(e) => {
                        viewer(a).set_picture(slint::Image::default());
                        viewer(a).set_error(format!("This picture can't be shown.\n{e}").into());
                    }
                }
            });
        });
    });
}

/// Shows a picture that isn't a file yet (a fresh snip), in a new tab. `path` is where it was saved, if it was.
pub fn open_picture(app: &Rc<App>, pic: Picture, path: Option<PathBuf>) {
    let app = &add(app);
    {
        let mut s = app.view.borrow_mut();
        s.generation = app::next_ticket();
        s.canvas = false;
        s.folder = path
            .as_ref()
            .map(|p| files::sibling_pictures(p))
            .unwrap_or_default();
        s.index = path
            .as_ref()
            .and_then(|p| s.folder.iter().position(|f| f == p))
            .unwrap_or(0);
        s.file_size = path
            .as_ref()
            .and_then(|p| std::fs::metadata(p).ok())
            .map(|m| m.len())
            .unwrap_or(0);
        s.path = path.clone();
        s.original = None;
        s.pic = Some(pic);
        clear_markup(&mut s);
        s.history.clear();
        s.future.clear();
    }
    let v = viewer(app);
    v.set_canvas(false);
    v.set_loading(false);
    v.set_error(SharedString::new());
    v.set_mode(SharedString::new());
    v.set_dirty(path.is_none());
    v.set_fit(true);
    v.set_info_name(
        path.as_deref()
            .map(files::file_name)
            .unwrap_or_else(|| "Snip".into())
            .into(),
    );
    update_position(app);
    refresh_marks(app);
    show_picture(app, true);
    app::show(app, Route::Image(app.slot));
    if let Some(p) = &path {
        remember(app, p);
    }
}

fn show_picture(app: &Pic, fresh: bool) {
    let s = app.view.borrow();
    let Some(pic) = s.pic.as_ref() else { return };
    let v = viewer(app);
    v.set_picture(picture::to_slint(pic));
    v.set_pic_w(pic.w as i32);
    v.set_pic_h(pic.h as i32);
    if fresh {
        v.set_fit(true);
    }
    let file_type = s
        .path
        .as_deref()
        .map(|p| files::ext_of(p).to_uppercase())
        .unwrap_or_else(|| "Not saved".into());
    let dims = format!("{} x {}", pic.w, pic.h);
    let size = if s.path.is_some() && s.file_size > 0 {
        files::human_size(s.file_size)
    } else {
        String::new()
    };
    let facts: Vec<String> = [file_type, dims, size]
        .into_iter()
        .filter(|f| !f.is_empty())
        .collect();
    v.set_facts_text(facts.join("  |  ").into());
    v.set_can_share(s.path.as_ref().is_some_and(|p| p.exists()));
    let mut detail = format!("{} × {} pixels", pic.w, pic.h);
    if let Some(p) = &s.path {
        if s.file_size > 0 {
            detail.push_str(&format!("\n{}", files::human_size(s.file_size)));
        }
        detail.push_str(&format!("\n{}", files::ext_of(p).to_uppercase()));
        if let Ok(modified) = std::fs::metadata(p).and_then(|m| m.modified())
            && let Ok(age) = modified.elapsed()
        {
            let days = age.as_secs() / 86_400;
            detail.push_str(&match days {
                0 => "\nChanged today".to_string(),
                1 => "\nChanged yesterday".to_string(),
                d => format!("\nChanged {d} days ago"),
            });
        }
        detail.push_str(&format!("\n\n{}", files::folder_name(p)));
    } else {
        detail.push_str("\nNot saved yet");
    }
    v.set_info_detail(detail.into());
    drop(s);
    update_title(app);
}

fn update_position(app: &Pic) {
    sync_thumbs(app);
    let s = app.view.borrow();
    let v = viewer(app);
    let n = s.folder.len();
    v.set_position(if n > 1 {
        format!("{} / {n}", s.index + 1).into()
    } else {
        SharedString::new()
    });
    v.set_has_prev(n > 1 && s.index > 0);
    v.set_has_next(n > 1 && s.index + 1 < n);
}

pub fn step(app: &Pic, delta: i32) {
    let next = {
        let s = app.view.borrow();
        let i = s.index as i64 + i64::from(delta);
        (i >= 0 && (i as usize) < s.folder.len()).then(|| s.folder[i as usize].clone())
    };
    go_to(app, next);
}

/// Shows another picture of the folder in this tab. Unsaved changes stop it.
fn go_to(app: &Pic, next: Option<PathBuf>) {
    let Some(path) = next else { return };
    if viewer(app).get_dirty() {
        toast(
            Tone::Warning,
            "Changes not saved",
            "Save them, or undo them, first.",
        );
        return;
    }
    let set = {
        let s = app.view.borrow();
        s.is_set
            .then(|| s.folder.iter().filter(|p| p.exists()).cloned().collect())
    };
    open_with(app, &path, set);
}

fn edit(app: &Pic, f: impl FnOnce(&Picture) -> Picture) {
    if app.view.borrow().anim.is_some() {
        freeze_anim(app);
        toast(
            Tone::Info,
            "Editing keeps only this frame, as a still picture.",
            "",
        );
    }
    let changed = {
        let mut s = app.view.borrow_mut();
        match s.pic.take() {
            Some(p) => {
                s.pic = Some(f(&p));
                push_history(&mut s, p);
                s.future.clear();
                true
            }
            None => false,
        }
    };
    if changed {
        // A changed picture ends the slideshow (the next picture would drop the edit).
        slideshow_stop(app);
        viewer(app).set_dirty(true);
        show_picture(app, false);
        refresh_loupe(app);
        refresh_undo(app);
    }
}

/// Starts the slideshow, or stops it when it runs (the Slideshow button and the S key). It needs a folder of at least
/// two pictures and no unsaved changes.
pub fn slideshow_toggle(app: &Pic) {
    if app.view.borrow().slideshow {
        slideshow_stop(app);
        return;
    }
    let (canvas, count) = {
        let s = app.view.borrow();
        (s.canvas, s.folder.len())
    };
    if canvas || count < 2 {
        toast(
            Tone::Warning,
            "The slideshow needs a folder with two or more pictures.",
            "",
        );
        return;
    }
    if viewer(app).get_dirty() || !viewer(app).get_mode().is_empty() {
        toast(
            Tone::Warning,
            "Finish or undo the change first, then start the slideshow.",
            "",
        );
        return;
    }
    let slot = app.slot as i32;
    {
        let mut s = app.view.borrow_mut();
        s.slideshow = true;
        s.slideshow_timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_secs(SLIDESHOW_SECS),
            move || with_pic(slot, slideshow_tick),
        );
    }
    viewer(app).set_slideshow_on(true);
}

/// Ends the slideshow. Safe to call when it is not running.
pub fn slideshow_stop(app: &Pic) {
    {
        let mut s = app.view.borrow_mut();
        s.slideshow = false;
        s.slideshow_timer.stop();
    }
    viewer(app).set_slideshow_on(false);
}

/// One slideshow step: the next picture in the folder, wrapping from the last back to the first. It stops instead when
/// a canvas or markup/crop/resize is open, or the picture has unsaved changes. (A tab that is no longer shown stops it too:
/// see app::sync.)
fn slideshow_tick(app: &Pic) {
    if !app.view.borrow().slideshow {
        return;
    }
    let next = {
        let s = app.view.borrow();
        let n = s.folder.len();
        (!s.canvas && n >= 2).then(|| s.folder[(s.index + 1) % n].clone())
    };
    let v = viewer(app);
    match next {
        Some(p) if !v.get_dirty() && v.get_mode().is_empty() => go_to(app, Some(p)),
        _ => slideshow_stop(app),
    }
}

pub fn set_mode(app: &Pic, mode: &str) {
    // An open text box is committed on a mode switch, so it is a normal mark from then on.
    commit_text(app);
    if !mode.is_empty() {
        // Crop, resize and markup stop the slideshow: its next picture would drop the edit in progress.
        slideshow_stop(app);
    }
    let v = viewer(app);
    clear_markup(&mut app.view.borrow_mut());
    v.set_text_x(-1.0);
    v.set_text_y(-1.0);
    match mode {
        "crop" => {
            v.set_crop_aspect(0.0);
            v.set_crop_x(0.0);
            v.set_crop_y(0.0);
            v.set_crop_w(1.0);
            v.set_crop_h(1.0);
        }
        "resize" => {
            v.set_resize_w(v.get_pic_w().to_string().into());
            v.set_resize_h(v.get_pic_h().to_string().into());
        }
        _ => {}
    }
    v.set_mode(mode.into());
    refresh_marks(app);
}

fn crop_preset(app: &Pic, aspect: f32) {
    let v = viewer(app);
    let (w, h) = (v.get_pic_w() as f32, v.get_pic_h() as f32);
    let aspect = if aspect < 0.0 { w / h } else { aspect };
    v.set_crop_aspect(aspect);
    if aspect <= 0.0 {
        return;
    }
    let pic_aspect = w / h;
    let (fw, fh) = if aspect > pic_aspect {
        (1.0, pic_aspect / aspect)
    } else {
        (aspect / pic_aspect, 1.0)
    };
    v.set_crop_w(fw);
    v.set_crop_h(fh);
    v.set_crop_x((1.0 - fw) / 2.0);
    v.set_crop_y((1.0 - fh) / 2.0);
}

fn resize_edited(app: &Pic, width_changed: bool) {
    let v = viewer(app);
    if !v.get_resize_keep() {
        return;
    }
    let (pw, ph) = (v.get_pic_w() as f64, v.get_pic_h() as f64);
    if width_changed {
        if let Ok(w) = v.get_resize_w().trim().parse::<f64>() {
            v.set_resize_h(((w * ph / pw).round().max(1.0) as u32).to_string().into());
        }
    } else if let Ok(h) = v.get_resize_h().trim().parse::<f64>() {
        v.set_resize_w(((h * pw / ph).round().max(1.0) as u32).to_string().into());
    }
}

fn ink(app: &Rc<App>) -> [u8; 4] {
    let c = tools(app).get_ink();
    [c.red(), c.green(), c.blue(), c.alpha()]
}

/// Sets the ink and keeps the colour in the recent list.
fn pick_colour(app: &Rc<App>, rgba: [u8; 4]) {
    tools(app).set_ink(slint::Color::from_argb_u8(
        rgba[3], rgba[0], rgba[1], rgba[2],
    ));
    remember_colour(app, rgba);
}

/// The custom colour box: "#RRGGBB" (the # is optional).
fn pick_hex(app: &Rc<App>, text: &str) {
    let t = text.trim().trim_start_matches('#');
    let parsed = if t.len() == 6 {
        u32::from_str_radix(t, 16).ok()
    } else {
        None
    };
    match parsed {
        Some(v) => {
            pick_colour(app, [(v >> 16) as u8, (v >> 8) as u8, v as u8, 255]);
            picker_sync(app);
        }
        None => toast(
            Tone::Warning,
            "Type a colour as six hex digits, like #3FD6B8.",
            "",
        ),
    }
}

/// HSV to RGB: hue in degrees, saturation and value from 0 to 1.
fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [u8; 3] {
    let hp = h.rem_euclid(360.0) / 60.0;
    let c = v * s;
    let x = c * (1.0 - ((hp % 2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let to = |f: f32| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    [to(r), to(g), to(b)]
}

/// RGB to HSV: hue in degrees (0 to 360), saturation and value from 0 to 1.
fn rgb_to_hsv(rgb: [u8; 3]) -> (f32, f32, f32) {
    let [r, g, b] = rgb.map(|c| f32::from(c) / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    let s = if max == 0.0 { 0.0 } else { d / max };
    (h, s, max)
}

/// Opens the picker from the ink: its hue, saturation and value follow the current colour.
fn picker_sync(app: &Rc<App>) {
    let c = tools(app).get_ink();
    let (h, s, v) = rgb_to_hsv([c.red(), c.green(), c.blue()]);
    let pv = tools(app);
    pv.set_picker_h(h);
    pv.set_picker_s(s);
    pv.set_picker_v(v);
    picker_show(app);
}

/// Shows the picker's preview, hue bar, hex box and the fields of its colour model.
fn picker_show(app: &Rc<App>) {
    picker_show_skip(app, None);
}

/// As picker_show, but the field `skip` (the one being typed in) keeps its text.
fn picker_show_skip(app: &Rc<App>, skip: Option<usize>) {
    let v = tools(app);
    let rgb = hsv_to_rgb(v.get_picker_h(), v.get_picker_s(), v.get_picker_v());
    let [r, g, b] = rgb;
    let [hr, hg, hb] = hsv_to_rgb(v.get_picker_h(), 1.0, 1.0);
    v.set_picker_rgb(slint::Color::from_argb_u8(255, r, g, b));
    v.set_picker_hue(slint::Color::from_argb_u8(255, hr, hg, hb));
    v.set_picker_hex(format!("#{r:02X}{g:02X}{b:02X}").into());
    let model = v.get_picker_model();
    let fields = model_fields(model, rgb);
    for (i, f) in fields.into_iter().enumerate() {
        if skip == Some(i) {
            continue;
        }
        let text: SharedString = format_field(model, i, f).into();
        match i {
            0 => v.set_picker_a(text),
            1 => v.set_picker_b(text),
            _ => v.set_picker_c(text),
        }
    }
}

/// A typed value in one of the picker's fields (0, 1 or 2 of the colour model): the colour and the square follow.
fn picker_field(app: &Rc<App>, idx: usize, text: &str) {
    if idx > 2 {
        return;
    }
    let Ok(x) = text.trim().replace(',', ".").parse::<f32>() else {
        return;
    };
    let v = tools(app);
    let model = v.get_picker_model();
    let rgb = hsv_to_rgb(v.get_picker_h(), v.get_picker_s(), v.get_picker_v());
    let mut fields = model_fields(model, rgb);
    fields[idx] = x;
    let [r, g, b] = fields_rgb(model, fields);
    let (h, s, val) = rgb_to_hsv([r, g, b]);
    v.set_picker_h(h);
    v.set_picker_s(s);
    v.set_picker_v(val);
    picker_show_skip(app, Some(idx));
}

/// The three fields of a colour model: RGB (0 to 255), HSL (H degrees, S and L 0 to 100), OKLCH (L 0 to 1, C 0 to
/// 0.4, H degrees).
fn model_fields(model: i32, rgb: [u8; 3]) -> [f32; 3] {
    match model {
        1 => {
            let (h, s, l) = rgb_to_hsl(rgb);
            [h, s * 100.0, l * 100.0]
        }
        2 => rgb_to_oklch(rgb),
        _ => rgb.map(f32::from),
    }
}

fn fields_rgb(model: i32, f: [f32; 3]) -> [u8; 3] {
    match model {
        1 => hsl_to_rgb(
            f[0],
            (f[1] / 100.0).clamp(0.0, 1.0),
            (f[2] / 100.0).clamp(0.0, 1.0),
        ),
        2 => oklch_to_rgb(f[0].clamp(0.0, 1.0), f[1].clamp(0.0, 0.4), f[2]),
        _ => f.map(|c| c.round().clamp(0.0, 255.0) as u8),
    }
}

fn format_field(model: i32, i: usize, v: f32) -> String {
    match (model, i) {
        (2, 0) | (2, 1) => format!("{v:.3}"),
        _ => format!("{v:.0}"),
    }
}

fn to_u8(f: f32) -> u8 {
    (f * 255.0).round().clamp(0.0, 255.0) as u8
}

/// RGB to HSL: hue in degrees, saturation and lightness from 0 to 1.
fn rgb_to_hsl(rgb: [u8; 3]) -> (f32, f32, f32) {
    let (h, _, _) = rgb_to_hsv(rgb);
    let [r, g, b] = rgb.map(|c| f32::from(c) / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    let s = if d == 0.0 {
        0.0
    } else {
        d / (1.0 - (2.0 * l - 1.0).abs())
    };
    (h, s, l)
}

/// HSL to RGB: hue in degrees, saturation and lightness from 0 to 1.
fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h.rem_euclid(360.0) / 60.0;
    let x = c * (1.0 - ((hp % 2.0) - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [to_u8(r + m), to_u8(g + m), to_u8(b + m)]
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// RGB to OKLCH (Ottosson's OKLab): L from 0 to 1, chroma about 0 to 0.4, hue in degrees.
fn rgb_to_oklch(rgb: [u8; 3]) -> [f32; 3] {
    let [r, g, b] = rgb.map(|c| srgb_to_linear(f32::from(c) / 255.0));
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let lightness = 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s;
    let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let bb = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    let chroma = (a * a + bb * bb).sqrt();
    let hue = if chroma < 1e-4 {
        0.0
    } else {
        bb.atan2(a).to_degrees().rem_euclid(360.0)
    };
    [lightness, chroma, hue]
}

/// OKLCH to RGB (out-of-gamut colours are clipped).
fn oklch_to_rgb(lightness: f32, chroma: f32, hue: f32) -> [u8; 3] {
    let (sin, cos) = hue.to_radians().sin_cos();
    let (a, b) = (chroma * cos, chroma * sin);
    let l = lightness + 0.396_337_78 * a + 0.215_803_76 * b;
    let m = lightness - 0.105_561_346 * a - 0.063_854_17 * b;
    let s = lightness - 0.089_484_18 * a - 1.291_485_5 * b;
    let (l, m, s) = (l * l * l, m * m * m, s * s * s);
    let r = 4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s;
    let g = -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s;
    let bl = -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s;
    [r, g, bl].map(|v| to_u8(linear_to_srgb(v.clamp(0.0, 1.0))))
}

/// The canvas resized to w x h, with the background for the new area (the top bar's size controls).
fn canvas_resize(app: &Pic, w: u32, h: u32, bg: [u8; 4]) {
    if !app.view.borrow().canvas {
        return;
    }
    app.view.borrow_mut().canvas_bg = bg;
    viewer(app).set_canvas_transparent(bg[3] == 0);
    edit(app, move |p| rimelight_picture::canvas_fit(p, w, h, bg));
}

/// The size fields (typed) and the background of the canvas size flyout.
fn canvas_resize_typed(app: &Pic, w: &str, h: &str, transparent: bool) {
    let parsed = w
        .trim()
        .parse::<u32>()
        .ok()
        .zip(h.trim().parse::<u32>().ok());
    let Some((w, h)) = parsed.filter(|(w, h)| (1..=10_000).contains(w) && (1..=10_000).contains(h))
    else {
        toast(
            Tone::Warning,
            "Type a width and a height from 1 to 10000 pixels.",
            "",
        );
        return;
    };
    canvas_resize(
        app,
        w,
        h,
        if transparent {
            [0, 0, 0, 0]
        } else {
            [255, 255, 255, 255]
        },
    );
}

/// A size preset of the canvas flyout (0 window, 1 1920 x 1080, 2 A4), keeping the background.
fn canvas_preset(app: &Pic, preset: i32) {
    let Some((w, h)) = canvas_size(app, preset, "", "") else {
        return;
    };
    let bg = app.view.borrow().canvas_bg;
    canvas_resize(app, w, h, bg);
}

/// The picker's Use button: its colour becomes the ink and joins the recent colours.
fn picker_use(app: &Rc<App>) {
    let v = tools(app);
    let [r, g, b] = hsv_to_rgb(v.get_picker_h(), v.get_picker_s(), v.get_picker_v());
    pick_colour(app, [r, g, b, 255]);
}

fn remember_colour(app: &Rc<App>, rgba: [u8; 4]) {
    let v = tools(app);
    let colour = slint::Color::from_argb_u8(rgba[3], rgba[0], rgba[1], rgba[2]);
    let mut colours: Vec<slint::Color> = v.get_recent_colours().iter().collect();
    colours.retain(|c| *c != colour);
    colours.insert(0, colour);
    colours.truncate(6);
    v.set_recent_colours(ModelRc::new(VecModel::from(colours)));
}

/// Picks a markup tool. Picking another tool lets go of the picked mark (and of the selection, except for the
/// rectangle select tool itself).
fn set_tool(app: &Pic, tool: i32) {
    viewer(app).set_tool(tool);
    {
        let mut s = app.view.borrow_mut();
        s.selected = None;
        s.grab = None;
        s.selecting = None;
        if tool != 10 {
            s.sel = None;
        }
    }
    refresh_marks(app);
}

fn rect_of(a: (f32, f32), b: (f32, f32)) -> (f32, f32, f32, f32) {
    (
        a.0.min(b.0),
        a.1.min(b.1),
        (a.0 - b.0).abs(),
        (a.1 - b.1).abs(),
    )
}

fn mark_begin(app: &Pic, x: f32, y: f32) {
    let v = viewer(app);
    let tool = v.get_tool();
    let width = v.get_ink_width();
    // Marks scale with the picture so they read the same on a small and a large picture.
    let scale = (v.get_pic_w().max(v.get_pic_h()) as f32 / 1600.0).max(1.0);
    let reach = 16.0 * scale;

    // A picked mark (a picture, or one the move tool picked) is dragged from anywhere on it; its box handles resize it.
    // The select tool only drags out a rectangle, so it never picks a mark.
    let picked = if tool == 10 {
        None
    } else {
        let s = app.view.borrow();
        s.selected
            .and_then(|i| s.marks.get(i).map(|m| (i, m.clone())))
            .and_then(|(i, m)| {
                let handle = handle_at(&m, x, y, reach);
                (handle.is_some() || m.distance(x, y) <= reach).then_some((i, handle, m))
            })
    };
    if let Some((index, handle, origin)) = picked {
        app.view.borrow_mut().grab = Some(Grab {
            index,
            handle,
            start: (x, y),
            origin,
            keep_ratio: v.get_mark_shift(),
        });
        return;
    }

    match tool {
        11 => {
            // The move tool picks the nearest mark and drags it. On empty space the drag pans the view instead; the
            // view leaves Fit at the same scale first (as the middle button does), so the pan starts where it is shown.
            let hit = {
                let s = app.view.borrow();
                s.marks
                    .iter()
                    .enumerate()
                    .map(|(i, m)| (i, m.distance(x, y)))
                    .filter(|(_, d)| *d <= reach)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(i, _)| i)
            };
            if hit.is_some() {
                {
                    let mut s = app.view.borrow_mut();
                    s.grab = hit.map(|i| Grab {
                        index: i,
                        handle: None,
                        start: (x, y),
                        origin: s.marks[i].clone(),
                        keep_ratio: false,
                    });
                    s.selected = hit;
                }
                refresh_marks(app);
            } else {
                if v.get_fit() {
                    v.set_scale(v.get_fit_scale());
                    v.set_pan_x(0.0);
                    v.set_pan_y(0.0);
                    v.set_fit(false);
                }
                let mut s = app.view.borrow_mut();
                s.grab = None;
                s.selected = None;
                s.pan_grab = Some((x, y, v.get_pan_x(), v.get_pan_y()));
            }
        }
        10 => {
            // The rectangle select drags out a selection.
            {
                let mut s = app.view.borrow_mut();
                s.selecting = Some((x, y));
                s.sel = None;
            }
            refresh_marks(app);
        }
        8 => eyedrop(app, x, y),
        9 => bucket(app, x, y),
        5 if !v.get_pixel_eraser() => {
            let mut s = app.view.borrow_mut();
            if let Some((i, _)) = s
                .marks
                .iter()
                .enumerate()
                .map(|(i, m)| (i, m.distance(x, y)))
                .filter(|(_, d)| *d <= reach)
                .min_by(|a, b| a.1.total_cmp(&b.1))
            {
                snap_marks(&mut s);
                s.marks.remove(i);
            }
            s.selected = None;
            drop(s);
            refresh_marks(app);
        }
        4 => {
            // A text box still open is committed first; a new one starts here.
            commit_text(app);
            app.view.borrow_mut().text_at = Some((x, y));
            v.set_text_x(x);
            v.set_text_y(y);
        }
        _ => {
            // The pixel eraser (kind 8) takes the canvas background (transparent on a photo: it is unused there).
            let mut rgba = if tool == 5 {
                app.view.borrow().canvas_bg
            } else {
                ink(app)
            };
            if tool == 1 {
                rgba[3] = 110;
            }
            let filled = (tool == 3 || tool == 6) && v.get_fill_shape();
            app.view.borrow_mut().drawing = Some(Mark {
                kind: if tool == 5 { 8 } else { tool },
                rgba,
                width: width * scale,
                points: vec![(x, y), (x, y)],
                text: String::new(),
                filled,
                image: None,
                angle: 0.0,
            });
            refresh_marks(app);
        }
    }
}

fn mark_move(app: &Pic, x: f32, y: f32) {
    let mut s = app.view.borrow_mut();
    let pan = s.pan_grab;
    if let Some((sx, sy, px, py)) = pan {
        // (x, y) is the pointer's picture-space offset from the press, so the pan moves by that offset at the scale shown.
        drop(s);
        let v = viewer(app);
        let k = v.get_scale();
        v.set_pan_x(px + (x - sx) * k);
        v.set_pan_y(py + (y - sy) * k);
        return;
    }
    if let Some(g) = s.grab.clone() {
        let (dx, dy) = (x - g.start.0, y - g.start.1);
        // Shift (read live, so it can be held during the drag) snaps a turn to 15 degrees.
        let snap = viewer(app).get_mark_shift();
        if let Some(m) = s.marks.get_mut(g.index) {
            match g.handle {
                Some(ROTATE) => {
                    // The mark turns by the pointer's swing about its centre since the press.
                    let (cx, cy) = g.origin.centre();
                    let before = (g.start.1 - cy).atan2(g.start.0 - cx);
                    let now = (y - cy).atan2(x - cx);
                    let mut angle = g.origin.angle + (now - before);
                    if snap {
                        let step = 15f32.to_radians();
                        angle = (angle / step).round() * step;
                    }
                    m.angle = angle;
                }
                Some((hx, hy)) => {
                    // The drag is taken into the mark's frame; the side opposite the handle then stays where it is on
                    // screen (the turned frame's centre moved, so the points move back by the difference).
                    let (ldx, ldy) = unturn(&g.origin, dx, dy);
                    let mut turned = resized(&g.origin, hx, hy, ldx, ldy, g.keep_ratio);
                    let (ax, ay) = anchor_of(&g.origin, hx, hy);
                    let (bx, by) = g.origin.to_world(ax, ay);
                    let (nx, ny) = turned.to_world(ax, ay);
                    for p in turned.points.iter_mut() {
                        p.0 += bx - nx;
                        p.1 += by - ny;
                    }
                    *m = turned;
                }
                None => {
                    m.points = g
                        .origin
                        .points
                        .iter()
                        .map(|(px, py)| (px + dx, py + dy))
                        .collect()
                }
            }
        }
        drop(s);
        refresh_marks(app);
        return;
    }
    if let Some(start) = s.selecting {
        s.sel = Some(rect_of(start, (x, y)));
        drop(s);
        refresh_marks(app);
        return;
    }
    let Some(m) = s.drawing.as_mut() else { return };
    if matches!(m.kind, 0 | 1 | 8) {
        // A pixel eraser stroke is shown as it is drawn (refresh_marks renders it, throttled).
        let last = *m.points.last().unwrap_or(&(x, y));
        if (last.0 - x).hypot(last.1 - y) < 1.5 {
            return;
        }
        m.points.push((x, y));
    } else if let Some(last) = m.points.last_mut() {
        *last = (x, y);
    }
    drop(s);
    refresh_marks(app);
}

fn mark_end(app: &Pic) {
    // A committed eraser stroke changes the composite, which refresh_marks burns once here (at pointer-up).
    let mut s = app.view.borrow_mut();
    if s.pan_grab.take().is_some() {
        return;
    }
    if let Some(g) = s.grab.take() {
        // A move or resize that changed the mark is one Undo step: the marks as they were before the drag.
        if s.marks.get(g.index).is_some_and(|m| {
            m.points != g.origin.points || m.width != g.origin.width || m.angle != g.origin.angle
        }) {
            let mut before = s.marks.clone();
            before[g.index] = g.origin;
            push_marks_undo(&mut s, before);
        }
        drop(s);
        refresh_marks(app);
        return;
    }
    if s.selecting.take().is_some() {
        if s.sel.is_some_and(|(_, _, w, h)| w < 2.0 && h < 2.0) {
            s.sel = None;
        }
        drop(s);
        refresh_marks(app);
        return;
    }
    if let Some(m) = s.drawing.take() {
        let (a, b) = (m.points[0], *m.points.last().unwrap_or(&m.points[0]));
        let tiny = (a.0 - b.0).hypot(a.1 - b.1) < 3.0;
        if !(tiny && matches!(m.kind, 2 | 3 | 6 | 7)) {
            snap_marks(&mut s);
            s.marks.push(m);
        }
    }
    drop(s);
    refresh_marks(app);
}

/// Ends the text box: what was typed becomes a text mark (when there is text). Safe to call when no box is open.
pub fn commit_text(app: &Pic) {
    let v = viewer(app);
    let text = v.get_pending_text().to_string();
    v.set_pending_text(SharedString::new());
    v.set_text_x(-1.0);
    v.set_text_y(-1.0);
    let pos = app.view.borrow_mut().text_at.take();
    let Some(pos) = pos else { return };
    if !text.trim().is_empty() {
        let scale = (v.get_pic_w().max(v.get_pic_h()) as f32 / 1600.0).max(1.0);
        let width = v.get_ink_width() * scale;
        let rgba = ink(app);
        let mut s = app.view.borrow_mut();
        snap_marks(&mut s);
        s.marks.push(Mark {
            kind: 4,
            rgba,
            width,
            points: vec![pos],
            text,
            filled: false,
            image: None,
            angle: 0.0,
        });
    }
    refresh_marks(app);
}

/// Another page takes the focus: a text box still open becomes a mark.
pub fn end_text(app: &Pic) {
    if app.view.borrow().text_at.is_some() {
        commit_text(app);
    }
}

/// Escape: leaves the comparison, or the mode in progress. False when there was neither.
pub fn escape(app: &Pic) -> bool {
    let v = viewer(app);
    if v.get_comparing() {
        close_compare(app);
    } else if !v.get_mode().is_empty() {
        set_mode(app, "");
    } else {
        return false;
    }
    true
}

/// Undo: the last mark while marking up, otherwise the last edit of the picture (a paint bucket fill is one too).
fn undo(app: &Pic) {
    let markup = viewer(app).get_mode() == "markup";
    if markup && !app.view.borrow().marks_undo.is_empty() {
        let mut s = app.view.borrow_mut();
        if let Some(prev) = s.marks_undo.pop() {
            let now = std::mem::replace(&mut s.marks, prev);
            s.marks_redo.push(now);
        }
        s.selected = None;
        s.grab = None;
        drop(s);
        refresh_marks(app);
        return;
    }
    let changed = {
        let mut s = app.view.borrow_mut();
        match (s.history.pop(), s.pic.take()) {
            (Some(prev), Some(cur)) => {
                keep_picture(&mut s.future, cur);
                s.pic = Some(prev);
                true
            }
            (prev, cur) => {
                s.pic = cur;
                if let Some(p) = prev {
                    keep_picture(&mut s.history, p);
                }
                false
            }
        }
    };
    if changed {
        let dirty = !app.view.borrow().history.is_empty();
        viewer(app).set_dirty(dirty);
        show_picture(app, false);
        refresh_loupe(app);
    }
    refresh_undo(app);
}

fn redo(app: &Pic) {
    let markup = viewer(app).get_mode() == "markup";
    if markup && !app.view.borrow().marks_redo.is_empty() {
        let mut s = app.view.borrow_mut();
        if let Some(next) = s.marks_redo.pop() {
            let now = std::mem::replace(&mut s.marks, next);
            s.marks_undo.push(now);
        }
        s.selected = None;
        s.grab = None;
        drop(s);
        refresh_marks(app);
        return;
    }
    let changed = {
        let mut s = app.view.borrow_mut();
        match (s.future.pop(), s.pic.take()) {
            (Some(next), Some(cur)) => {
                push_history(&mut s, cur);
                s.pic = Some(next);
                true
            }
            (next, cur) => {
                s.pic = cur;
                if let Some(n) = next {
                    keep_picture(&mut s.future, n);
                }
                false
            }
        }
    };
    if changed {
        viewer(app).set_dirty(true);
        show_picture(app, false);
        refresh_loupe(app);
    }
    refresh_undo(app);
}

/// Undo and Redo follow the marks while marking up, and the picture's edits too.
fn refresh_undo(app: &Pic) {
    let s = app.view.borrow();
    let v = viewer(app);
    if v.get_mode() == "markup" {
        v.set_can_undo(!s.marks_undo.is_empty() || !s.history.is_empty());
        v.set_can_redo(!s.marks_redo.is_empty() || !s.future.is_empty());
    } else {
        v.set_can_undo(!s.history.is_empty());
        v.set_can_redo(!s.future.is_empty());
    }
}

fn to_ui(m: &Mark, images: &[(Arc<Picture>, slint::Image)]) -> ui::Mark {
    let [r, g, b, a] = m.rgba;
    let (x, y, w, h) = m.bounds();
    let picture = m
        .image
        .as_ref()
        .and_then(|p| {
            images
                .iter()
                .find(|(q, _)| Arc::ptr_eq(q, p))
                .map(|(_, img)| img.clone())
        })
        .unwrap_or_default();
    ui::Mark {
        kind: m.kind,
        colour: slint::Color::from_argb_u8(a, r, g, b),
        width: if m.kind == 4 {
            m.font_size()
        } else {
            m.stroke_width()
        },
        commands: m.commands().into(),
        x,
        y,
        w,
        h,
        text: m.text.clone().into(),
        picture,
        filled: m.filled,
        angle: m.angle.to_degrees(),
    }
}

/// How a pixel eraser stroke in progress is drawn (a grey outline: the eraser's colour may be transparent on a photo).
const ERASER_OUTLINE: [u8; 4] = [0x80, 0x80, 0x80, 0xC0];

/// Pixel eraser strokes are not ink: the committed ones are burned into the picture (the composite). The burn is a full
/// render of the picture, so it runs only when the committed strokes change (at the stroke's pointer-up, or on undo),
/// never on each pointer move. A stroke in progress is drawn as a vector overlay instead. Returns true when the picture
/// holds the composite, so the overlay leaves the committed marks out.
fn erase_preview(app: &Pic, s: &ViewState) -> bool {
    let committed = s.marks.iter().filter(|m| m.kind == 8);
    let print = committed
        .clone()
        .fold((0, 0), |(n, p), m| (n + 1, p + m.points.len()));
    let dragging = s.drawing.as_ref().is_some_and(|m| m.kind == 8);
    let (shown, showing) = s.erased.get();
    if print.0 > 0 {
        if !showing || (shown != print && !dragging) {
            if let Some(pic) = s.pic.as_ref()
                && let Ok(out) = rimelight_picture::burn_marks(pic, &s.marks, s.canvas)
            {
                viewer(app).set_picture(picture::to_slint(&out));
            }
            s.erased.set((print, true));
        }
    } else if showing {
        if let Some(pic) = s.pic.as_ref() {
            viewer(app).set_picture(picture::to_slint(pic));
        }
        s.erased.set(((0, 0), false));
    }
    s.erased.get().1
}

fn refresh_marks(app: &Pic) {
    {
        let mut s = app.view.borrow_mut();
        // The Slint image of each picture mark is made once.
        let live: Vec<Arc<Picture>> = s.marks.iter().filter_map(|m| m.image.clone()).collect();
        for pic in &live {
            if !s.mark_images.iter().any(|(p, _)| Arc::ptr_eq(p, pic)) {
                let img = picture::to_slint(pic);
                s.mark_images.push((Arc::clone(pic), img));
            }
        }
        s.mark_images
            .retain(|(p, _)| live.iter().any(|q| Arc::ptr_eq(p, q)));
    }
    let s = app.view.borrow();
    // When the picture holds the eraser composite, the committed marks are already in it: only the stroke in progress is
    // drawn over it. Otherwise every mark is an overlay (an eraser stroke as a grey outline).
    let composite = erase_preview(app, &s);
    let shown = |m: &Mark| {
        if m.kind == 8 {
            let mut outline = m.clone();
            outline.rgba = ERASER_OUTLINE;
            to_ui(&outline, &s.mark_images)
        } else {
            to_ui(m, &s.mark_images)
        }
    };
    let items: Vec<ui::Mark> = if composite {
        s.drawing.iter().map(shown).collect()
    } else {
        s.marks.iter().chain(s.drawing.iter()).map(shown).collect()
    };
    viewer(app).set_marks(ModelRc::new(VecModel::from(items)));
    drop(s);
    refresh_selection(app);
    refresh_undo(app);
    refresh_loupe(app);
}

/// The size factor of the marks and their handles: marks scale with the picture, so they read the same on any picture.
fn mark_scale(app: &Pic) -> f32 {
    let v = viewer(app);
    (v.get_pic_w().max(v.get_pic_h()) as f32 / 1600.0).max(1.0)
}

/// The pointer over the markup stage with no button down: the cursor shows what a press would do at it (a resize axis,
/// the rotate knob, or the body of the picked mark). Rust sets the cursor code the stage reads.
fn mark_hover(app: &Pic, x: f32, y: f32) {
    let reach = 16.0 * mark_scale(app);
    let cursor = {
        let s = app.view.borrow();
        match s.selected.and_then(|i| s.marks.get(i)) {
            Some(m) => match handle_at(m, x, y, reach) {
                Some(ROTATE) => 5,
                Some((hx, hy)) => resize_cursor(m.angle, hx, hy),
                None if m.distance(x, y) <= reach => 6,
                None => 0,
            },
            None => 0,
        }
    };
    let v = viewer(app);
    if v.get_hover_cursor() != cursor {
        v.set_hover_cursor(cursor);
    }
}

/// The eyedropper's loupe: the colour of the cached picture under the pointer (picture pixels), shown with the loupe.
fn loupe_at(app: &Pic, x: f32, y: f32) {
    let picked = {
        let s = app.view.borrow();
        s.loupe.as_ref().and_then(|(flat, _)| pixel_at(flat, x, y))
    };
    if let Some([r, g, b]) = picked {
        let v = viewer(app);
        v.set_loupe_swatch(slint::Color::from_rgb_u8(r, g, b));
        v.set_loupe_hex(format!("#{r:02X}{g:02X}{b:02X}").into());
    }
}

/// The eyedropper's picture: the rendered picture (marks burned in) is flattened once while the eyedropper is up, and
/// again when the picture or the marks change. It is never flattened on a pointer move.
fn refresh_loupe(app: &Pic) {
    let v = viewer(app);
    let up = v.get_mode() == "markup" && v.get_tool() == 8;
    let loupe = if up {
        current(app).map(|flat| {
            let image = picture::to_slint(&flat);
            (flat, image)
        })
    } else {
        None
    };
    let image = loupe
        .as_ref()
        .map(|(_, img)| img.clone())
        .unwrap_or_default();
    app.view.borrow_mut().loupe = loupe;
    v.set_loupe_image(image);
}

/// The rectangle selection and the picked mark's box, for the outlines on the picture.
fn refresh_selection(app: &Pic) {
    let s = app.view.borrow();
    let v = viewer(app);
    match s.sel {
        Some((x, y, w, h)) => {
            v.set_has_sel(true);
            v.set_sel_x(x);
            v.set_sel_y(y);
            v.set_sel_w(w);
            v.set_sel_h(h);
        }
        None => v.set_has_sel(false),
    }
    match s.selected.and_then(|i| s.marks.get(i)) {
        Some(m) => {
            let reach = 16.0 * mark_scale(app);
            let handles: Vec<ui::MarkHandle> = local_handles(m, reach)
                .into_iter()
                .map(|(code, (x, y))| {
                    let (x, y) = m.to_world(x, y);
                    ui::MarkHandle {
                        x,
                        y,
                        rotate: code == ROTATE,
                    }
                })
                .collect();
            v.set_has_box(true);
            v.set_box_commands(box_commands(m, reach).into());
            v.set_box_handles(ModelRc::new(VecModel::from(handles)));
        }
        None => v.set_has_box(false),
    }
}

/// The picture as the person sees it: the picture with the marks burned in.
fn current(app: &Pic) -> Option<Picture> {
    let s = app.view.borrow();
    let pic = s.pic.clone()?;
    // Unapplied marks are part of what the person sees: include them.
    if !s.marks.is_empty() {
        return rimelight_picture::burn_marks(&pic, &s.marks, s.canvas).ok();
    }
    Some(pic)
}

/// The marks go into the picture: returns the render with them burned in and clears the markup. The caller makes the
/// edit (it is kept in Undo as one step).
fn flatten(app: &Pic) -> Option<Picture> {
    let flat = current(app)?;
    clear_markup(&mut app.view.borrow_mut());
    Some(flat)
}

/// The selection as whole pixels of `pic`, clamped to it; None when it is outside or empty.
fn sel_px(pic: &Picture, sel: (f32, f32, f32, f32)) -> Option<(u32, u32, u32, u32)> {
    let x0 = sel.0.floor().max(0.0) as u32;
    let y0 = sel.1.floor().max(0.0) as u32;
    if x0 >= pic.w || y0 >= pic.h {
        return None;
    }
    let x1 = ((sel.0 + sel.2).ceil().max(0.0) as u32).min(pic.w);
    let y1 = ((sel.1 + sel.3).ceil().max(0.0) as u32).min(pic.h);
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
}

/// The paint bucket: a flood fill of the render, kept as one edit in Undo.
fn bucket(app: &Pic, x: f32, y: f32) {
    if x < 0.0 || y < 0.0 {
        return;
    }
    let Some(flat) = flatten(app) else { return };
    let filled = rimelight_picture::flood_fill(&flat, x as u32, y as u32, ink(app), FILL_TOLERANCE);
    edit(app, move |_| filled);
    refresh_marks(app);
}

/// The eyedropper: the rendered pixel under the pointer (the loupe's picture) becomes the ink.
fn eyedrop(app: &Pic, x: f32, y: f32) {
    let picked = {
        let s = app.view.borrow();
        s.loupe.as_ref().and_then(|(flat, _)| pixel_at(flat, x, y))
    };
    if let Some([r, g, b]) = picked {
        pick_colour(app, [r, g, b, 255]);
    }
}

/// Crop to the rectangle selection.
fn crop_selection(app: &Pic) {
    let sel = app.view.borrow().sel;
    let Some(sel) = sel else { return };
    let Some(flat) = flatten(app) else { return };
    let Some((x, y, w, h)) = sel_px(&flat, sel) else {
        return;
    };
    let cropped = rimelight_picture::crop_px(&flat, x, y, w, h);
    edit(app, move |_| cropped);
    refresh_marks(app);
}

/// Cut (copies the selection, then fills it with the background) or Delete (fills it). Without a selection it does nothing.
fn remove_selection(app: &Pic, cut: bool) {
    let sel = app.view.borrow().sel;
    let Some(sel) = sel else { return };
    let Some(flat) = current(app) else { return };
    let Some((x, y, w, h)) = sel_px(&flat, sel) else {
        return;
    };
    if cut {
        let part = rimelight_picture::crop_px(&flat, x, y, w, h);
        if let Err(e) = picture::copy_to_clipboard(&part) {
            toast(Tone::Danger, "Could not copy", e.to_string());
            return;
        }
    }
    let bg = if app.view.borrow().canvas {
        app.view.borrow().canvas_bg
    } else {
        [255, 255, 255, 255]
    };
    let filled = rimelight_picture::fill_rect(&flat, x, y, w, h, bg);
    clear_markup(&mut app.view.borrow_mut());
    edit(app, move |_| filled);
    refresh_marks(app);
    if cut {
        toast(Tone::Success, "Cut to the clipboard", "");
    }
}

/// Delete with a mark picked: the mark goes (it can be redone, like an eraser stroke).
fn delete_selected(app: &Pic) {
    let mut s = app.view.borrow_mut();
    let Some(i) = s.selected.take() else { return };
    if i < s.marks.len() {
        snap_marks(&mut s);
        s.marks.remove(i);
    }
    s.grab = None;
    drop(s);
    refresh_marks(app);
}

/// Puts an image on the clipboard (None when there is no picture there).
pub fn clipboard_image() -> Option<Picture> {
    let mut cb = arboard::Clipboard::new().ok()?;
    let img = cb.get_image().ok()?;
    let (w, h) = (img.width as u32, img.height as u32);
    if w == 0 || h == 0 {
        return None;
    }
    Some(Picture {
        w,
        h,
        rgba: img.bytes.into_owned(),
    })
}

/// Ctrl+V on Home: the picture on the clipboard opens as a new canvas.
pub fn paste_new(app: &Rc<App>) {
    match clipboard_image() {
        Some(pic) => install_canvas(app, pic, [255, 255, 255, 255]),
        None => toast(Tone::Warning, "There's no picture on the clipboard.", ""),
    }
}

/// Ctrl+V on the picture page: the clipboard picture comes in.
fn paste_clipboard(app: &Pic) {
    match clipboard_image() {
        Some(pic) => place_picture(app, pic),
        None => toast(Tone::Warning, "There's no picture on the clipboard.", ""),
    }
}

/// A picture pasted or dropped: it becomes the canvas when the canvas is still empty, otherwise a picture mark that
/// can be moved and resized until another tool is picked.
pub fn place_picture(app: &Pic, pic: Picture) {
    let empty_canvas = {
        let s = app.view.borrow();
        s.canvas && s.marks.is_empty() && s.history.is_empty()
    };
    if empty_canvas {
        {
            let mut s = app.view.borrow_mut();
            s.pic = Some(pic);
            s.original = None;
            s.future.clear();
        }
        viewer(app).set_dirty(true);
        show_picture(app, true);
        refresh_undo(app);
        return;
    }
    if viewer(app).get_mode() != "markup" {
        set_mode(app, "markup");
    }
    let v = viewer(app);
    let (pw, ph) = (v.get_pic_w() as f32, v.get_pic_h() as f32);
    let (iw, ih) = (pic.w as f32, pic.h as f32);
    // Half the picture at most, never bigger than the picture it came from.
    let f = (pw * 0.5 / iw).min(ph * 0.5 / ih).min(1.0);
    let (w, h) = (iw * f, ih * f);
    let (x, y) = ((pw - w) / 2.0, (ph - h) / 2.0);
    {
        let mut s = app.view.borrow_mut();
        snap_marks(&mut s);
        s.marks.push(Mark {
            kind: 5,
            rgba: [0, 0, 0, 0],
            width: 1.0,
            points: vec![(x, y), (x + w, y + h)],
            text: String::new(),
            filled: false,
            image: Some(Arc::new(pic)),
            angle: 0.0,
        });
        s.selected = Some(s.marks.len() - 1);
        s.grab = None;
    }
    refresh_marks(app);
}

/// A picture dropped on the window while marking up (or on the canvas).
pub fn drop_picture(app: &Pic, path: &Path) {
    match rimelight_picture::load(path) {
        Ok(pic) => place_picture(app, pic),
        Err(e) => toast(Tone::Danger, "That picture can't be used", e.to_string()),
    }
}

/// True while the picture page is marking up (or drawing on the canvas).
pub fn in_markup(app: &Pic) -> bool {
    viewer(app).get_mode() == "markup"
}

fn save(app: &Pic) {
    let path = app.view.borrow().path.clone();
    let canvas = app.view.borrow().canvas;
    match path {
        Some(p) if rimelight_picture::can_save(&p) => write_to(app, &p),
        Some(_) => save_as(app),
        None if canvas => {
            // An unsaved canvas goes to the canvas folder as a PNG, named by the time.
            let dir = app.prefs.borrow().canvas_dir.clone();
            let out = files::free_path(&dir, &files::stamp("Canvas"), "png");
            write_to(app, &out);
        }
        None => save_as(app),
    }
}

fn save_as(app: &Pic) {
    let canvas = app.view.borrow().canvas;
    let (dir, stem) = {
        let s = app.view.borrow();
        match &s.path {
            Some(p) => (
                p.parent().map(Path::to_path_buf),
                p.file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Picture")
                    .to_string(),
            ),
            None if s.canvas => (
                Some(app.prefs.borrow().canvas_dir.clone()),
                files::stamp("Canvas"),
            ),
            None => (
                Some(app.prefs.borrow().screenshot_dir.clone()),
                files::stamp("Screenshot"),
            ),
        }
    };
    let ext = app
        .view
        .borrow()
        .path
        .as_deref()
        .map(files::ext_of)
        .filter(|e| matches!(e.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp"))
        .unwrap_or_else(|| "png".into());
    let mut dialog = rfd::FileDialog::new()
        .set_title("Save as")
        .set_file_name(format!("{stem}.{ext}"))
        .add_filter("PNG", &["png"])
        .add_filter("JPEG", &["jpg", "jpeg"]);
    if !canvas {
        dialog = dialog.add_filter("WebP (lossless)", &["webp"]);
    }
    dialog = dialog.add_filter("BMP", &["bmp"]);
    if let Some(d) = dir {
        dialog = dialog.set_directory(d);
    }
    if let Some(mut path) = dialog.save_file() {
        if !rimelight_picture::can_save(&path) {
            path.set_extension("png");
        }
        write_to(app, &path);
    }
}

fn write_to(app: &Pic, path: &Path) {
    let Some(pic) = current(app) else { return };
    match rimelight_picture::save(&pic, path) {
        Ok(()) => {
            {
                let mut s = app.view.borrow_mut();
                clear_markup(&mut s);
                s.canvas = false;
                // The saved picture is what Revert goes back to now. With no Undo steps that is `pic` itself, so no copy;
                // otherwise (Undo still reaches the steps before the save) a copy is kept aside.
                s.original = (!s.history.is_empty()).then(|| pic.clone());
                s.pic = Some(pic);
                s.path = Some(path.to_path_buf());
                s.file_size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
                s.folder = files::sibling_pictures(path);
                s.index = s.folder.iter().position(|p| p == path).unwrap_or(0);
            }
            let v = viewer(app);
            v.set_canvas(false);
            v.set_dirty(false);
            v.set_info_name(files::file_name(path).into());
            set_mode(app, "");
            show_picture(app, false);
            update_position(app);
            remember(app, path);
            toast(Tone::Success, "Saved", files::file_name(path));
        }
        Err(e) => toast(Tone::Danger, "Could not save", e.to_string()),
    }
}

/// Copies the rectangle selection, or the whole picture (marks included) when nothing is selected.
fn copy(app: &Pic) {
    let Some(pic) = current(app) else { return };
    let sel = app.view.borrow().sel;
    let pic = match sel.and_then(|s| sel_px(&pic, s)) {
        Some((x, y, w, h)) => rimelight_picture::crop_px(&pic, x, y, w, h),
        None => pic,
    };
    match picture::copy_to_clipboard(&pic) {
        Ok(()) => toast(Tone::Success, "Copied to the clipboard", ""),
        Err(e) => toast(Tone::Danger, "Could not copy", e.to_string()),
    }
}

/// Zooms by a factor around the middle of the stage.
fn zoom(app: &Pic, factor: f32) {
    let v = viewer(app);
    let fit = v.get_fit();
    let shown = if fit {
        v.get_fit_scale()
    } else {
        v.get_scale()
    };
    let current = shown.max(0.001);
    let new = (current * factor).clamp(0.02, 40.0);
    let ratio = if fit { 0.0 } else { new / current };
    v.set_pan_x(v.get_pan_x() * ratio);
    v.set_pan_y(v.get_pan_y() * ratio);
    v.set_scale(new);
    v.set_fit(false);
}

/// The picture keys of the image page. Shell.key sends each key as a keymap chord, and each binding is an action of the
/// `image` or `markup` scope. Ctrl keys work in any mode. In a mode (crop, markup, resize) only Enter applies it, and the
/// markup tools answer while markup is open with no text box. Returns true when the key was used.
pub fn on_key(app: &Pic, chord: &Chord) -> bool {
    let keymap = rimelight_keymap::current();
    let v = viewer(app);
    let mode = v.get_mode();
    if chord.mods.ctrl {
        let Some(id) = keymap.lookup(&[crate::keymap::IMAGE_SCOPE], chord) else {
            return false;
        };
        match id {
            "media.image.copy" => copy(app),
            // While a text box is open, Ctrl+V pastes text into it (the text box takes the key).
            "media.image.paste" => {
                if app.view.borrow().text_at.is_some() {
                    return false;
                }
                paste_clipboard(app);
            }
            "media.image.save-as" => save_as(app),
            "media.image.save" => save(app),
            "media.image.undo" => undo(app),
            "media.image.redo" => redo(app),
            "media.image.print" => print(app),
            _ => return false,
        }
        return true;
    }
    let id = keymap.lookup(&[crate::keymap::IMAGE_SCOPE], chord);
    if !mode.is_empty() {
        // Enter applies the crop, markup or resize.
        if id == Some("media.image.apply") {
            match mode.as_str() {
                "crop" => v.invoke_apply_crop(app.slot as i32),
                "markup" => v.invoke_apply_marks(app.slot as i32),
                "resize" => v.invoke_apply_resize(app.slot as i32),
                _ => {}
            }
            return true;
        }
        if mode == "markup"
            && app.view.borrow().text_at.is_none()
            && let Some(mid) = keymap.lookup(&[crate::keymap::MARKUP_SCOPE], chord)
        {
            return markup_key(app, mid);
        }
        return false;
    }
    // An animated picture: Space plays or pauses it, and "," and "." step its frames.
    if v.get_animated() {
        match id {
            Some("media.image.next") if chord.key == "Space" => {
                anim_toggle(app);
                return true;
            }
            Some("media.image.anim-back") => {
                anim_step(app, -1);
                return true;
            }
            Some("media.image.anim-forward") => {
                anim_step(app, 1);
                return true;
            }
            _ => {}
        }
    }
    match id {
        Some("media.image.previous") => step(app, -1),
        Some("media.image.next") => step(app, 1),
        Some("media.image.first") => {
            let first = app.view.borrow().folder.first().cloned();
            go_to(app, first);
        }
        Some("media.image.last") => {
            let last = app.view.borrow().folder.last().cloned();
            go_to(app, last);
        }
        Some("media.image.zoom-in") => zoom(app, 1.25),
        Some("media.image.zoom-out") => zoom(app, 1.0 / 1.25),
        Some("media.image.fit") => v.set_fit(true),
        Some("media.image.actual-size") => {
            v.set_scale(1.0);
            v.set_pan_x(0.0);
            v.set_pan_y(0.0);
            v.set_fit(false);
        }
        Some("media.image.rotate") => edit(app, rimelight_picture::rotate_cw),
        Some("media.image.crop") => set_mode(app, "crop"),
        Some("media.image.markup") => set_mode(app, "markup"),
        Some("media.image.info") => v.set_show_info(!v.get_show_info()),
        Some("media.image.slideshow") => slideshow_toggle(app),
        _ => return false,
    }
    true
}

/// A markup key (markup is open with no text box): a tool by its letter, the fill toggle, or Delete for the selected mark.
fn markup_key(app: &Pic, id: &str) -> bool {
    let tool = match id {
        "media.markup.select" => 10,
        "media.markup.hand" => 11,
        "media.markup.pen" => 0,
        "media.markup.highlighter" => 1,
        "media.markup.arrow" => 2,
        "media.markup.box" => 3,
        "media.markup.ellipse" => 6,
        "media.markup.line" => 7,
        "media.markup.text" => 4,
        "media.markup.eraser" => 5,
        "media.markup.eyedropper" => 8,
        "media.markup.bucket" => 9,
        "media.markup.delete" => {
            if app.view.borrow().sel.is_some() {
                remove_selection(app, false);
            } else {
                delete_selected(app);
            }
            return true;
        }
        "media.markup.fill" => {
            let v = viewer(app);
            v.set_fill_shape(!v.get_fill_shape());
            return true;
        }
        _ => return false,
    };
    set_tool(app, tool);
    true
}

fn stop_anim(s: &mut ViewState) {
    s.anim_timer.stop();
    s.anim = None;
    s.anim_images.clear();
    s.anim_frame = 0;
    s.anim_playing = false;
}

fn start_anim(app: &Pic, anim: rimelight_picture::Animation) {
    let n = anim.frames.len();
    let cut = anim.cut;
    {
        let mut s = app.view.borrow_mut();
        s.anim_images = vec![None; n];
        s.anim = Some(Rc::new(anim));
        s.anim_frame = 0;
        s.anim_playing = true;
    }
    let v = viewer(app);
    v.set_animated(true);
    if cut {
        toast(
            Tone::Warning,
            "This animation is very large",
            "Only its first part is shown.",
        );
    }
    show_frame(app, 0);
    schedule_next(app);
}

/// Shows frame `i` (its screen picture is made the first time).
fn show_frame(app: &Pic, i: usize) {
    let (image, text, playing) = {
        let mut s = app.view.borrow_mut();
        let Some(anim) = s.anim.clone() else { return };
        let i = i % anim.frames.len();
        s.anim_frame = i;
        let image = match s.anim_images[i].clone() {
            Some(img) => img,
            None => {
                let img = picture::to_slint(&anim.frames[i].0);
                s.anim_images[i] = Some(img.clone());
                img
            }
        };
        (
            image,
            format!(
                "{} / {}  ·  {} ms",
                i + 1,
                anim.frames.len(),
                anim.frames[i].1
            ),
            s.anim_playing,
        )
    };
    let v = viewer(app);
    v.set_picture(image);
    v.set_frame_text(text.into());
    v.set_anim_playing(playing);
}

fn schedule_next(app: &Pic) {
    let s = app.view.borrow();
    let Some(anim) = s.anim.as_ref() else { return };
    if !s.anim_playing {
        return;
    }
    let delay = anim.frames[s.anim_frame].1;
    let generation = s.generation;
    let slot = app.slot as i32;
    s.anim_timer.start(
        slint::TimerMode::SingleShot,
        std::time::Duration::from_millis(u64::from(delay)),
        move || {
            with_pic(slot, |a| {
                if a.view.borrow().generation != generation || !a.view.borrow().anim_playing {
                    return;
                }
                let next = a.view.borrow().anim_frame + 1;
                show_frame(a, next);
                schedule_next(a);
            })
        },
    );
}

fn anim_toggle(app: &Pic) {
    {
        let mut s = app.view.borrow_mut();
        if s.anim.is_none() {
            return;
        }
        s.anim_playing = !s.anim_playing;
        if !s.anim_playing {
            s.anim_timer.stop();
        }
    }
    let frame = app.view.borrow().anim_frame;
    show_frame(app, frame);
    schedule_next(app);
}

/// One frame back or forward (pauses the animation).
fn anim_step(app: &Pic, delta: i32) {
    let next = {
        let mut s = app.view.borrow_mut();
        let Some(anim) = s.anim.as_ref() else { return };
        let n = anim.frames.len() as i64;
        s.anim_playing = false;
        s.anim_timer.stop();
        ((s.anim_frame as i64 + i64::from(delta)).rem_euclid(n)) as usize
    };
    show_frame(app, next);
}

/// Keeps the frame showing as a still picture (before an edit).
fn freeze_anim(app: &Pic) {
    let mut s = app.view.borrow_mut();
    if let Some(anim) = s.anim.clone() {
        // Revert goes back to the first frame (the picture as opened), so it is kept aside when another frame is kept.
        if s.anim_frame != 0 && s.original.is_none() && s.history.is_empty() {
            s.original = Some(anim.frames[0].0.clone());
        }
        s.pic = Some(anim.frames[s.anim_frame].0.clone());
    }
    stop_anim(&mut s);
    drop(s);
    viewer(app).set_animated(false);
}

fn save_frame(app: &Pic) {
    let (pic, path, frame) = {
        let s = app.view.borrow();
        let Some(anim) = s.anim.as_ref() else { return };
        (
            anim.frames[s.anim_frame].0.clone(),
            s.path.clone(),
            s.anim_frame,
        )
    };
    let dir = path
        .as_ref()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| app.prefs.borrow().screenshot_dir.clone());
    let stem = path
        .as_ref()
        .and_then(|p| p.file_stem())
        .and_then(|s| s.to_str())
        .unwrap_or("Animation")
        .to_string();
    let out = files::free_path(&dir, &format!("{stem} frame {}", frame + 1), "png");
    match rimelight_picture::save(&pic, &out) {
        Ok(()) => toast(Tone::Success, "Frame saved", files::file_name(&out)),
        Err(e) => toast(Tone::Danger, "Could not save the frame", e.to_string()),
    }
}

/// Delete: a file goes to the Recycle Bin and the next picture in the folder opens; a snip (or canvas) that was never
/// saved is discarded.
fn delete_current(app: &Pic) {
    let (path, next) = {
        let s = app.view.borrow();
        let next = s
            .folder
            .get(s.index + 1)
            .or_else(|| s.index.checked_sub(1).and_then(|i| s.folder.get(i)))
            .cloned();
        (s.path.clone(), next)
    };
    match path {
        Some(p) => {
            if !app::recycle(app, &p) {
                return;
            }
            viewer(app).set_dirty(false);
            match next.filter(|n| n.exists()) {
                Some(n) => go_to(app, Some(n)),
                None => close(app),
            }
        }
        None => {
            // A canvas asks first; a snip is discarded at once.
            let discard = |a: &Pic| {
                toast(Tone::Info, "Snip discarded", "");
                close(a);
            };
            if app.view.borrow().canvas {
                settle(app, discard);
            } else {
                discard(app);
            }
        }
    }
}

/// Closes the picture's tab and frees the picture, its edits and the filmstrip. Nothing is asked: see `settle`.
pub fn close(app: &Pic) {
    let path = app.view.borrow().path.clone();
    app::remove_tab(app, Route::Image(app.slot), path);
    // The pixels go now, even when a caller up the stack still holds this handle.
    app.view.replace(ViewState::default());
    app::free_slot(&app.pics, app.slot);
    reset_rows(app, app.slot);
}

/// True when the picture or the canvas has changes that are not saved.
pub fn unsaved(app: &Pic) -> bool {
    if app.view.borrow().canvas {
        canvas_unsaved(app)
    } else {
        viewer(app).get_dirty()
    }
}

/// Runs `then` now when nothing is unsaved. Otherwise the window asks "Save changes?" first, and `then` runs once they are
/// saved or given up. Cancel, or a save that fails, stops it.
pub fn settle(app: &Pic, then: impl FnOnce(&Pic) + 'static) {
    if !unsaved(app) {
        then(app);
        return;
    }
    let name = if app.view.borrow().canvas {
        "Untitled canvas".to_string()
    } else {
        let s = app.view.borrow();
        s.path
            .as_deref()
            .map_or_else(|| "this snip".into(), files::file_name)
    };
    let pic = app.clone();
    app::ask_to_save(app, &name, move |_, choice| match choice {
        0 => {
            save(&pic);
            if !unsaved(&pic) {
                then(&pic);
            }
        }
        1 => then(&pic),
        _ => {}
    });
}

/// Ctrl+N, the Canvas button and Home: a new blank canvas, in a tab of its own.
fn new_canvas(app: &Rc<App>, preset: i32, w: &str, h: &str, transparent: bool) {
    let Some((w, h)) = canvas_size(app, preset, w, h) else {
        toast(
            Tone::Warning,
            "Type a width and a height from 1 to 10000 pixels.",
            "",
        );
        return;
    };
    let bg = if transparent {
        [0, 0, 0, 0]
    } else {
        [255, 255, 255, 255]
    };
    let pic = Picture {
        w,
        h,
        rgba: bg.repeat(w as usize * h as usize),
    };
    install_canvas(app, pic, bg);
}

fn canvas_size(app: &Rc<App>, preset: i32, w: &str, h: &str) -> Option<(u32, u32)> {
    let (w, h) = match preset {
        0 => {
            let size = app.ui.window().size();
            (size.width, size.height)
        }
        1 => (1920, 1080),
        2 => (1240, 1754),
        _ => (w.trim().parse().ok()?, h.trim().parse().ok()?),
    };
    (w > 0 && h > 0 && w <= 10_000 && h <= 10_000).then_some((w, h))
}

/// Opens `pic` as a canvas in a new tab: no file, markup mode on.
fn install_canvas(app: &Rc<App>, pic: Picture, bg: [u8; 4]) {
    let app = &add(app);
    {
        let mut s = app.view.borrow_mut();
        s.canvas = true;
        s.canvas_bg = bg;
        s.pic = Some(pic);
    }
    let v = viewer(app);
    v.set_canvas(true);
    v.set_canvas_transparent(bg[3] == 0);
    v.set_info_name("Untitled canvas".into());
    show_picture(app, true);
    set_mode(app, "markup");
    app::show(app, Route::Image(app.slot));
}

fn print(app: &Pic) {
    let Some(pic) = current(app) else { return };
    let title = app
        .view
        .borrow()
        .path
        .as_deref()
        .map(files::file_name)
        .unwrap_or_else(|| "Picture".into());
    match rimelight_platform::print_image(app::main_hwnd(app), &pic.rgba, pic.w, pic.h, &title) {
        Ok(true) => toast(Tone::Success, "Sent to the printer", ""),
        Ok(false) => {}
        Err(e) => toast(Tone::Danger, "Could not print", e.to_string()),
    }
}

fn share(app: &Pic) {
    let Some(path) = app.view.borrow().path.clone().filter(|p| p.exists()) else {
        toast(Tone::Warning, "Save the picture first, then share it.", "");
        return;
    };
    if viewer(app).get_dirty() {
        toast(
            Tone::Info,
            "Sharing the saved file",
            "Changes not saved yet aren't included.",
        );
    }
    if let Err(e) =
        rimelight_platform::share_file(app::main_hwnd(app), &path, &files::file_name(&path))
    {
        toast(Tone::Danger, "Could not share", e.to_string());
    }
}

/// The filmstrip shows, or hides, under every open picture.
fn toggle_filmstrip(app: &Rc<App>) {
    let v = tools(app);
    v.set_filmstrip(!v.get_filmstrip());
    for pic in pics(app) {
        sync_thumbs(&pic);
    }
}

/// Keeps the filmstrip in step with the folder: new thumbnails (made in the background) for a new folder, otherwise
/// only the current and picked marks.
fn sync_thumbs(app: &Pic) {
    if !viewer(app).get_filmstrip() {
        return;
    }
    let (folder, dir, same) = {
        let s = app.view.borrow();
        let dir = s
            .folder
            .first()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf);
        let same = s
            .thumbs
            .as_ref()
            .is_some_and(|m| m.row_count() == s.folder.len())
            && s.thumbs_dir == dir;
        (s.folder.clone(), dir, same)
    };
    if !same {
        let model = Rc::new(VecModel::from(
            folder
                .iter()
                .map(|p| ui::Thumb {
                    image: slint::Image::default(),
                    name: files::file_name(p).into(),
                    current: false,
                    selected: false,
                })
                .collect::<Vec<_>>(),
        ));
        let generation = {
            let mut s = app.view.borrow_mut();
            s.thumbs_gen = app::next_ticket();
            s.thumbs = Some(Rc::clone(&model));
            s.thumbs_dir = dir;
            s.picked.clear();
            s.thumbs_gen
        };
        viewer(app).set_thumbs(ModelRc::from(model));
        let slot = app.slot;
        std::thread::spawn(move || {
            for (i, p) in folder.into_iter().enumerate() {
                let Some(thumb) = rimelight_picture::thumbnail_within(&p, 240, 176) else {
                    continue;
                };
                let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                    &thumb.rgba,
                    thumb.w,
                    thumb.h,
                );
                let keep_going = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
                let flag = std::sync::Arc::clone(&keep_going);
                post(move |a| {
                    let pic = pic(a, slot).filter(|p| p.view.borrow().thumbs_gen == generation);
                    let Some(pic) = pic else {
                        flag.store(false, std::sync::atomic::Ordering::Relaxed);
                        return;
                    };
                    let s = pic.view.borrow();
                    if let Some(m) = s.thumbs.as_ref()
                        && let Some(mut row) = m.row_data(i)
                    {
                        row.image = slint::Image::from_rgba8(buf);
                        m.set_row_data(i, row);
                    }
                });
                if !keep_going.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
            }
        });
    }
    let s = app.view.borrow();
    if let Some(m) = s.thumbs.as_ref() {
        for i in 0..m.row_count() {
            if let Some(mut row) = m.row_data(i) {
                let (current, selected) = (i == s.index, s.picked.contains(&i));
                if row.current != current || row.selected != selected {
                    row.current = current;
                    row.selected = selected;
                    m.set_row_data(i, row);
                }
            }
        }
    }
}

/// A click in the filmstrip opens that picture; Ctrl+click (or Shift+click) picks pictures to compare side by side.
fn thumb_clicked(app: &Pic, i: usize, add: bool) {
    let Some(path) = app.view.borrow().folder.get(i).cloned() else {
        return;
    };
    if !add {
        app.view.borrow_mut().picked.clear();
        viewer(app).set_comparing(false);
        go_to(app, Some(path));
        return;
    }
    let picked = {
        let mut s = app.view.borrow_mut();
        if s.picked.is_empty() {
            let current = s.index;
            s.picked.push(current);
        }
        if let Some(at) = s.picked.iter().position(|p| *p == i) {
            s.picked.remove(at);
        } else {
            s.picked.push(i);
        }
        s.picked
            .iter()
            .filter_map(|p| s.folder.get(*p).cloned())
            .collect::<Vec<_>>()
    };
    sync_thumbs(app);
    let v = viewer(app);
    if picked.len() < 2 {
        v.set_comparing(false);
        return;
    }
    // The grid: as square as it can be (2 pictures side by side, 3 as 2 + 1, 4 as 2 by 2, and so on).
    let cols = (picked.len() as f64).sqrt().ceil() as i32;
    let rows = (picked.len() as i32 + cols - 1) / cols;
    v.set_compare_cols(cols);
    v.set_compare_rows(rows);
    v.set_comparing(true);
    v.set_compare_images(ModelRc::new(VecModel::from(vec![
        slint::Image::default();
        picked.len()
    ])));
    let generation = app.view.borrow().generation;
    let slot = app.slot as i32;
    for (place, p) in picked.into_iter().enumerate() {
        std::thread::spawn(move || {
            let Ok(pic) = rimelight_picture::load(&p) else {
                return;
            };
            // Side by side, each needs only a screen's worth of pixels.
            let pic = if pic.w.max(pic.h) > 2560 {
                let f = 2560.0 / pic.w.max(pic.h) as f32;
                rimelight_picture::resize(
                    &pic,
                    (pic.w as f32 * f) as u32,
                    (pic.h as f32 * f) as u32,
                )
            } else {
                pic
            };
            let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                &pic.rgba, pic.w, pic.h,
            );
            post(move |_| {
                with_pic(slot, |a| {
                    if a.view.borrow().generation != generation {
                        return;
                    }
                    let model = viewer(a).get_compare_images();
                    if place < model.row_count() {
                        model.set_row_data(place, slint::Image::from_rgba8(buf));
                    }
                });
            });
        });
    }
}

pub fn close_compare(app: &Pic) {
    app.view.borrow_mut().picked.clear();
    viewer(app).set_comparing(false);
    sync_thumbs(app);
}

/// The open picture was renamed on disk: the folder list and the title follow the new name.
pub fn renamed(app: &Pic, new: &Path) {
    {
        let mut s = app.view.borrow_mut();
        s.path = Some(new.to_path_buf());
        s.folder = files::sibling_pictures(new);
        s.index = s.folder.iter().position(|p| p == new).unwrap_or(0);
        s.file_size = std::fs::metadata(new).map(|m| m.len()).unwrap_or(0);
    }
    viewer(app).set_info_name(files::file_name(new).into());
    update_position(app);
    show_picture(app, false);
}
