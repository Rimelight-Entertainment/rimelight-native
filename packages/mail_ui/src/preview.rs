//! Pure rules for attachment previews, shared by Rimelight Personal and Rimelight Space: what a downloaded file is, the
//! size limits, the text to show, and the names of temporary files. No decoder, player or file system here: each app
//! decodes pictures and plays media itself (those need their own crates, and this crate has none).
//!
//! The type comes from the magic bytes. The file name's extension is only a hint, used where the bytes alone are not
//! enough (raw MPEG and ADTS audio, which have no magic beyond a frame sync). HTML and SVG are text, shown as text.

/// Pictures larger than this many pixels are not decoded (a small file can expand into a huge image).
pub const MAX_PIXELS: u64 = 40_000_000;

/// Text shows at most this many bytes. The rest stays in the file, which Save writes out whole.
pub const MAX_TEXT_BYTES: usize = 1024 * 1024;

/// What a file's bytes say it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Png,
    Jpeg,
    Gif,
    WebP,
    Bmp,
    Ico,
    Mp3,
    Wav,
    Flac,
    Ogg,
    Aac,
    M4a,
    Aiff,
    Mp4,
    Mov,
    Webm,
    Mkv,
    /// UTF-8 text, including HTML and SVG (shown as plain text only).
    Text,
    /// Anything else, including formats no app here decodes (HEIC, AVIF).
    Unknown,
}

impl Kind {
    /// The picture formats the apps' decoders read (PNG, JPEG, WebP, GIF, BMP, ICO).
    pub fn is_image(self) -> bool {
        matches!(
            self,
            Kind::Png | Kind::Jpeg | Kind::Gif | Kind::WebP | Kind::Bmp | Kind::Ico
        )
    }

    pub fn is_audio(self) -> bool {
        matches!(
            self,
            Kind::Mp3 | Kind::Wav | Kind::Flac | Kind::Ogg | Kind::Aac | Kind::M4a | Kind::Aiff
        )
    }

    pub fn is_video(self) -> bool {
        matches!(self, Kind::Mp4 | Kind::Mov | Kind::Webm | Kind::Mkv)
    }

    /// The fixed extension of a temporary file for this type. Never taken from the sender's file name.
    pub fn extension(self) -> &'static str {
        match self {
            Kind::Mp3 => "mp3",
            Kind::Wav => "wav",
            Kind::Flac => "flac",
            Kind::Ogg => "ogg",
            Kind::Aac => "aac",
            Kind::M4a => "m4a",
            Kind::Aiff => "aiff",
            Kind::Mp4 => "mp4",
            Kind::Mov => "mov",
            Kind::Webm => "webm",
            Kind::Mkv => "mkv",
            _ => "bin",
        }
    }
}

const PNG_MAGIC: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const EBML_MAGIC: &[u8] = &[0x1A, 0x45, 0xDF, 0xA3];

/// Decides the type of a file from its bytes. `hint` is the file name's extension in lower case, without the dot. It
/// is consulted only for raw MPEG or ADTS audio.
pub fn detect(bytes: &[u8], hint: &str) -> Kind {
    if bytes.starts_with(PNG_MAGIC) {
        return Kind::Png;
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Kind::Jpeg;
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Kind::Gif;
    }
    if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
        return Kind::Ico;
    }
    if bytes.starts_with(b"BM") && bytes.len() >= 14 && bytes[6..10].iter().all(|b| *b == 0) {
        return Kind::Bmp;
    }
    if bytes.starts_with(b"fLaC") {
        return Kind::Flac;
    }
    if bytes.starts_with(b"OggS") {
        return Kind::Ogg;
    }
    if bytes.starts_with(b"ID3") {
        return Kind::Mp3;
    }
    if bytes.starts_with(EBML_MAGIC) {
        let head = &bytes[..bytes.len().min(64)];
        return if head.windows(4).any(|w| w == b"webm") {
            Kind::Webm
        } else {
            Kind::Mkv
        };
    }
    if bytes.len() >= 12 {
        match &bytes[0..4] {
            b"RIFF" => match &bytes[8..12] {
                b"WEBP" => return Kind::WebP,
                b"WAVE" => return Kind::Wav,
                _ => {}
            },
            b"FORM" if &bytes[8..12] == b"AIFF" || &bytes[8..12] == b"AIFC" => return Kind::Aiff,
            _ => {}
        }
        if &bytes[4..8] == b"ftyp" {
            return ftyp_kind(&bytes[8..12]);
        }
    }
    if let Some(kind) = frame_sync_kind(bytes, hint) {
        return kind;
    }
    if is_text(bytes) {
        Kind::Text
    } else {
        Kind::Unknown
    }
}

/// The MP4 family, by its major brand. HEIF and AVIF brands are refused (no decoder here).
fn ftyp_kind(brand: &[u8]) -> Kind {
    match brand {
        b"M4A " | b"M4B " => Kind::M4a,
        b"qt  " => Kind::Mov,
        b"heic" | b"heix" | b"hevc" | b"heim" | b"heis" | b"mif1" | b"msf1" | b"avif" | b"avis" => {
            Kind::Unknown
        }
        _ => Kind::Mp4,
    }
}

/// Raw MPEG layer III (`mp3` hint) and ADTS AAC (`aac` hint). Without the matching hint these are unknown.
fn frame_sync_kind(bytes: &[u8], hint: &str) -> Option<Kind> {
    if bytes.len() < 2 || bytes[0] != 0xFF {
        return None;
    }
    // Eleven sync bits, then layer bits 01 (layer III).
    if (bytes[1] & 0xE6) == 0xE2 && hint == "mp3" {
        return Some(Kind::Mp3);
    }
    // Twelve sync bits, then layer bits 00 (ADTS).
    if (bytes[1] & 0xF6) == 0xF0 && hint == "aac" {
        return Some(Kind::Aac);
    }
    None
}

/// Valid UTF-8 with no NUL and no control characters other than tab, newline, carriage return and form feed.
fn is_text(bytes: &[u8]) -> bool {
    match std::str::from_utf8(bytes) {
        Ok(text) => !text
            .chars()
            .any(|c| c == '\0' || (c.is_control() && !matches!(c, '\t' | '\n' | '\r' | '\u{0C}'))),
        Err(_) => false,
    }
}

/// The extension of a file name in lower case, without the dot ("" when there is none).
pub fn extension_hint(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default()
}

/// The text to show: at most `MAX_TEXT_BYTES`, cut back to a character boundary, with a note when it was cut. None when
/// the bytes are not UTF-8.
pub fn text_preview(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    if text.len() <= MAX_TEXT_BYTES {
        return Some(text.to_owned());
    }
    let mut end = MAX_TEXT_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Some(format!(
        "{}\n\n[Showing the first 1 MB of this file. Save it to see the rest.]",
        &text[..end]
    ))
}

/// Refuses pictures with no pixels or more than `MAX_PIXELS`. Called with the header's size, before any decoding.
pub fn check_pixels(width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("This picture has no pixels to show.".to_owned());
    }
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err("This picture is too large to show (more than 40 megapixels).".to_owned());
    }
    Ok(())
}

/// A temporary file name: the app's `prefix`, the random part, and the fixed extension. The sender's name is never
/// used.
pub fn temp_file_name(prefix: &str, random: &str, ext: &str) -> String {
    format!("{prefix}{random}.{ext}")
}

/// True for a name that starts with the app's exact `prefix`. Start-up cleanup removes only these.
pub fn is_preview_file_name(prefix: &str, name: &str) -> bool {
    name.starts_with(prefix)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0x0D,
    ];
    const HTML: &[u8] = b"<!DOCTYPE html><html><script>alert(1)</script></html>";

    /// An `ftyp` box with the given brand, enough for brand detection.
    fn ftyp(brand: &[u8; 4]) -> Vec<u8> {
        let mut v = vec![0, 0, 0, 0x18];
        v.extend_from_slice(b"ftyp");
        v.extend_from_slice(brand);
        v.extend_from_slice(&[0, 0, 0, 0]);
        v
    }

    #[test]
    fn detects_images_by_magic_bytes() {
        assert_eq!(detect(PNG, ""), Kind::Png);
        assert_eq!(detect(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 0], ""), Kind::Jpeg);
        assert_eq!(detect(b"GIF89a....", ""), Kind::Gif);
        let mut webp = b"RIFF\0\0\0\0WEBP".to_vec();
        webp.extend_from_slice(&[0; 4]);
        assert_eq!(detect(&webp, ""), Kind::WebP);
        let mut bmp = b"BM".to_vec();
        bmp.extend_from_slice(&[0; 16]);
        assert_eq!(detect(&bmp, ""), Kind::Bmp);
        assert_eq!(detect(&[0, 0, 1, 0, 1, 0], ""), Kind::Ico);
    }

    #[test]
    fn html_named_png_is_text_not_an_image() {
        assert_eq!(detect(HTML, "png"), Kind::Text);
        assert_eq!(detect(HTML, "html"), Kind::Text);
    }

    #[test]
    fn png_named_html_is_still_a_png() {
        assert_eq!(detect(PNG, "html"), Kind::Png);
    }

    #[test]
    fn svg_is_text_whatever_its_name() {
        let svg = b"<?xml version=\"1.0\"?><svg xmlns=\"http://www.w3.org/2000/svg\"></svg>";
        assert_eq!(detect(svg, "svg"), Kind::Text);
        assert_eq!(detect(svg, "png"), Kind::Text);
    }

    #[test]
    fn binary_without_magic_is_unknown() {
        assert_eq!(detect(&[0x00, 0x01, 0x02, 0xFE], "txt"), Kind::Unknown);
        assert_eq!(detect(b"abc\x01def", "txt"), Kind::Unknown);
    }

    #[test]
    fn raw_mpeg_audio_needs_the_mp3_hint() {
        let frame = [0xFF, 0xFB, 0x90, 0x64, 0, 0];
        assert_eq!(detect(&frame, "mp3"), Kind::Mp3);
        assert_eq!(detect(&frame, "bin"), Kind::Unknown);
    }

    #[test]
    fn adts_audio_needs_the_aac_hint() {
        let adts = [0xFF, 0xF1, 0x50, 0x80, 0, 0];
        assert_eq!(detect(&adts, "aac"), Kind::Aac);
        assert_eq!(detect(&adts, "mp3"), Kind::Unknown);
    }

    #[test]
    fn mp4_family_is_told_by_its_brand() {
        assert_eq!(detect(&ftyp(b"isom"), ""), Kind::Mp4);
        assert_eq!(detect(&ftyp(b"M4A "), ""), Kind::M4a);
        assert_eq!(detect(&ftyp(b"qt  "), ""), Kind::Mov);
        assert_eq!(detect(&ftyp(b"heic"), ""), Kind::Unknown);
        assert_eq!(detect(&ftyp(b"avif"), ""), Kind::Unknown);
    }

    #[test]
    fn matroska_family_is_told_by_its_doctype() {
        let mut webm = EBML_MAGIC.to_vec();
        webm.extend_from_slice(b"\x42\x82\x84webm");
        assert_eq!(detect(&webm, ""), Kind::Webm);
        assert_eq!(detect(EBML_MAGIC, ""), Kind::Mkv);
    }

    #[test]
    fn text_limit_cuts_at_one_megabyte_with_a_note() {
        let big = "a".repeat(MAX_TEXT_BYTES + 10);
        let shown = text_preview(big.as_bytes()).expect("text");
        assert!(shown.starts_with(&"a".repeat(MAX_TEXT_BYTES)));
        assert!(shown.contains("first 1 MB"));
        assert!(shown.len() < MAX_TEXT_BYTES + 200);
    }

    #[test]
    fn text_limit_keeps_characters_whole() {
        // 'é' is two bytes and straddles the limit, so the cut moves back before it.
        let mut s = "a".repeat(MAX_TEXT_BYTES - 1);
        s.push('é');
        s.push_str("tail");
        let shown = text_preview(s.as_bytes()).expect("text");
        assert!(shown.starts_with(&"a".repeat(MAX_TEXT_BYTES - 1)));
        assert!(!shown.contains('é'));
    }

    #[test]
    fn short_text_is_shown_whole() {
        assert_eq!(text_preview(b"hello").as_deref(), Some("hello"));
        assert_eq!(text_preview(&[0xFF, 0xFE]), None);
    }

    #[test]
    fn pixel_limit_refuses_huge_pictures() {
        assert!(check_pixels(10_000, 10_000).is_err());
        assert!(check_pixels(6_000, 6_000).is_ok());
        assert!(check_pixels(40_000_000, 1).is_ok());
        assert!(check_pixels(40_000_001, 1).is_err());
        assert!(check_pixels(0, 10).is_err());
    }

    #[test]
    fn temp_names_use_the_app_prefix_and_never_the_sender_name() {
        let name = temp_file_name("rimelight-preview-", "0123abcd", "mp4");
        assert_eq!(name, "rimelight-preview-0123abcd.mp4");
        assert!(!name.contains("secret"));
        assert!(is_preview_file_name("rimelight-preview-", &name));
        assert!(!is_preview_file_name(
            "rimelight-preview-",
            "rimelight-personal-storage-0123.mp4"
        ));
        assert!(!is_preview_file_name(
            "rimelight-preview-",
            "x-rimelight-preview-0123.mp4"
        ));
    }

    #[test]
    fn another_app_prefix_does_not_match() {
        let name = temp_file_name("space-preview-", "abc", "webm");
        assert!(is_preview_file_name("space-preview-", &name));
        assert!(!is_preview_file_name("rimelight-preview-", &name));
    }

    #[test]
    fn each_kind_has_a_plain_extension() {
        for kind in [
            Kind::Mp3,
            Kind::M4a,
            Kind::Mp4,
            Kind::Mov,
            Kind::Webm,
            Kind::Mkv,
        ] {
            let ext = kind.extension();
            assert!(!ext.is_empty() && ext.chars().all(|c| c.is_ascii_alphanumeric()));
        }
    }

    #[test]
    fn extension_hint_is_lower_case_and_optional() {
        assert_eq!(extension_hint("Photo.JPG"), "jpg");
        assert_eq!(extension_hint("archive.tar.gz"), "gz");
        assert_eq!(extension_hint("README"), "");
    }
}
