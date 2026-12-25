//! What is kept on this computer: the last content the app downloaded, so it opens and searches without a connection, and the
//! player's settings.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::notes::{Notes, Release};
use crate::pack::Library;

/// Where the game's content is served.
pub const SERVER: &str = "https://rimelight.com";
/// Another server, for development: `http://localhost:4330`.
pub const SERVER_ENV: &str = "RIMELIGHT_COMPANION_SERVER";

/// The most releases whose notes are kept.
const RELEASES: usize = 40;

/// An answer of the server.
pub struct Answer {
    pub status: u16,
    pub etag: Option<String>,
    /// `X-Game-Version`: the release a pack is of.
    pub version: Option<String>,
    pub bytes: Vec<u8>,
}

/// Asks the server for an address. The second part is the ETag of the copy there is already.
type Ask = Box<dyn Fn(&str, Option<&str>) -> Result<Answer, String> + Send + Sync>;

/// The game's content with its patch notes, newest first.
pub struct Content {
    pub library: Library,
    pub notes: Vec<Notes>,
}

/// What a look at the server gave.
pub enum Update {
    New(Box<Content>),
    /// This computer has the newest content.
    Same,
    /// The database isn't open to the public.
    Closed,
    /// For the log. The kept copy stays.
    Failed(String),
}

/// What is written beside the pack.
#[derive(Default, Serialize, Deserialize)]
struct State {
    version: String,
    etag: String,
    releases: Vec<Release>,
}

/// The content of one server on this computer.
pub struct Store {
    folder: PathBuf,
    ask: Ask,
}

impl Store {
    /// `folder` is the app's folder for data.
    pub fn new(folder: &Path, server: &str) -> Self {
        let base = format!("{}/v1/game/grand-tale", server.trim_end_matches('/'));
        let ask = move |path: &str, etag: Option<&str>| fetch(&format!("{base}/{path}"), etag);
        // Another server's content has its own folder, so a test never shows up in the real app.
        let name = match server == SERVER {
            true => "content".to_owned(),
            false => format!(
                "content-{}",
                server.replace(|c: char| !c.is_alphanumeric(), "-")
            ),
        };
        Self {
            folder: folder.join(name),
            ask: Box::new(ask),
        }
    }

    /// The content this computer has, if any.
    pub fn load(&self) -> Option<Content> {
        let state: State = read_json(&self.folder.join("state.json"))?;
        let pack = fs::read(self.folder.join("pack.json")).ok()?;
        let library = Library::read(&pack, &state.version).ok()?;
        let releases = state.releases.iter();
        let notes = releases
            .filter_map(|r| Notes::read(&fs::read(self.notes_path(&r.version)?).ok()?).ok());
        Some(Content {
            library,
            notes: notes.collect(),
        })
    }

    /// Looks for newer content, and keeps it. This waits for the network, so it never runs on the window's thread.
    pub fn refresh(&self) -> Update {
        self.look().unwrap_or_else(Update::Failed)
    }

    fn look(&self) -> Result<Update, String> {
        let had: State = read_json(&self.folder.join("state.json")).unwrap_or_default();
        let known = self.load().is_some();
        let etag = Some(had.etag.as_str()).filter(|etag| known && !etag.is_empty());
        let pack = (self.ask)("pack", etag)?;
        match pack.status {
            200 => {}
            304 => return Ok(Update::Same),
            404 => return Ok(Update::Closed),
            other => return Err(format!("the pack answered {other}")),
        }
        let version = pack.version.filter(|v| is_name(v));
        let version = version.ok_or("the pack has no version")?;
        let library = Library::read(&pack.bytes, &version)?;

        #[derive(Deserialize)]
        struct Releases {
            releases: Vec<Release>,
        }
        let list = self.wanted("releases")?;
        let list: Releases = serde_json::from_slice(&list).map_err(|e| format!("releases: {e}"))?;
        let mut releases = list.releases;
        releases.truncate(RELEASES);
        fs::create_dir_all(self.folder.join("notes")).map_err(|e| e.to_string())?;
        let mut notes = Vec::new();
        for release in &releases {
            let path = self.notes_path(&release.version);
            let path = path.ok_or("a release has a strange version")?;
            // Notes don't change once a release is out.
            let kept = fs::read(&path)
                .ok()
                .filter(|_| had.releases.contains(release));
            let kept = kept.and_then(|bytes| Notes::read(&bytes).ok());
            notes.push(match kept {
                Some(notes) => notes,
                None => {
                    let bytes = self.wanted(&format!("releases/{}", release.version))?;
                    let read = Notes::read(&bytes)?;
                    write(&path, &bytes)?;
                    read
                }
            });
        }
        write(&self.folder.join("pack.json"), &pack.bytes)?;
        let state = State {
            version,
            etag: pack.etag.unwrap_or_default(),
            releases,
        };
        write_json(&self.folder.join("state.json"), &state)?;
        Ok(Update::New(Box::new(Content { library, notes })))
    }

    /// The file of a picture, downloaded the first time. The picture is named by its hash, so it never changes.
    pub fn picture(&self, hash: &str) -> Result<Vec<u8>, String> {
        if !is_name(hash) {
            return Err("a strange picture name".to_owned());
        }
        let path = self.folder.join("images").join(hash);
        if let Ok(bytes) = fs::read(&path) {
            return Ok(bytes);
        }
        let bytes = self.wanted(&format!("images/{hash}"))?;
        fs::create_dir_all(self.folder.join("images")).map_err(|e| e.to_string())?;
        write(&path, &bytes)?;
        Ok(bytes)
    }

    fn wanted(&self, path: &str) -> Result<Vec<u8>, String> {
        let answer = (self.ask)(path, None)?;
        match answer.status {
            200 => Ok(answer.bytes),
            other => Err(format!("{path} answered {other}")),
        }
    }

    fn notes_path(&self, version: &str) -> Option<PathBuf> {
        let path = || self.folder.join("notes").join(format!("{version}.json"));
        is_name(version).then(path)
    }
}

/// Whether a version or hash from the server is safe as the name of a file.
fn is_name(name: &str) -> bool {
    let fits = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '-';
    !name.is_empty() && name.len() <= 80 && name.chars().all(fits) && !name.starts_with('.')
}

fn fetch(url: &str, etag: Option<&str>) -> Result<Answer, String> {
    let mut request = ehttp::Request::get(url);
    if let Some(etag) = etag {
        request.headers.insert("If-None-Match", etag);
    }
    let answer = ehttp::fetch_blocking(&request)?;
    let header = |name: &str| answer.headers.get(name).map(str::to_owned);
    Ok(Answer {
        status: answer.status,
        etag: header("etag"),
        version: header("x-game-version"),
        bytes: answer.bytes,
    })
}

/// The player's settings, on this computer only.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// `system`, `light` or `dark`.
    pub theme: String,
    /// `en` or `pt`.
    pub language: String,
    /// Per cent.
    pub zoom: f32,
    /// Whether Windows shows what is new, besides the bell.
    pub notices: bool,
    /// Whether the quick lookup opens over the game.
    pub lookup: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "system".to_owned(),
            language: "en".to_owned(),
            zoom: 100.0,
            notices: true,
            lookup: true,
        }
    }
}

impl Settings {
    /// The saved settings, or the first ones when there are none or the file is broken.
    pub fn load(folder: &Path) -> Self {
        read_json(&folder.join("settings.json")).unwrap_or_default()
    }

    pub fn save(&self, folder: &Path) -> Result<(), String> {
        fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        write_json(&folder.join("settings.json"), self)
    }
}

pub(crate) fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

pub(crate) fn write_json(path: &Path, value: &impl Serialize) -> Result<(), String> {
    write(path, &serde_json::to_vec(value).map_err(|e| e.to_string())?)
}

/// Writes beside the file and then takes its place, so a crash never leaves half a file.
fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let beside = path.with_extension("new");
    fs::write(&beside, bytes)
        .and_then(|()| fs::rename(&beside, path))
        .map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::Language;
    use crate::notes::tests::NOTES;
    use crate::pack::tests::pack;

    /// A folder that is gone when the test ends.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("companion-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A store whose server answers with `status` for the pack, and the log of what was asked.
    fn store(folder: &Folder, status: u16) -> (Store, Arc<Mutex<Vec<String>>>) {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        let ask = move |path: &str, etag: Option<&str>| {
            log.lock().unwrap().push(path.to_owned());
            let (status, bytes) = match path {
                "pack" if etag == Some("one") => (304, Vec::new()),
                "pack" => (status, pack()),
                "releases" => {
                    let release = r#"{"releases":[{"version":"1.2.0","date":"2026-12-24","first":false,"text":{}}]}"#;
                    (200, release.as_bytes().to_vec())
                }
                "releases/1.2.0" => (200, NOTES.as_bytes().to_vec()),
                "images/abc" => (200, vec![1, 2, 3]),
                _ => (404, Vec::new()),
            };
            Ok(Answer {
                status,
                etag: Some("one".to_owned()),
                version: Some("1.2.0".to_owned()),
                bytes,
            })
        };
        let store = Store {
            folder: folder.0.clone(),
            ask: Box::new(ask),
        };
        (store, asked)
    }

    #[test]
    fn content_is_downloaded_once_and_read_without_a_connection() {
        let folder = Folder::new("content");
        let (first, _) = store(&folder, 200);
        assert!(first.load().is_none());
        let Update::New(content) = first.refresh() else {
            panic!("the content is new");
        };
        assert_eq!(content.library.version, "1.2.0");
        assert!(matches!(first.refresh(), Update::Same));

        let (offline, asked) = store(&folder, 500);
        let kept = offline.load().expect("the kept content");
        assert_eq!(kept.notes.len(), 1);
        assert!(
            kept.library
                .page(Language::English, "items/apple")
                .is_some()
        );
        assert!(asked.lock().unwrap().is_empty());
    }

    #[test]
    fn a_closed_or_broken_server_says_so() {
        let folder = Folder::new("closed");
        assert!(matches!(store(&folder, 404).0.refresh(), Update::Closed));
        assert!(matches!(store(&folder, 500).0.refresh(), Update::Failed(_)));
        assert!(store(&folder, 500).0.load().is_none());
    }

    #[test]
    fn a_picture_is_downloaded_once() {
        let folder = Folder::new("picture");
        let (store, asked) = store(&folder, 200);
        assert_eq!(store.picture("abc"), Ok(vec![1, 2, 3]));
        assert_eq!(store.picture("abc"), Ok(vec![1, 2, 3]));
        assert_eq!(asked.lock().unwrap().len(), 1);
        assert!(store.picture("../abc").is_err() && store.picture("none").is_err());
    }

    #[test]
    fn settings_are_kept_and_broken_ones_start_over() {
        let folder = Folder::new("settings");
        assert_eq!(Settings::load(&folder.0), Settings::default());
        let dark = Settings {
            theme: "dark".to_owned(),
            ..Settings::default()
        };
        dark.save(&folder.0).expect("saved");
        assert_eq!(Settings::load(&folder.0), dark);
        fs::write(folder.0.join("settings.json"), "{").expect("written");
        assert_eq!(Settings::load(&folder.0), Settings::default());
    }
}
