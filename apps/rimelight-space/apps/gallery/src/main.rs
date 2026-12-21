//! Space's component gallery: the shared `rimelight_gallery` (rimelight-rs `apps/gallery`) with Space's own stories as its
//! app stories. The stories folder is `crates/space_ui/ui/stories` (`stories.txt` and `stories.slint`), used as the
//! default `--stories` folder, so `--stories` is not needed.
//!
//! Every flag of the shared gallery works (`--story`, `--theme`, `--locale`, `--viewport`, `--text-scale`, `--size`,
//! `--list-stories`, `--foundations`, ...). See rimelight-rs `apps/gallery/README.md`.

use std::path::Path;
use std::process::ExitCode;

/// The app's story folder: `ui/stories` in space_ui, next to the markup it is compiled with.
const SPACE_STORIES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/space_ui/ui/stories"
);

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    rimelight_gallery::run(&args, Some(Path::new(SPACE_STORIES)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Space's stories compile with the shared gallery's markup and libraries, and the story list parses with the
    /// list empty (the issues board is the shared BoardPage).
    #[test]
    fn space_stories_compile() {
        rimelight_gallery::harness::install_headless().expect("install the testing backend");
        rimelight_gallery::harness::compile(Some(Path::new(SPACE_STORIES)))
            .expect("Space's stories compile");
        let stories = rimelight_gallery::registry::load_app_stories(Path::new(SPACE_STORIES))
            .expect("stories.txt parses");
        assert!(stories.is_empty(), "stories.txt lists no Space-only story");
    }
}
