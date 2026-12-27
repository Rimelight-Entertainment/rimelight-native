//! Plain-Rust rules of the Video player: the YouTube video id of a link, the embed link the player opens, and the default
//! thumbnail. The Slint Video draws the trigger and calls back with the embed link. A YouTube stream plays in a web view,
//! so the app opens the link in its own session; this module only parses and builds links.

const EMBED_BASE: &str = "https://www.youtube.com/embed/";
const THUMBNAIL_BASE: &str = "https://i3.ytimg.com/vi/";
const KNOWN_PREFIXES: [&str; 4] = ["www.", "m.", "music.", "gaming."];

/// A YouTube video id: exactly 11 characters of letters, digits, `_` or `-`.
fn valid_id(id: &str) -> Option<String> {
    let ok = id.len() == 11
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    ok.then(|| id.to_string())
}

/// The host without the known subdomain prefixes (`www.youtube.com` becomes `youtube.com`).
fn normalize_host(host: &str) -> &str {
    KNOWN_PREFIXES
        .iter()
        .find_map(|prefix| host.strip_prefix(prefix))
        .unwrap_or(host)
}

/// The value of a query parameter, when the query has it.
fn query_value<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| {
        pair.strip_prefix(key)
            .and_then(|rest| rest.strip_prefix('='))
    })
}

/// The video id of a YouTube link (`youtu.be/ID`, `youtube.com/watch?v=ID`, `/embed/ID`, `/shorts/ID`, `/live/ID`), or a bare
/// id. `None` when the link is not a YouTube link.
pub fn video_id(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if let Some(id) = valid_id(raw) {
        return Some(id);
    }
    let without_scheme = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))
        .unwrap_or(raw);
    let (host_and_path, query) = match without_scheme.split_once('?') {
        Some((head, query)) => (head, query.split('#').next().unwrap_or("")),
        None => (without_scheme.split('#').next().unwrap_or(""), ""),
    };
    let (host, path) = host_and_path.split_once('/').unwrap_or((host_and_path, ""));
    let host = normalize_host(host);
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();

    if host == "youtu.be" {
        return segments.first().and_then(|id| valid_id(id));
    }
    if host.ends_with("youtube.com") {
        if let Some(id) = query_value(query, "v").and_then(valid_id) {
            return Some(id);
        }
        match segments.first().copied() {
            None => None,
            Some("embed" | "shorts" | "live") => segments.get(1).and_then(|id| valid_id(id)),
            Some(_) => segments.last().and_then(|id| valid_id(id)),
        }
    } else {
        None
    }
}

/// The embed link the player opens when the trigger is pressed (autoplay on). `None` when `src` is not a YouTube link.
pub fn embed_url(raw: &str) -> Option<String> {
    video_id(raw).map(|id| format!("{EMBED_BASE}{id}?autoplay=1"))
}

/// The YouTube thumbnail of a link, used when the caller gives no `thumbnail`. `None` when `src` is not a YouTube link.
pub fn thumbnail_url(raw: &str) -> Option<String> {
    video_id(raw).map(|id| format!("{THUMBNAIL_BASE}{id}/hqdefault.jpg"))
}
