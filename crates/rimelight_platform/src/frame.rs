//! The window frame the desktop apps draw themselves (rimelight_shell's `window-frame.slint`): what its title bar asks the
//! system for. [`wire_frame!`](crate::wire_frame) answers the markup's `WindowCtl` global with the functions here.
//!
//! Windows, macOS and Linux only: on a phone and in a browser the system owns the window, and `WindowCtl.custom-frame` stays
//! false.

use std::cell::Cell;
use std::rc::Rc;

use slint::winit_030::{WinitWindowAccessor as _, winit};

/// Where the maximise button is: x, y, width and height in logical pixels of the window. A width of 0 when it isn't shown.
pub type ButtonArea = Rc<Cell<[f32; 4]>>;

/// True where the system draws nothing round a window without its frame (Linux), so the app draws a thin line.
pub const NEEDS_OUTLINE: bool = cfg!(target_os = "linux");

/// Moves the window with the pointer, until the button is released.
pub fn drag(window: &slint::Window) {
    let _ = window.with_winit_window(|w| w.drag_window());
}

/// Gives the window the shadow and the round corners the system's own frame has, and Windows' snap layouts over the maximise
/// button at `area`. It waits for the window to exist, so call it any time after the component is made.
pub fn attach<T: slint::ComponentHandle + 'static>(ui: &T, area: ButtonArea) {
    let weak = ui.as_weak();
    // The handle is dropped on purpose: the task runs to the end on the loop.
    let _ = slint::spawn_local(async move {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let Ok(window) = ui.window().winit_window().await else {
            return;
        };
        dress(&window, area);
    });
}

#[cfg(windows)]
fn dress(window: &winit::window::Window, area: ButtonArea) {
    use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
    use winit::platform::windows::{CornerPreference, WindowExtWindows as _};
    window.set_undecorated_shadow(true);
    window.set_corner_preference(CornerPreference::Round);
    if let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|h| h.as_raw()) {
        crate::win32::snap_layouts(handle.hwnd.get(), area);
    }
}

#[cfg(target_os = "macos")]
fn dress(window: &winit::window::Window, _area: ButtonArea) {
    use winit::platform::macos::WindowExtMacOS as _;
    window.set_has_shadow(true);
}

#[cfg(target_os = "linux")]
fn dress(_window: &winit::window::Window, _area: ButtonArea) {}

/// Windows' shadow and round corners leave a thin gap round a full-screen window (winit insets the client area for the
/// shadow), so both are off in full screen and back on leaving it.
#[cfg(windows)]
pub fn fit_full_screen(window: &slint::Window, on: bool) {
    use winit::platform::windows::{CornerPreference, WindowExtWindows as _};
    let _ = window.with_winit_window(|w| {
        w.set_undecorated_shadow(!on);
        w.set_corner_preference(if on {
            CornerPreference::DoNotRound
        } else {
            CornerPreference::Round
        });
    });
}

/// Elsewhere full screen already covers the screen.
#[cfg(not(windows))]
pub fn fit_full_screen(_window: &slint::Window, _on: bool) {}

/// Gives a window its own title bar: answers the `WindowCtl` global (`$ctl`) of the window `$ui`. Every compiled Slint module has
/// its own `WindowCtl`, so each app, set-up window and update window calls this once, before it shows the window. The theme and the
/// language are the app's to answer.
#[macro_export]
macro_rules! wire_frame {
    ($ui:expr, $ctl:ty) => {{
        use slint::ComponentHandle as _;
        let ui = &$ui;
        let ctl = ui.global::<$ctl>();
        let area = $crate::frame::ButtonArea::default();
        let weak = ui.as_weak();
        ctl.on_drag(move || {
            if let Some(ui) = weak.upgrade() {
                $crate::frame::drag(ui.window());
            }
        });
        let weak = ui.as_weak();
        ctl.on_minimize(move || {
            if let Some(ui) = weak.upgrade() {
                ui.window().set_minimized(true);
            }
        });
        let weak = ui.as_weak();
        ctl.on_toggle_maximize(move || {
            if let Some(ui) = weak.upgrade() {
                let on = !ui.window().is_maximized();
                ui.window().set_maximized(on);
                ui.global::<$ctl>().set_maximized(on);
            }
        });
        let weak = ui.as_weak();
        ctl.on_toggle_full_screen(move || {
            if let Some(ui) = weak.upgrade() {
                let on = !ui.window().is_fullscreen();
                $crate::frame::fit_full_screen(ui.window(), on);
                ui.window().set_fullscreen(on);
                ui.global::<$ctl>().set_full_screen(on);
            }
        });
        // The same request as the system's own close button, so the app's close handler runs (it may keep the app in the tray).
        let weak = ui.as_weak();
        ctl.on_close(move || {
            if let Some(ui) = weak.upgrade() {
                ui.window()
                    .dispatch_event(slint::platform::WindowEvent::CloseRequested);
            }
        });
        // The system can maximise the window too (a drag to the screen's edge, Win+Up): each has another size.
        let weak = ui.as_weak();
        ctl.on_resized(move || {
            if let Some(ui) = weak.upgrade() {
                let ctl = ui.global::<$ctl>();
                ctl.set_maximized(ui.window().is_maximized());
                let full = ui.window().is_fullscreen();
                ctl.set_full_screen(full);
                // Some apps enter full screen themselves (a key, a video).
                $crate::frame::fit_full_screen(ui.window(), full);
            }
        });
        let button = area.clone();
        ctl.on_maximize_area(move |x, y, w, h| button.set([x, y, w, h]));
        ctl.set_outline($crate::frame::NEEDS_OUTLINE);
        ctl.set_custom_frame(true);
        $crate::frame::attach(ui, area);
    }};
}
