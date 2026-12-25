//! What players share on the website: signing in, and the answers to the app's questions. Reading needs no account.
//!
//! Signing in: the app listens on this computer, opens the website in the browser, and the browser brings a one-time code back.
//! The app trades the code for its token, with a secret that never left the app. The token is kept where the system keeps passwords.

use std::collections::BTreeMap;
use std::io::{ErrorKind, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::guides::Block;

/// How long the player has to sign in in the browser.
const PATIENCE: Duration = Duration::from_secs(600);
const LOOK_AGAIN: Duration = Duration::from_millis(50);
/// The most of a browser's request that is read.
const HEAD: usize = 8192;

/// The letters of an address of a shared build. The website makes them (player-builds-logic.ts).
const LETTERS: &str = "23456789bcdfghjkmnpqrstvwxz";

/// Why something didn't work, as the website's own word for it. Ours are `offline`, `unauthorized`, `cancelled` and `failed`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem(pub String);

impl Problem {
    fn new(code: &str) -> Self {
        Self(code.to_owned())
    }

    pub fn is(&self, code: &str) -> bool {
        self.0 == code
    }
}

/// A shared deck or guide, as the website tells it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Build {
    pub address: String,
    /// `deck` or `guide`.
    pub kind: String,
    pub name: String,
    pub hero: Option<String>,
    /// None for a guide.
    pub cards: Option<BTreeMap<String, u32>>,
    /// Only when one deck is asked for.
    #[serde(default)]
    pub notes: Option<String>,
    /// The Tale of a guide.
    pub tale: Option<String>,
    pub summary: Option<String>,
    /// Only when one guide is asked for.
    #[serde(default)]
    pub blocks: Option<Vec<Block>>,
    /// A guide has one, its topic.
    pub tags: Vec<String>,
    pub version: String,
    pub visibility: String,
    /// Goes up when its author changes it.
    pub revision: u32,
    pub featured: bool,
    /// Staff removed it. Only its author still sees it, with the reason.
    pub removed: bool,
    pub removed_reason: Option<String>,
    /// None for a player who left.
    pub author: Option<String>,
    /// The address of the build this one is a copy of.
    pub original: Option<String>,
    pub mine: bool,
    pub votes: u32,
    pub followers: u32,
    /// What the player did with it: `vote`, `follow`.
    pub marks: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Builds {
    pub builds: Vec<Build>,
    pub more: bool,
}

/// What belongs to the signed-in player.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Mine {
    pub builds: Vec<Build>,
    pub following: Vec<Build>,
    pub authors: Vec<Known>,
}

/// An author the player follows or blocked. `mark` says which.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Known {
    pub name: String,
    pub mark: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Author {
    pub name: String,
    pub about: String,
    pub followers: u32,
    pub mark: Option<String>,
    pub mine: bool,
}

/// The signed-in player.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Me {
    /// None until the player picks a public name.
    pub name: Option<String>,
    pub about: String,
    pub blocked: bool,
}

impl Build {
    pub fn is_guide(&self) -> bool {
        self.kind == "guide"
    }
}

/// Which shared builds to list. Empty is any.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Search {
    /// `deck` or `guide`.
    pub kind: String,
    /// The Tale of the guides.
    pub tale: String,
    pub words: String,
    pub hero: String,
    pub tag: String,
    pub author: String,
    /// `new`, `votes` or `followers`.
    pub sort: String,
    pub skip: usize,
}

const GAME: &str = "game/grand-tale";
pub const ME: &str = "player/me";
pub const PROFILE: &str = "player/profile";

/// The path of what belongs to the player.
pub fn mine() -> String {
    format!("{GAME}/mine")
}

/// The path of the shared builds.
pub fn builds() -> String {
    format!("{GAME}/builds")
}

pub fn build(address: &str) -> String {
    format!("{GAME}/builds/{address}")
}

/// The path of a picture in guides, by the hash of its bytes.
pub fn picture(hash: &str) -> String {
    format!("{GAME}/pictures/{hash}")
}

pub fn author(name: &str) -> String {
    format!("{GAME}/authors/{}", encode(name))
}

impl Search {
    pub fn path(&self) -> String {
        let skip = match self.skip {
            0 => String::new(),
            skip => skip.to_string(),
        };
        let parts = [
            ("kind", self.kind.as_str()),
            ("tale", &self.tale),
            ("q", self.words.trim()),
            ("hero", &self.hero),
            ("tag", &self.tag),
            ("author", &self.author),
            ("sort", &self.sort),
            ("skip", &skip),
        ];
        let parts = parts.into_iter().filter(|(_, value)| !value.is_empty());
        let parts = parts.map(|(name, value)| format!("{name}={}", encode(value)));
        format!("{}?{}", builds(), parts.collect::<Vec<_>>().join("&"))
    }
}

/// Text as a part of an address.
fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte));
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// The name of a picture: the hash of its bytes.
pub fn hash_of(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The address of a shared build in what a player pasted: a link such as `https://rimelight.com/en/b/bcdf2345`, or the address alone.
pub fn address_in(text: &str) -> Option<&str> {
    let text = text.trim();
    let end = text.find(['?', '#']).unwrap_or(text.len());
    let text = text[..end].trim_end_matches('/');
    let address = match text.rsplit_once('/') {
        Some((before, address)) => before.ends_with("/b").then_some(address)?,
        None => text,
    };
    let fits = address.len() == 8 && address.chars().all(|c| LETTERS.contains(c));
    fits.then_some(address)
}

/// What goes with a question.
enum Body {
    None,
    Json(String),
    Picture(Vec<u8>),
}

type Ask = Box<dyn Fn(&ehttp::Request) -> Result<(u16, Vec<u8>), String> + Send + Sync>;

/// The website with the player's token. Every question waits for the network, so none is asked on the window's thread.
pub struct Online {
    server: String,
    ask: Ask,
    token: Mutex<Option<String>>,
    /// Where the token is kept. A test has none.
    safe: Option<keyring::Entry>,
}

impl Online {
    pub fn new(server: &str) -> Self {
        let server = server.trim_end_matches('/').to_owned();
        // Each server has its own token.
        let safe = keyring::Entry::new("rimelight-companion", &server).ok();
        let token = safe.as_ref().and_then(|safe| safe.get_password().ok());
        let ask = |request: &ehttp::Request| {
            let answer = ehttp::fetch_blocking(request)?;
            Ok((answer.status, answer.bytes))
        };
        Self {
            server,
            ask: Box::new(ask),
            token: Mutex::new(token),
            safe,
        }
    }

    fn token(&self) -> MutexGuard<'_, Option<String>> {
        self.token.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn signed_in(&self) -> bool {
        self.token().is_some()
    }

    /// The link that opens a shared build on the website.
    pub fn link(&self, address: &str) -> String {
        format!("{}/b/{address}", self.server)
    }

    /// Keeps the token, or forgets it.
    fn keep(&self, token: Option<String>) -> Result<(), String> {
        let kept = match (&self.safe, &token) {
            (None, _) => Ok(()),
            (Some(safe), Some(token)) => safe.set_password(token),
            (Some(safe), None) => match safe.delete_credential() {
                Err(keyring::Error::NoEntry) => Ok(()),
                other => other,
            },
        };
        *self.token() = token;
        kept.map_err(|e| e.to_string())
    }

    /// Asks for something and gives the answer as it came.
    pub fn get(&self, path: &str) -> Result<Vec<u8>, Problem> {
        self.request(ehttp::Method::GET, path, Body::None)
    }

    /// Sends a picture for a guide.
    pub fn send_picture(&self, hash: &str, bytes: Vec<u8>) -> Result<(), Problem> {
        self.request(ehttp::Method::PUT, &picture(hash), Body::Picture(bytes))?;
        Ok(())
    }

    /// Changes something.
    pub fn send(
        &self,
        method: ehttp::Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, Problem> {
        let body = body.map_or(Body::None, |body| Body::Json(body.to_string()));
        read(&self.request(method, path, body)?)
    }

    fn request(&self, method: ehttp::Method, path: &str, body: Body) -> Result<Vec<u8>, Problem> {
        let url = format!("{}/v1/{path}", self.server);
        let mut request = ehttp::Request::new(method, url, &[("Accept", "application/json")]);
        let (kind, body) = match body {
            Body::None => (None, Vec::new()),
            Body::Json(body) => (Some("application/json"), body.into_bytes()),
            Body::Picture(bytes) => (Some("application/octet-stream"), bytes),
        };
        if let Some(kind) = kind {
            request.headers.insert("Content-Type", kind);
            request.body = body;
        }
        let token = self.token().clone();
        if let Some(token) = &token {
            request
                .headers
                .insert("Authorization", format!("Bearer {token}"));
        }
        let (status, bytes) = (self.ask)(&request).map_err(|_| Problem::new("offline"))?;
        if (200..300).contains(&status) {
            return Ok(bytes);
        }
        #[derive(Deserialize)]
        struct Refused {
            error: String,
        }
        let refused = serde_json::from_slice::<Refused>(&bytes);
        let problem = refused.map_or_else(|_| Problem::new("failed"), |r| Problem(r.error));
        // The website doesn't know this token any more. Another one may have come while this was on its way.
        if problem.is("unauthorized") && token.is_some() && *self.token() == token {
            let _ = self.keep(None);
        }
        Err(problem)
    }

    /// Signs in through the browser, which `open` opens. `cancelled` stops the wait.
    pub fn sign_in(
        &self,
        open: impl Fn(&str) -> bool,
        cancelled: &AtomicBool,
    ) -> Result<(), Problem> {
        let failed = |_| Problem::new("failed");
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(failed)?;
        listener.set_nonblocking(true).map_err(failed)?;
        let port = listener.local_addr().map_err(failed)?.port();
        let (verifier, state) = (secret()?, secret()?);
        let url = format!(
            "{}/v1/player/login?redirect_uri={}&code_challenge={}&state={state}",
            self.server,
            encode(&format!("http://127.0.0.1:{port}/callback")),
            challenge(&verifier),
        );
        if !open(&url) {
            return Err(Problem::new("failed"));
        }
        let code = wait(&listener, &state, cancelled)?;
        let body = json!({ "code": code, "code_verifier": verifier });
        let answer = self.send(ehttp::Method::POST, "player/exchange", Some(&body))?;
        let token = answer.get("token").and_then(Value::as_str);
        let token = token.ok_or_else(|| Problem::new("failed"))?;
        // Without a safe place the player is signed in until the app closes.
        let _ = self.keep(Some(token.to_owned()));
        Ok(())
    }

    /// Signs out here and on the website. Without a connection the token there ends by itself.
    pub fn sign_out(&self) {
        let _ = self.send(ehttp::Method::POST, "player/signout", None);
        let _ = self.keep(None);
    }
}

/// Reads an answer.
pub fn read<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, Problem> {
    serde_json::from_slice(bytes).map_err(|_| Problem::new("failed"))
}

/// 32 random bytes as letters.
fn secret() -> Result<String, Problem> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| Problem::new("failed"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// What the website is told of the secret: its SHA-256 (RFC 7636, S256).
fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// Waits for the browser to bring the code.
fn wait(listener: &TcpListener, state: &str, cancelled: &AtomicBool) -> Result<String, Problem> {
    let end = Instant::now() + PATIENCE;
    while Instant::now() < end && !cancelled.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                if let Some(code) = receive(stream, state) {
                    return Ok(code);
                }
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => std::thread::sleep(LOOK_AGAIN),
            Err(_) => return Err(Problem::new("failed")),
        }
    }
    Err(Problem::new("cancelled"))
}

/// The code a request brings. Any other request, such as one without our `state`, is turned away and the wait goes on.
fn receive(mut stream: TcpStream, state: &str) -> Option<String> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut head = Vec::new();
    let mut part = [0_u8; 1024];
    while head.len() < HEAD && !head.windows(4).any(|end| end == b"\r\n\r\n") {
        match stream.read(&mut part) {
            Ok(0) | Err(_) => break,
            Ok(count) => head.extend_from_slice(&part[..count]),
        }
    }
    let head = String::from_utf8_lossy(&head);
    let code = code_in(head.lines().next().unwrap_or_default(), state);
    let (status, text) = match code {
        Some(_) => (
            "200 OK",
            "You are signed in. You can close this page and go back to Rimelight Companion.",
        ),
        None => ("404 Not Found", "There is nothing here."),
    };
    let page = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>Rimelight Companion</title>\
        <body style=\"font:18px system-ui;margin:20vh auto;max-width:30em;text-align:center\">{text}"
    );
    let answer = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
        page.len()
    );
    let _ = stream.write_all(answer.as_bytes());
    code
}

/// The code in the first line of a request, when it has our `state`. Both are letters that need no decoding.
fn code_in(line: &str, state: &str) -> Option<String> {
    let query = line
        .strip_prefix("GET /callback?")?
        .split_whitespace()
        .next()?;
    let value = |name: &str| {
        let mut parts = query.split('&').filter_map(|part| part.split_once('='));
        parts.find(|(key, _)| *key == name).map(|(_, value)| value)
    };
    (value("state")? == state).then_some(())?;
    Some(value("code")?.to_owned()).filter(|code| !code.is_empty())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    /// A website that gives these answers, one after another, and writes down what it was asked.
    fn website(answers: &[(u16, &str)]) -> (Online, Arc<Mutex<Vec<String>>>) {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let answers = answers.iter().rev();
        let answers = answers.map(|(status, body)| (*status, body.as_bytes().to_vec()));
        let answers = Mutex::new(answers.collect::<Vec<_>>());
        let log = asked.clone();
        let ask = move |request: &ehttp::Request| {
            let line = format!(
                "{} {} {} {}",
                request.method.as_str(),
                request.url,
                request.headers.get("Authorization").unwrap_or("-"),
                String::from_utf8_lossy(&request.body)
            );
            log.lock().expect("the log").push(line);
            let next = answers.lock().expect("the answers").pop();
            next.ok_or_else(|| "no connection".to_owned())
        };
        let online = Online {
            server: "http://site".to_owned(),
            ask: Box::new(ask),
            token: Mutex::new(None),
            safe: None,
        };
        (online, asked)
    }

    #[test]
    fn the_challenge_is_the_one_of_the_standard() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            challenge(verifier),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let made = secret().expect("a secret");
        assert_eq!(made.len(), 43);
        assert_ne!(made, secret().expect("another"));
    }

    #[test]
    fn signing_in_takes_only_our_own_code() {
        let (online, asked) = website(&[(200, r#"{"token":"t1"}"#), (200, "{}")]);
        let browser = |url: &str| {
            let value = |name: &str| {
                let at = url.find(name).expect("a part") + name.len();
                url[at..].split('&').next().expect("a value").to_owned()
            };
            let port = value("redirect_uri=http%3A%2F%2F127.0.0.1%3A");
            let port: u16 = port.split('%').next().expect("a port").parse().expect("it");
            let state = value("state=");
            std::thread::spawn(move || {
                let visit = |path: String| {
                    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("the app");
                    let request = format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n");
                    stream.write_all(request.as_bytes()).expect("sent");
                    let mut answer = String::new();
                    let _ = stream.read_to_string(&mut answer);
                    answer
                };
                assert!(visit("/favicon.ico".to_owned()).starts_with("HTTP/1.1 404"));
                let other = visit("/callback?code=bad&state=other".to_owned());
                assert!(other.starts_with("HTTP/1.1 404"));
                let ours = visit(format!("/callback?code=good&state={state}"));
                assert!(ours.starts_with("HTTP/1.1 200"));
            });
            true
        };
        let go = AtomicBool::new(false);
        assert_eq!(online.sign_in(browser, &go), Ok(()));
        assert!(online.signed_in());
        assert!(asked.lock().expect("the log")[0].contains(r#""code":"good""#));
        online.sign_out();
        assert!(!online.signed_in());
        let log = asked.lock().expect("the log");
        assert!(log[1].starts_with("POST http://site/v1/player/signout Bearer t1"));
    }

    #[test]
    fn a_wait_can_be_stopped() {
        let (online, _) = website(&[]);
        let stop = AtomicBool::new(true);
        let gave = online.sign_in(|_| true, &stop);
        assert_eq!(gave, Err(Problem::new("cancelled")));
    }

    #[test]
    fn a_refusal_keeps_its_word_and_an_old_token_is_forgotten() {
        let (online, _) = website(&[
            (409, r#"{"error":"no_name"}"#),
            (500, "oops"),
            (401, r#"{"error":"unauthorized"}"#),
        ]);
        *online.token() = Some("old".to_owned());
        let ask = || online.get(ME).expect_err("a refusal").0;
        assert_eq!(
            [ask(), ask(), ask(), ask()],
            ["no_name", "failed", "unauthorized", "offline"]
        );
        assert!(!online.signed_in());
    }

    #[test]
    fn a_pasted_link_has_an_address() {
        for text in [
            "https://rimelight.com/b/bcdf2345",
            " https://rimelight.com/pt-BR/b/bcdf2345/?x=1#top\n",
            "bcdf2345",
        ] {
            assert_eq!(address_in(text), Some("bcdf2345"), "{text}");
        }
        for text in [
            "",
            "TC1-AAAA",
            "https://rimelight.com/x/bcdf2345",
            "bcdf234a",
            "é",
        ] {
            assert_eq!(address_in(text), None, "{text}");
        }
    }

    #[test]
    fn a_search_becomes_a_path() {
        let search = Search {
            kind: "deck".to_owned(),
            words: " fast & furry ".to_owned(),
            sort: "votes".to_owned(),
            skip: 30,
            ..Search::default()
        };
        let path = "game/grand-tale/builds?kind=deck&q=fast%20%26%20furry&sort=votes&skip=30";
        assert_eq!(search.path(), path);
        assert_eq!(author("João B"), "game/grand-tale/authors/Jo%C3%A3o%20B");
    }
}
