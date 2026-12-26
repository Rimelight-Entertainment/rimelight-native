//! Media's pages. It has no rail, so they are in no area.

use rimelight_shell::routes::Page;

use crate::Route;

rimelight_shell::pages! {
    /// Every page of the app.
    pub const SITE: SiteMap<()> for Route, areas: &[];
    Page::new("/home", "Home", "house") => Home,
    Page::new("/files", "Files", "folder-open") => Files,
    Page::new("/voice", "Voice recorder", "mic") => Voice,
    Page::new("/camera", "Camera", "camera") => Camera,
    Page::new("/image/:slot", "Snip", "image").under("/files") => Image(slot) [slot],
    Page::new("/player/:slot", "Audio", "audio-lines").under("/files") => Player(slot) [slot],
    Page::new("/text/:slot", "Untitled", "file-text").under("/files") => Text(slot) [slot],
}
