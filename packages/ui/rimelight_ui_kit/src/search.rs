//! Search results over HTTP: the native half of the web `Search` `endpoint`.
//!
//! The web fetches `endpoint?q=<query>` after a 200 ms debounce and shows the answer, a JSON array of
//! `{ title, url, sourceType, snippet }` items. [`Search`] does the same on native: each [`Search::query`] waits out the
//! debounce, drops itself when a newer query arrived meanwhile, fetches, and hands the hits to the caller's closure on a
//! worker thread. The caller turns the hits into the `SearchResult` model of the Slint `Search` component, on the UI
//! thread (`slint::invoke_from_event_loop`).
//!
//! A host that sets the Slint `results` itself does not need this module: the component never fetches.
//!
//! `Search` blocks a worker thread, so a wasm build has the parsing and URL rules only.

#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Arc, OnceLock};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

#[cfg(not(target_arch = "wasm32"))]
/// The wait after the last keystroke before the query is sent, as on the web.
pub const DEBOUNCE: Duration = Duration::from_millis(200);

/// One result, in the fields of the Slint `SearchResult` struct. `source_type` is the endpoint's source badge; the Slint
/// component has no field for it, so the app may show it in the description or drop it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SearchHit {
    pub label: String,
    pub description: String,
    pub href: String,
    pub icon: String,
    pub source_type: String,
}

#[derive(serde::Deserialize)]
struct WireItem {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default, rename = "sourceType")]
    source_type: Option<String>,
    #[serde(default)]
    snippet: Option<String>,
}

/// The hits of an endpoint answer. A body that is not a JSON array of items gives no hits, as the web treats it.
pub fn parse_hits(body: &str) -> Vec<SearchHit> {
    let items: Vec<WireItem> = serde_json::from_str(body).unwrap_or_default();
    items
        .into_iter()
        .map(|item| SearchHit {
            label: item.title.unwrap_or_default(),
            description: item.snippet.unwrap_or_default(),
            href: item.url.unwrap_or_default(),
            icon: String::new(),
            source_type: item.source_type.unwrap_or_default(),
        })
        .collect()
}

/// `endpoint` with `?q=` and the query percent-encoded. The query is trimmed, as on the web.
pub fn query_url(endpoint: &str, query: &str) -> String {
    let mut out = String::with_capacity(endpoint.len() + query.len() + 4);
    out.push_str(endpoint);
    out.push_str(if endpoint.contains('?') { "&q=" } else { "?q=" });
    for byte in query.trim().bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(not(target_arch = "wasm32"))]
fn client() -> &'static reqwest::blocking::Client {
    static CLIENT: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| reqwest::blocking::Client::new())
    })
}

#[cfg(not(target_arch = "wasm32"))]
/// Fetches the hits of one URL. A failed request gives no hits and is logged, as the web logs its failure.
fn fetch(url: &str) -> Vec<SearchHit> {
    let response = client().get(url).send();
    match response {
        Ok(res) if res.status().is_success() => match res.text() {
            Ok(body) => parse_hits(&body),
            Err(err) => {
                eprintln!("[Search] reading the answer failed: {err}");
                Vec::new()
            }
        },
        Ok(res) => {
            eprintln!("[Search] query failed: HTTP status {}", res.status());
            Vec::new()
        }
        Err(err) => {
            eprintln!("[Search] query failed: {err}");
            Vec::new()
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// Debounced, latest-wins search against one endpoint. Keep one per search field.
#[derive(Debug, Clone)]
pub struct Search {
    endpoint: String,
    generation: Arc<AtomicU64>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Search {
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            generation: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Searches for `query`. An empty query clears at once with no hits, without a request. Otherwise the query is sent
    /// after [`DEBOUNCE`] unless a newer query came first; `on_hits` then runs on a worker thread with the hits, and is
    /// not called for a query a newer one has replaced.
    pub fn query(&self, query: &str, on_hits: impl FnOnce(Vec<SearchHit>) + Send + 'static) {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        if query.trim().is_empty() {
            on_hits(Vec::new());
            return;
        }
        let url = query_url(&self.endpoint, query);
        let latest = Arc::clone(&self.generation);
        std::thread::spawn(move || {
            std::thread::sleep(DEBOUNCE);
            if latest.load(Ordering::SeqCst) != generation {
                return;
            }
            let hits = fetch(&url);
            if latest.load(Ordering::SeqCst) == generation {
                on_hits(hits);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_url_encodes_and_trims() {
        assert_eq!(
            query_url("/api/search", "  a b&c "),
            "/api/search?q=a%20b%26c"
        );
        assert_eq!(
            query_url("https://x.test/s?lang=en", "é"),
            "https://x.test/s?lang=en&q=%C3%A9"
        );
    }

    #[test]
    fn parse_hits_maps_the_endpoint_shape() {
        let hits = parse_hits(r#"[{"title":"T","url":"/t","sourceType":"post","snippet":"S"},{}]"#);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].label, "T");
        assert_eq!(hits[0].href, "/t");
        assert_eq!(hits[0].source_type, "post");
        assert_eq!(hits[0].description, "S");
        assert_eq!(hits[1], SearchHit::default());
        assert!(parse_hits("{}").is_empty());
    }
}
