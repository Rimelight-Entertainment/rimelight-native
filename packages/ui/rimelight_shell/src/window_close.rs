//! What closing a window does: a pure decision, with no Slint in it, so every rule is tested here.
//!
//! The apps that keep running in the tray (Rimelight Space, Rimelight Personal) close their main window into the tray when
//! the setting is on and the tray icon exists. Every other close quits, as it did before the tray existed.

/// What the window's close request should do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    /// Hide the main window. The app keeps running in the tray, with its live connections and notifications.
    HideToTray,
    /// Quit: the app runs its quit cleanup and ends the event loop.
    Quit,
    /// Close this window as usual (a pop-out, a dialog). The app keeps running.
    CloseWindow,
}

/// The facts the decision reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CloseInputs {
    /// The "keep running in the tray" setting is on.
    pub tray_setting: bool,
    /// The tray icon was actually created. Slint creates it lazily and only logs a failure, so the app must check that
    /// its tray component is live (see the integration guide); a false here means the window must not hide.
    pub tray_available: bool,
    /// The app is quitting for real: the tray's Quit, sign-out or shutdown, an update being applied, or an uninstall.
    pub quitting: bool,
    /// The window that is closing is the app's main window (not a pop-out or a dialog).
    pub main_window: bool,
}

/// The close decision. Rules, in order:
///
/// 1. A real quit always quits. Sign-out, shutdown, updates and uninstall are never blocked by the tray.
/// 2. A window other than the main window closes as usual, and the app keeps running.
/// 3. The main window hides to the tray only when the setting is on AND the tray icon exists.
/// 4. Otherwise the main window quits. In particular, the app never runs hidden with no icon to reach it.
pub fn close_action(inputs: CloseInputs) -> CloseAction {
    if inputs.quitting {
        return CloseAction::Quit;
    }
    if !inputs.main_window {
        return CloseAction::CloseWindow;
    }
    if inputs.tray_setting && inputs.tray_available {
        CloseAction::HideToTray
    } else {
        CloseAction::Quit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs(
        tray_setting: bool,
        tray_available: bool,
        quitting: bool,
        main_window: bool,
    ) -> CloseInputs {
        CloseInputs {
            tray_setting,
            tray_available,
            quitting,
            main_window,
        }
    }

    #[test]
    fn main_window_hides_only_with_the_setting_and_a_tray_icon() {
        assert_eq!(
            close_action(inputs(true, true, false, true)),
            CloseAction::HideToTray
        );
        // Setting off: closing quits, as before.
        assert_eq!(
            close_action(inputs(false, true, false, true)),
            CloseAction::Quit
        );
        // Tray icon missing: quit, so the app never hides with nothing to reach it.
        assert_eq!(
            close_action(inputs(true, false, false, true)),
            CloseAction::Quit
        );
        assert_eq!(
            close_action(inputs(false, false, false, true)),
            CloseAction::Quit
        );
    }

    #[test]
    fn a_real_quit_always_quits() {
        for tray_setting in [false, true] {
            for tray_available in [false, true] {
                for main_window in [false, true] {
                    assert_eq!(
                        close_action(inputs(tray_setting, tray_available, true, main_window)),
                        CloseAction::Quit,
                        "setting {tray_setting}, tray {tray_available}, main {main_window}"
                    );
                }
            }
        }
    }

    #[test]
    fn other_windows_close_and_never_hide_the_app_or_quit_it() {
        for tray_setting in [false, true] {
            for tray_available in [false, true] {
                assert_eq!(
                    close_action(inputs(tray_setting, tray_available, false, false)),
                    CloseAction::CloseWindow
                );
            }
        }
    }
}
