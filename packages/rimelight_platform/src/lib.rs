//! rimelight_platform: the OS calls Rimelight Media and Rimelight Space share, behind one portable API.
//!
//! - `win32` (Windows only): screen capture with GDI, top-level window listing and window styling (alpha, z-order,
//!   owner), the Win+Shift+S hook, the start lock, Recycle Bin, known folders, print, Share and text recognition.
//! - `android` (Android only): open a URL, read the activity's intent data, save a download and pick an image, through JNI.
//! - `web` (wasm32 only): the browser's file picker.
//! - `cast` (Windows, macOS and Linux): casting a file or the window to a TV on the network (`wire_cast!`).
//! - `frame` (Windows, macOS and Linux): the window frame the apps draw themselves (`wire_frame!`).
//! - `webview` (every target): a native web view over a rectangle of the window, for web-only content blocks.
//! - `notification` (every target): OS notifications. WinRT toasts on Windows, the browser's Notification on wasm32, and an
//!   `Err` naming the gap on Android, macOS and Linux.
//!
//! Every function at the crate root works on every target. Where the OS has no such call the answer is empty
//! (`None`, `false`, an empty list) or an `Err` naming the platform, so callers need no `cfg` of their own.
//! [`focus_window`] is the one exception: it exists on Windows only, where the Slint window can be reached through winit.
//!
//! Unsafe code is denied crate-wide. It is allowed only in `win32` and `android`, and each unsafe block there has a
//! `// SAFETY:` comment (the audit notes at the top of those modules list them).

#[cfg(windows)]
#[allow(unsafe_code)]
pub mod win32;

#[cfg(target_os = "android")]
#[allow(unsafe_code)]
pub mod android;

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
pub mod cast;
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
pub mod frame;

/// The browser's own dialogs (wasm32 only).
#[cfg(target_arch = "wasm32")]
pub mod web {
    use wasm_bindgen::JsCast as _;
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{HtmlElement, HtmlInputElement};

    /// Asks for an image with the browser's file picker, and gives its first `most` bytes. None when the person cancels. The
    /// browser only opens it soon after a click.
    pub async fn pick_image(most: usize) -> Result<Option<Vec<u8>>, String> {
        let failed = |_| "The browser could not open the image.".to_string();
        let document = web_sys::window().and_then(|w| w.document());
        let document = document.ok_or("There is no page to ask on.")?;
        let input = document.create_element("input").map_err(failed)?;
        let input: HtmlInputElement = input.unchecked_into();
        input.set_type("file");
        input.set_accept("image/png,image/jpeg,image/webp");
        // Safari only opens the picker of an input that is on the page.
        input.set_hidden(true);
        let body: Option<HtmlElement> = document.body();
        body.ok_or("There is no page to ask on.")?
            .append_child(&input)
            .map_err(failed)?;
        let answered = js_sys::Promise::new(&mut |done, _| {
            for event in ["change", "cancel"] {
                let _ = input.add_event_listener_with_callback(event, &done);
            }
        });
        input.click();
        let answer = JsFuture::from(answered).await;
        input.remove();
        answer.map_err(failed)?;
        let Some(file) = input.files().and_then(|files| files.get(0)) else {
            return Ok(None);
        };
        let start = file
            .slice_with_f64_and_f64(0.0, most as f64)
            .map_err(failed)?;
        let bytes = JsFuture::from(start.array_buffer()).await.map_err(failed)?;
        Ok(Some(js_sys::Uint8Array::new(&bytes).to_vec()))
    }
}

/// Native web views over a rectangle of the window (every target; see the module docs).
pub mod webview;

/// OS notifications (every target; see the module docs for the app ids, threads and the closed-app limits).
pub mod notification;

pub use notification::{OsNotification, request_notification_permission, show_notification};

/// Registers `app_id` for this user so Windows shows its notifications under `display_name` (Windows: a per-user registry
/// entry, safe to call on every start). Call it once at start-up in an app that runs from `cargo run` as well as from
/// its installed shortcut. Other targets: `Err`, since they have no such registration.
pub fn register_app_user_model_id(app_id: &str, display_name: &str) -> Result<(), String> {
    imp::register_app_user_model_id(app_id, display_name)
}

/// Brings the window to the front and gives it focus (Windows only: through winit, which Windows may refuse while another
/// app is in front). Not on other targets: the Slint window is not reachable through winit there, so the call is missing.
#[cfg(windows)]
pub fn focus_window(window: &slint::Window) {
    use slint::winit_030::WinitWindowAccessor as _;
    let _ = window.with_winit_window(|winit| winit.focus_window());
}

#[cfg(windows)]
mod dialogs;

#[cfg(windows)]
use win32 as imp;

#[cfg(not(windows))]
use portable as imp;

/// File-type choices for the dialogs: each pair is a display name and its extensions without the dot, for example
/// `&[("Images", &["png", "jpg"]), ("All files", &["*"])]`. An empty slice shows every file.
pub type FileFilter<'a> = &'a [(&'a str, &'a [&'a str])];

/// A rectangle in physical screen pixels (virtual-desktop coordinates, can be negative).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ScreenRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// A top-level window: its handle (an `HWND` as `isize`), its title and its bounds on screen. Bounds are the default
/// rectangle when the listing did not need them (see [`WindowList::popout_owners`]).
#[derive(Debug, Clone)]
pub struct TopWindow {
    pub hwnd: isize,
    pub title: String,
    pub rect: ScreenRect,
}

/// Which top-level windows [`list_windows`] returns. Two presets cover the two apps; both rules are kept:
///
/// - [`WindowList::capturable`] (Media, snips and recordings): skips hidden, minimised, tool and cloaked windows and any
///   window of this process except `keep` (the main window); a window without bounds is skipped. No limit.
/// - [`WindowList::popout_owners`] (Space, the owner picker of a pop-out): visible titled windows of any process, except
///   `exclude`; a window without bounds is listed with a default rectangle; at most 200 windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowList {
    /// Windows of this process that are still listed (capturable mode only).
    pub keep: Option<isize>,
    /// A window never listed (the caller's own window).
    pub exclude: Option<isize>,
    /// True: the capture rules (see the type docs). False: the pop-out owner rules.
    pub capturable_only: bool,
    /// The most windows to return; None for no limit.
    pub limit: Option<usize>,
}

impl WindowList {
    /// The capture rules, keeping `keep` (the main window) in the list.
    pub fn capturable(keep: isize) -> Self {
        Self {
            keep: Some(keep),
            exclude: None,
            capturable_only: true,
            limit: None,
        }
    }

    /// The pop-out owner rules, leaving out `exclude` (the pop-out itself).
    pub fn popout_owners(exclude: isize) -> Self {
        Self {
            keep: None,
            exclude: Some(exclude),
            capturable_only: false,
            limit: Some(200),
        }
    }
}

/// The user folders Windows keeps for the apps (OneDrive can move them).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserFolder {
    Pictures,
    Videos,
    Music,
}

/// Copies screen pixels into one reusable bitmap (BGRA rows, top-down). On a target without screen capture,
/// [`ScreenGrabber::new`] returns `None`.
pub use imp::ScreenGrabber;

/// The bounding box of every monitor, in physical pixels.
pub fn virtual_screen() -> ScreenRect {
    imp::virtual_screen()
}

/// The pointer position and the rectangle of the monitor it is on (physical pixels).
pub fn cursor_monitor() -> Option<((i32, i32), ScreenRect)> {
    imp::cursor_monitor()
}

/// Centres a window on the monitor the pointer is on. Call it before the window is shown, or right after: the position
/// is set at once from the window's known size, so the window opens in the middle instead of at the system's default
/// spot (top-left). Once the winit window exists the centring runs again with its real outer size, which corrects any
/// difference the first pass could not see (Windows).
#[cfg(windows)]
pub fn center_window<T: slint::ComponentHandle + 'static>(ui: &T) {
    use slint::winit_030::WinitWindowAccessor as _;
    place_centred(ui.window());
    let weak = ui.as_weak();
    // The handle is dropped on purpose: the task runs to the end on the loop.
    let _ = slint::spawn_local(async move {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let Ok(winit) = ui.window().winit_window().await else {
            return;
        };
        let size = winit.outer_size();
        place_centred_with(ui.window(), size.width as i32, size.height as i32);
    });
}

/// Centres `window` using its Slint size (the size it is laid out at).
#[cfg(windows)]
fn place_centred(window: &slint::Window) {
    let size = window.size();
    place_centred_with(window, size.width as i32, size.height as i32);
}

/// Sets `window`'s position so a `width` x `height` window sits in the middle of the monitor the pointer is on.
#[cfg(windows)]
fn place_centred_with(window: &slint::Window, width: i32, height: i32) {
    let Some((_, mon)) = cursor_monitor() else {
        return;
    };
    let x = mon.x + (mon.w - width).max(0) / 2;
    let y = mon.y + (mon.h - height).max(0) / 2;
    window.set_position(slint::PhysicalPosition::new(x, y));
}

/// Centres a window (Windows only; elsewhere the window keeps the placement the system gives it).
#[cfg(not(windows))]
pub fn center_window<T>(_ui: &T) {}

/// Visible top-level windows matching `list`, front-most first.
pub fn list_windows(list: WindowList) -> Vec<TopWindow> {
    imp::list_windows(list)
}

/// Tells Explorer that file associations changed, so icons and "Open with" refresh.
pub fn file_types_changed() {
    imp::file_types_changed()
}

/// Keeps one of our windows out of screenshots and recordings (WDA_EXCLUDEFROMCAPTURE). `hwnd` is an `HWND` as `isize`.
pub fn exclude_from_capture(hwnd: isize) {
    imp::exclude_from_capture(hwnd)
}

/// Turns off the open and close animations for every window of `window_class` from its creation on. Call once on the UI
/// thread, before any window is shown. The class is the one set on the window (winit's `with_class_name`).
pub fn start_no_window_animations(window_class: &str) {
    imp::start_no_window_animations(window_class)
}

/// Starts the Win+Shift+S hook (once). Win+Shift+S is then swallowed and reported by [`take_win_shift_s`].
pub fn start_win_shift_s_hook() {
    imp::start_win_shift_s_hook()
}

/// True once after each Win+Shift+S that the hook swallowed.
pub fn take_win_shift_s() -> bool {
    imp::take_win_shift_s()
}

/// Takes the named start lock for this user (`Local\\...` names are per session). True for the one process that holds
/// it; Windows frees it when that process ends, or when [`release_start_lock`] is called first.
pub fn take_start_lock(name: &str) -> bool {
    imp::take_start_lock(name)
}

/// Gives the start lock up now, so the copy that takes over can start at once.
pub fn release_start_lock() {
    imp::release_start_lock()
}

/// The running copy's single-instance claim (see [`acquire_single_instance`]). Dropping it stops the listener and frees the
/// name for the next start.
pub use imp::InstanceGuard;

/// Makes this copy the only running one for `app_id`, per user and per session (Windows: a named mutex and a named
/// activation event in the `Local` namespace; nothing but the signal is passed between copies).
///
/// - The first copy gets `Ok(Some(guard))` and keeps the guard for its whole life. Each later start that asks for a
///   window makes `on_activate` run once, on a listener thread (never the UI thread: hand the work to the UI thread).
///   `on_activate` must return promptly, because dropping the guard waits for the listener to stop.
/// - A later start gets `Ok(None)` and should exit. With `signal_running` true it has asked the running copy to show
///   itself first. With `signal_running` false (a `--background` start) it only leaves, so a running copy is not shown.
/// - A start that finds the running copy still starting waits up to 2 s for its activation event. A running copy that
///   quits while the signal is sent does not lose the start: the new copy takes the name and returns `Ok(Some(guard))`.
///   A copy that does not answer within 1.5 s after the signal makes the start return `Ok(None)`. So no start hangs.
/// - `Err` when the name cannot be created or opened. The caller should then start as if no other copy ran.
///
/// Call it in `main` after the Velopack hooks (`rimelight_update::init`), which must run in every process and are never
/// blocked by a running copy. Other targets: always `Ok(Some(guard))`.
pub fn acquire_single_instance<F>(
    app_id: &str,
    signal_running: bool,
    on_activate: F,
) -> Result<Option<InstanceGuard>, String>
where
    F: Fn() + Send + 'static,
{
    imp::acquire_single_instance(app_id, signal_running, Box::new(on_activate))
}

/// True when the start-with-Windows entry `app_name` exists for this user (HKCU Run). False on other targets.
pub fn start_at_login(app_name: &str) -> bool {
    imp::start_at_login(app_name)
}

/// Adds (`enabled`) or removes the start-with-Windows entry `app_name` (HKCU Run only: no administrator rights). The
/// entry starts [`stable_launcher`] for the running app, with `args` after it, each quoted by [`run_entry_command`].
/// The stable launcher is Velopack's `<root>\<app_name>.exe`, so the entry keeps working across updates. `Err` names
/// the registry call that failed, and says so on other targets (there is no such setting there).
pub fn set_start_at_login(app_name: &str, enabled: bool, args: &[&str]) -> Result<(), String> {
    imp::set_start_at_login(app_name, enabled, args)
}

/// The command line of a Run entry: `exe` in double quotes, then each argument quoted by the rules that
/// CommandLineToArgvW reads back (an argument with spaces, tabs or quotes is wrapped, and its quotes and the backslashes
/// before them are escaped). Pure, so it is tested on every target. `Err` when `exe` is empty or contains a quote.
pub fn run_entry_command(exe: &str, args: &[&str]) -> Result<String, String> {
    if exe.is_empty() || exe.contains('"') {
        return Err(format!("this path cannot be a Run entry: {exe:?}"));
    }
    let mut command = format!("\"{exe}\"");
    for arg in args {
        command.push(' ');
        command.push_str(&quote_arg(arg));
    }
    Ok(command)
}

/// One argument in the Windows command-line form (see [`run_entry_command`]).
fn quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::from('"');
    let mut backslashes = 0usize;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                // Backslashes before a quote are doubled, and the quote itself is escaped.
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                backslashes = 0;
                out.push(c);
            }
        }
    }
    // Backslashes before the closing quote are doubled.
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// The path a start-with-Windows entry should run. Velopack installs each version under `<root>\current\` and keeps a
/// stable launcher `<root>\<app_name>.exe` that starts the newest version, so an entry naming the launcher keeps working
/// after an update. A copy not run from that layout (a build, a test folder) gets `exe` itself.
pub fn stable_launcher(exe: &std::path::Path, app_name: &str) -> std::path::PathBuf {
    let in_current = exe
        .parent()
        .and_then(|dir| dir.file_name())
        .is_some_and(|name| name.eq_ignore_ascii_case("current"));
    if in_current && let Some(root) = exe.parent().and_then(std::path::Path::parent) {
        let launcher = root.join(format!("{app_name}.exe"));
        if launcher.is_file() {
            return launcher;
        }
    }
    exe.to_path_buf()
}

/// Ends this process at once (no DLL detach hang on a hand-over).
pub fn exit_now(code: u32) -> ! {
    imp::exit_now(code)
}

/// Waits up to `ms` milliseconds for process `pid` to end. True when it has ended (or cannot be watched).
pub fn wait_for_exit(pid: u32, ms: u32) -> bool {
    imp::wait_for_exit(pid, ms)
}

/// Moves a file to the Recycle Bin (undoable from there). True when it went.
pub fn recycle(path: &std::path::Path) -> bool {
    imp::recycle(path)
}

/// A user folder where Windows keeps it; None when Windows does not say.
pub fn known_folder(which: UserFolder) -> Option<std::path::PathBuf> {
    imp::known_folder(which)
}

/// Pop-up menus (the tray's) in Windows' theme (1), dark (2) or light (3).
pub fn set_menu_theme(mode: i32) {
    imp::set_menu_theme(mode)
}

/// Opens Windows' Cast panel (Win+K): show this screen on a TV or wireless display.
pub fn open_cast_panel() {
    imp::open_cast_panel()
}

/// Text in a picture (RGBA), line by line, with Windows' built-in text recognition.
pub fn recognise_text(rgba: &[u8], w: u32, h: u32) -> Result<String, String> {
    imp::recognise_text(rgba, w, h)
}

/// Opens a web address or a Windows settings link (ms-settings:...) with the system. True when the system took it.
pub fn open_uri(uri: &str) -> bool {
    imp::open_uri(uri)
}

/// The repository the apps' feedback and issue reports go to.
pub const ISSUES_REPOSITORY: &str = "https://github.com/Rimelight-Entertainment/rimelight-native";

/// The first 72 characters of `text` on one line: a GitHub issue title.
pub fn issue_title(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(72)
        .collect()
}

/// The address of a new GitHub issue in `ISSUES_REPOSITORY`, with the title, body and label filled in (percent-encoded).
pub fn new_issue_url(title: &str, body: &str, label: &str) -> String {
    fn encode(text: &str) -> String {
        let mut out = String::new();
        for byte in text.bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    out.push(byte as char)
                }
                _ => out.push_str(&format!("%{byte:02X}")),
            }
        }
        out
    }
    format!(
        "{ISSUES_REPOSITORY}/issues/new?title={}&body={}&labels={}",
        encode(title),
        encode(body),
        encode(label),
    )
}

/// Prints a picture (RGBA) fitted to the page after the print dialog; Ok(false) when the person cancels.
pub fn print_image(owner: isize, rgba: &[u8], w: u32, h: u32, title: &str) -> Result<bool, String> {
    imp::print_image(owner, rgba, w, h, title)
}

/// Opens the system Share panel for a picture file. `owner` is the window's `HWND` as `isize`.
pub fn share_file(owner: isize, path: &std::path::Path, title: &str) -> Result<(), String> {
    imp::share_file(owner, path, title)
}

/// Sets a log file for [`log_line`]. Lines are dropped until one is set.
pub fn set_log_file(path: std::path::PathBuf) {
    imp::set_log_file(path)
}

/// Appends a line (with the local time) to the log file set by [`set_log_file`].
pub fn log_line(line: &str) {
    imp::hook_log(line.to_string())
}

/// Year, month, day, hour, minute, second on the local clock.
pub fn local_time() -> [u16; 6] {
    imp::local_time()
}

/// Whole-window opacity (0..=255) of a top-level window. 255 removes the layered style.
pub fn set_window_alpha(hwnd: isize, alpha: u8) -> Result<(), String> {
    imp::set_window_alpha(hwnd, alpha)
}

/// Keeps the window below every other window, or returns it to normal. Does not move, resize or activate it.
pub fn set_always_on_bottom(hwnd: isize, on: bool) -> Result<(), String> {
    imp::set_always_on_bottom(hwnd, on)
}

/// Makes `owner` (0 = none) the owner window, so `hwnd` stays above it.
pub fn set_owner(hwnd: isize, owner: isize) -> Result<(), String> {
    imp::set_owner(hwnd, owner)
}

/// Keeps the display and the system awake while `on` is true (Windows: SetThreadExecutionState). Call it on the UI
/// thread: the state belongs to the thread that set it, and it ends when the process ends. `false` restores normal
/// power management. On Android and the other targets this does nothing: the app must hold the screen-on flag itself
/// (a window flag, set from the activity) to keep the screen on there.
pub fn keep_awake(on: bool) {
    imp::keep_awake(on)
}

/// The open-file dialog (Windows only): the paths the person picked, empty when they cancel or on other targets.
/// `multiple` allows several files. Blocks until the person answers.
pub fn pick_files(filter: FileFilter<'_>, multiple: bool) -> Vec<std::path::PathBuf> {
    #[cfg(windows)]
    {
        dialogs::pick_files(filter, multiple)
    }
    #[cfg(not(windows))]
    {
        let _ = (filter, multiple);
        Vec::new()
    }
}

/// The folder dialog (Windows only): None when the person cancels or on other targets. Blocks until they answer.
pub fn pick_folder() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    {
        dialogs::pick_folder()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// The save dialog (Windows only) starting with file name `name`: the chosen path, or None when the person cancels
/// or on other targets. Blocks until they answer. Write the file yourself after this returns.
pub fn save_file_dialog(name: &str, filter: FileFilter<'_>) -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    {
        dialogs::save_file_dialog(name, filter)
    }
    #[cfg(not(windows))]
    {
        let _ = (name, filter);
        None
    }
}

/// Portable answers for targets without the Windows calls (Android, macOS, Linux, wasm32). Nothing is captured,
/// nothing is hooked, and each call that would act on the OS says so.
#[cfg(not(windows))]
mod portable {
    use super::{ScreenRect, TopWindow, UserFolder, WindowList};

    const WINDOWS_ONLY: &str = "this is a Windows call and this platform has none";

    pub fn virtual_screen() -> ScreenRect {
        ScreenRect::default()
    }
    pub fn cursor_monitor() -> Option<((i32, i32), ScreenRect)> {
        None
    }
    pub fn list_windows(_: WindowList) -> Vec<TopWindow> {
        Vec::new()
    }
    pub fn file_types_changed() {}
    pub fn keep_awake(_: bool) {}
    pub fn exclude_from_capture(_: isize) {}
    pub fn start_no_window_animations(_: &str) {}
    pub fn start_win_shift_s_hook() {}
    pub fn take_win_shift_s() -> bool {
        false
    }
    pub fn take_start_lock(_: &str) -> bool {
        true
    }
    pub fn release_start_lock() {}
    pub fn exit_now(code: u32) -> ! {
        std::process::exit(code as i32)
    }
    pub fn wait_for_exit(_: u32, _: u32) -> bool {
        true
    }
    pub fn recycle(path: &std::path::Path) -> bool {
        std::fs::remove_file(path).is_ok()
    }
    pub fn known_folder(_: UserFolder) -> Option<std::path::PathBuf> {
        None
    }
    pub fn set_menu_theme(_: i32) {}
    pub fn open_cast_panel() {}
    pub fn recognise_text(_: &[u8], _: u32, _: u32) -> Result<String, String> {
        Err(format!("text recognition: {WINDOWS_ONLY}"))
    }
    pub fn open_uri(_: &str) -> bool {
        false
    }
    pub fn print_image(_: isize, _: &[u8], _: u32, _: u32, _: &str) -> Result<bool, String> {
        Err(format!("printing: {WINDOWS_ONLY}"))
    }
    pub fn share_file(_: isize, _: &std::path::Path, _: &str) -> Result<(), String> {
        Err(format!("sharing: {WINDOWS_ONLY}"))
    }
    pub fn set_log_file(_: std::path::PathBuf) {}
    pub fn hook_log(_: String) {}
    pub fn local_time() -> [u16; 6] {
        [2000, 1, 1, 0, 0, 0]
    }
    pub fn set_window_alpha(_: isize, _: u8) -> Result<(), String> {
        Err(format!("window alpha: {WINDOWS_ONLY}"))
    }
    pub fn set_always_on_bottom(_: isize, _: bool) -> Result<(), String> {
        Err(format!("window order: {WINDOWS_ONLY}"))
    }
    pub fn set_owner(_: isize, _: isize) -> Result<(), String> {
        Err(format!("window owner: {WINDOWS_ONLY}"))
    }
    /// Nothing to claim here: every start is the one copy (see `acquire_single_instance`).
    pub struct InstanceGuard;

    pub fn acquire_single_instance(
        _: &str,
        _: bool,
        _: Box<dyn Fn() + Send>,
    ) -> Result<Option<InstanceGuard>, String> {
        Ok(Some(InstanceGuard))
    }
    pub fn start_at_login(_: &str) -> bool {
        false
    }
    pub fn set_start_at_login(_: &str, _: bool, _: &[&str]) -> Result<(), String> {
        Err(format!("start with sign-in: {WINDOWS_ONLY}"))
    }
    pub fn register_app_user_model_id(_: &str, _: &str) -> Result<(), String> {
        Err(format!("app id registration: {WINDOWS_ONLY}"))
    }

    /// Grabs nothing: `new` is always `None`, so no grabber exists on this target.
    pub struct ScreenGrabber;

    impl ScreenGrabber {
        pub fn new(_: ScreenRect) -> Option<ScreenGrabber> {
            None
        }
        pub fn grab(&mut self, _: bool) -> Option<&[u8]> {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_entry_quotes_the_path_and_each_argument() {
        assert_eq!(
            run_entry_command(
                r"C:\Program Files\Rimelight\Rimelight Media.exe",
                &["--background"]
            )
            .unwrap(),
            r#""C:\Program Files\Rimelight\Rimelight Media.exe" --background"#
        );
        assert_eq!(
            run_entry_command(r"C:\app.exe", &[]).unwrap(),
            r#""C:\app.exe""#
        );
        assert!(run_entry_command("", &[]).is_err());
        assert!(run_entry_command(r#"C:\a"b.exe"#, &[]).is_err());
    }

    #[test]
    fn arguments_follow_the_command_line_rules() {
        assert_eq!(quote_arg("--background"), "--background");
        assert_eq!(quote_arg("a b"), r#""a b""#);
        assert_eq!(quote_arg(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quote_arg(r"a b\"), r#""a b\\""#);
        assert_eq!(quote_arg(r#"a\"b"#), r#""a\\\"b""#);
        assert_eq!(quote_arg(""), r#""""#);
    }

    #[test]
    fn the_stable_launcher_is_the_velopack_root_when_present() {
        let root = std::env::temp_dir().join(format!("rl-launcher-{}", std::process::id()));
        let current = root.join("current");
        std::fs::create_dir_all(&current).unwrap();
        let exe = current.join("rimelight-media.exe");
        // No root launcher yet: the copy's own path.
        assert_eq!(stable_launcher(&exe, "Rimelight Media"), exe);
        let launcher = root.join("Rimelight Media.exe");
        std::fs::write(&launcher, b"stub").unwrap();
        assert_eq!(stable_launcher(&exe, "Rimelight Media"), launcher);
        // A copy that is not in a current folder keeps its own path.
        let loose = root.join("rimelight-media.exe");
        assert_eq!(stable_launcher(&loose, "Rimelight Media"), loose);
        let _ = std::fs::remove_dir_all(&root);
    }
}
