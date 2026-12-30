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
    Page::new("/image/:slot", "Image", "image") => Image(slot) [slot],
    Page::new("/player/:slot", "Audio or video", "audio-lines") => Player(slot) [slot],
    Page::new("/text/:slot", "Text file", "file-text") => Text(slot) [slot],
}
