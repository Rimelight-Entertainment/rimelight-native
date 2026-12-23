//! Plain rules of the FileUpload component (spec `FileUpload`): the text under the drop area and the selection after a
//! pick, and the native file dialog behind `FileUploadModel.pick` (`pick`, through the `rfd` crate). `wire_ui!` exposes these
//! rules and the dialog as the `FileUploadModel` global.

/// The text under the drop area: the file name for one file, or the count followed by `suffix` ("files selected") for
/// more. Empty for no files.
pub fn label(files: &[String], suffix: &str) -> String {
    match files {
        [] => String::new(),
        [one] => basename(one).to_string(),
        many => format!("{} {}", many.len(), suffix),
    }
}

/// The last path segment, for both `/` and `\` separators.
fn basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// The selection after a pick. A pick replaces the selection, as the browser file input does. A single-file field keeps
/// only the first picked file.
pub fn selection(picked: &[String], multiple: bool) -> Vec<String> {
    if multiple {
        picked.to_vec()
    } else {
        picked.iter().take(1).cloned().collect()
    }
}

/// Web and mobile builds have no blocking file dialog, so nothing is picked there.
#[cfg(any(target_arch = "wasm32", target_os = "android", target_os = "ios"))]
pub fn pick(_accept: &str, _multiple: bool) -> Vec<String> {
    Vec::new()
}

/// Opens the native file dialog for `accept` (a list such as "image/*, application/pdf") and returns the chosen paths. One
/// file is picked unless `multiple` is set. A cancelled dialog returns no files.
#[cfg(not(any(target_arch = "wasm32", target_os = "android", target_os = "ios")))]
pub fn pick(accept: &str, multiple: bool) -> Vec<String> {
    let mut dialog = rfd::FileDialog::new();
    let extensions = extensions_for(accept);
    if !extensions.is_empty() {
        let refs: Vec<&str> = extensions.iter().map(String::as_str).collect();
        dialog = dialog.add_filter("Accepted files", refs.as_slice());
    }
    let paths: Vec<std::path::PathBuf> = if multiple {
        dialog.pick_files().unwrap_or_default()
    } else {
        dialog.pick_file().into_iter().collect()
    };
    paths
        .into_iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect()
}

/// The file extensions an accept list allows: `.ext` entries as written, and the usual extensions for the MIME groups the
/// dialog understands. Other MIME types add no filter.
#[cfg(not(any(target_arch = "wasm32", target_os = "android", target_os = "ios")))]
fn extensions_for(accept: &str) -> Vec<String> {
    let mut out = Vec::new();
    for token in accept
        .split(',')
        .map(str::trim)
        .filter(|token| !token.is_empty())
    {
        if let Some(extension) = token.strip_prefix('.') {
            out.push(extension.to_lowercase());
            continue;
        }
        let known: &[&str] = match token {
            "image/*" => &["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg"],
            "video/*" => &["mp4", "webm", "mov", "mkv"],
            "audio/*" => &["mp3", "wav", "ogg", "flac", "m4a"],
            "application/pdf" => &["pdf"],
            _ => &[],
        };
        out.extend(known.iter().map(|extension| extension.to_string()));
    }
    out
}
