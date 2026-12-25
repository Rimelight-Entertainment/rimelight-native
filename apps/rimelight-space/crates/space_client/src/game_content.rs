//! Typed client for the game content API (`/v1/game-content/:title`): the types a game's content has, and its records with
//! their drafts. The website's `apps/rimelight.com/src/space/game-content.ts` has the routes.

use game_content::{
    Notes, Packed, Record, Release, ReleaseList, ReleasePage, Stage, StageError, StagePage,
    TypeDef, canonical,
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

use crate::api::{ApiClient, Method, RawBody, encode_query_value, parse};
use crate::content::ContentLiveTicket;
use crate::error::ClientError;

/// The one game whose content is edited in Space so far.
const BASE: &str = "/game-content/grand-tale";

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct GameTypes {
    pub types: Vec<TypeDef>,
    /// Whether the person may create and change records.
    #[serde(rename = "canEdit")]
    pub can_edit: bool,
    /// The roles that content can be limited to.
    pub roles: Vec<String>,
}

/// The running game servers of a game, and the newest builds that may play on live.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct GameServers {
    /// Whether the person may tell a server to finish.
    pub can_finish: bool,
    pub servers: Vec<GameServer>,
    pub builds: Vec<GameBuild>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct GameServer {
    pub id: String,
    /// `live` or `test`.
    pub environment: String,
    /// `live`, `hotfix` or `next`.
    pub channel: String,
    /// The name of its credential.
    pub label: String,
    /// The release its build was made with.
    pub build: String,
    /// The release it plays.
    pub release: String,
    pub players: u32,
    /// It couldn't reach the API when it started, so it plays the release of its build.
    pub fallback: bool,
    /// It lets nobody else in, and stops soon.
    pub finishing: bool,
    /// When it was told to stop at the latest, in milliseconds since 1970.
    pub finish_by: Option<i64>,
    /// It hasn't reported for a few minutes.
    pub silent: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct GameBuild {
    pub release: String,
    pub created_at: String,
    pub created_by: Option<String>,
}

/// What game servers can't send any more: anything under one release, or anything that names one record.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct GameBlock {
    pub id: i64,
    /// The version of the blocked release. None when a record is blocked.
    pub release: Option<String>,
    /// The key of the blocked record.
    pub record: Option<String>,
    pub reason: String,
    pub created_at: String,
    pub created_by: Option<String>,
}

/// A record and its draft, as the server lists it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct GameRecord {
    pub id: Uuid,
    #[serde(rename = "type", default)]
    pub type_id: Uuid,
    pub key: String,
    #[serde(default)]
    pub code: Option<u32>,
    /// Counts the saves. A save sends the one it was based on, and is refused if someone else saved since.
    pub revision: i64,
    /// The contents, as the exact text that was saved. None until the first save.
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub ready: bool,
    /// The person said that it needs a new build of the game.
    #[serde(default)]
    pub needs_build: bool,
    /// Whether players have a version of it.
    #[serde(default)]
    pub live: bool,
    /// Whether it has changes that aren't live.
    #[serde(default)]
    pub draft: bool,
    /// Live changed since the draft was started.
    #[serde(default)]
    pub moved: bool,
    /// Who saved it last, by name.
    #[serde(default)]
    pub updated_by: Option<String>,
    /// The fields and list items the person can't see. They aren't in the contents.
    #[serde(default)]
    pub hidden: BTreeSet<Uuid>,
}

impl GameRecord {
    /// The contents, or an empty record before the first save. None when they can't be read.
    pub fn record(&self) -> Option<Record> {
        match &self.body {
            Some(body) => serde_json::from_str(body).ok(),
            None => Some(Record {
                id: self.id,
                type_id: self.type_id,
                key: self.key.clone(),
                code: self.code,
                retired: false,
                used_by_code: false,
                mark: None,
                values: Default::default(),
                marks: Default::default(),
                roles: Default::default(),
                limits: Default::default(),
            }),
        }
    }
}

/// A version in which a record changed, or an earlier text of a page.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct GameVersion {
    /// Empty for a page's text that was never released.
    pub version: String,
    pub live_at: String,
    pub made_by: Option<String>,
    /// The record's contents in it.
    pub body: String,
}

/// What a player says about a page of the wiki.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct GameSuggestion {
    pub id: String,
    /// The key of the record the page is about, and its name on the wiki.
    pub key: String,
    pub name: String,
    /// The version and language of the page they read, the part of it they mean and what that said.
    pub version: String,
    pub language: String,
    pub part: Option<String>,
    pub seen: Option<String>,
    pub text: String,
    /// `new`, `in_review`, `accepted`, `declined` or `released`.
    pub status: String,
    /// Why it was declined. The player reads it.
    pub reason: Option<String>,
    pub released_in: Option<String>,
    pub created_at: String,
    /// The key of the record whose draft has the fix.
    pub draft: Option<String>,
    pub player: Option<String>,
    pub decided_by: Option<String>,
}

/// The suggestions of one status, oldest first.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct GameSuggestions {
    pub can_decide: bool,
    /// How many there are, by status.
    pub counts: BTreeMap<String, u32>,
    pub suggestions: Vec<GameSuggestion>,
    /// How many to skip for the next page, when there are more.
    next: Option<usize>,
}

/// A deck or guide that a player shared from Rimelight Companion, as the moderators see it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SharedDeck {
    /// The code in its link.
    pub address: String,
    /// `deck` or `guide`.
    pub kind: String,
    pub name: String,
    /// The notes of a deck, or the whole guide as plain text.
    pub notes: String,
    /// The pictures in a guide, by the hash of their bytes.
    pub pictures: Vec<String>,
    pub version: String,
    /// `everyone`, `link` or `me`.
    pub visibility: String,
    pub updated_at: String,
    pub featured: bool,
    /// Why staff removed it. None while it isn't removed.
    pub removed_reason: Option<String>,
    /// None for a player who left.
    pub author: Option<String>,
    /// What the author says about themselves.
    pub about: String,
    /// The author can't share any more.
    pub blocked: bool,
    /// The reports that nobody has decided.
    pub reports: Vec<DeckReport>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct DeckReport {
    /// `offensive`, `spam`, `personal`, `illegal` or `other`.
    pub kind: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct SharedDecks {
    /// How many decks have reports that nobody has decided.
    pub reported: u32,
    pub builds: Vec<SharedDeck>,
}

#[derive(Deserialize)]
struct Page {
    records: Vec<GameRecord>,
    /// The key to continue after, when there are more.
    next: Option<String>,
}

impl ApiClient {
    pub async fn game_types(&self, token: &str) -> Result<GameTypes, ClientError> {
        let path = format!("{BASE}/types");
        let reply = self.send(Method::Get, &path, Some(token), None).await?;
        parse(&reply.body)
    }

    /// Every record, by key.
    pub async fn game_records(&self, token: &str) -> Result<Vec<GameRecord>, ClientError> {
        let mut all = Vec::new();
        let mut after = String::new();
        loop {
            let path = format!("{BASE}/records?after={}", encode_query_value(&after));
            let reply = self.send(Method::Get, &path, Some(token), None).await?;
            let page: Page = parse(&reply.body)?;
            all.extend(page.records);
            match page.next {
                Some(key) => after = key,
                None => return Ok(all),
            }
        }
    }

    /// The versions in which a record changed, newest first.
    pub async fn game_history(
        &self,
        token: &str,
        id: Uuid,
    ) -> Result<Vec<GameVersion>, ClientError> {
        #[derive(Deserialize)]
        struct History {
            versions: Vec<GameVersion>,
        }
        let path = format!("/records/{id}/history");
        let history: History = self.game_page(token, &path, None).await?;
        Ok(history.versions)
    }

    /// Creates a record with an empty draft. The server gives it its id and player code.
    pub async fn create_game_record(
        &self,
        token: &str,
        type_id: Uuid,
        key: &str,
    ) -> Result<GameRecord, ClientError> {
        let body = json!({ "type": type_id, "key": key }).to_string();
        let path = format!("{BASE}/records");
        let reply = self
            .send(Method::Post, &path, Some(token), Some(body))
            .await?;
        let mut made: GameRecord = parse(&reply.body)?;
        made.type_id = type_id;
        Ok(made)
    }

    /// Saves a record's draft over the save numbered `revision`. Returns the new save's number.
    pub async fn save_game_record(
        &self,
        token: &str,
        record: &Record,
        revision: i64,
        (ready, needs_build): (bool, bool),
    ) -> Result<i64, ClientError> {
        let text = record
            .canonical()
            .map_err(|e| ClientError::Protocol(e.to_string()))?;
        let hash = canonical::sha256(text.as_bytes());
        let body =
            json!({ "revision": revision, "hash": hash, "body": text, "ready": ready, "needs_build": needs_build })
                .to_string();
        let path = format!("{BASE}/records/{}/draft", record.id);
        let reply = self
            .send(Method::Put, &path, Some(token), Some(body))
            .await?;
        let saved: Value = parse(&reply.body)?;
        Ok(saved["revision"].as_i64().unwrap_or(revision + 1))
    }

    /// Discards a record's draft, so its live version counts again. A record that was never live is gone.
    pub async fn discard_game_draft(
        &self,
        token: &str,
        id: Uuid,
        revision: i64,
    ) -> Result<(), ClientError> {
        let path = format!("{BASE}/records/{id}/draft?revision={revision}");
        self.send(Method::Delete, &path, Some(token), None).await?;
        Ok(())
    }

    /// A single-use ticket for the room where a page's text is written. Refused when parts of the page are hidden from the person.
    pub async fn game_page_live_ticket(
        &self,
        token: &str,
        id: Uuid,
    ) -> Result<ContentLiveTicket, ClientError> {
        let path = format!("{BASE}/records/{id}/live-ticket");
        let reply = self.send(Method::Post, &path, Some(token), None).await?;
        parse(&reply.body)
    }

    /// Stores a PNG, JPEG or WebP image with the content. Returns its hash, which is what a record holds.
    pub async fn upload_game_image(
        &self,
        token: &str,
        bytes: Vec<u8>,
    ) -> Result<String, ClientError> {
        let hash = canonical::sha256(&bytes);
        let raw = RawBody {
            content_type: "application/octet-stream".into(),
            bytes,
            file_name: None,
        };
        let path = format!("{BASE}/images/{hash}");
        self.send_raw(Method::Put, &path, Some(token), raw).await?;
        Ok(hash)
    }

    /// The bytes of an image of the content.
    pub async fn game_image(&self, token: &str, hash: &str) -> Result<Vec<u8>, ClientError> {
        let path = format!("{BASE}/images/{}", encode_query_value(hash));
        Ok(self
            .send(Method::Get, &path, Some(token), None)
            .await?
            .bytes)
    }

    async fn game_page<T: DeserializeOwned>(
        &self,
        token: &str,
        path: &str,
        after: Option<Uuid>,
    ) -> Result<T, ClientError> {
        let after = after.map(|id| format!("?after={id}")).unwrap_or_default();
        let path = format!("{BASE}{path}{after}");
        parse(&self.send(Method::Get, &path, Some(token), None).await?.body)
    }

    /// What is live, and every draft on top of it.
    pub async fn game_stage(&self, token: &str) -> Result<Stage, ClientError> {
        let (mut stage, mut after) = (Stage::default(), None);
        loop {
            let page: StagePage = self.game_page(token, "/contents", after).await?;
            after = page.next;
            stage.add(page).map_err(damaged)?;
            if after.is_none() {
                return Ok(stage);
            }
        }
    }

    pub async fn game_releases(&self, token: &str) -> Result<ReleaseList, ClientError> {
        self.game_page(token, "/releases", None).await
    }

    pub async fn game_servers(&self, token: &str) -> Result<GameServers, ClientError> {
        self.game_page(token, "/servers", None).await
    }

    /// Tells a running server to let nobody else in, and to stop when it is empty or the time is up.
    pub async fn finish_game_server(
        &self,
        token: &str,
        id: &str,
        minutes: u32,
    ) -> Result<(), ClientError> {
        let path = format!("{BASE}/servers/{}/finish", encode_query_value(id));
        let body = json!({ "minutes": minutes }).to_string();
        self.send(Method::Post, &path, Some(token), Some(body))
            .await?;
        Ok(())
    }

    /// The blocks that still hold, newest first.
    pub async fn game_blocks(&self, token: &str) -> Result<Vec<GameBlock>, ClientError> {
        #[derive(Deserialize)]
        struct Blocks {
            blocks: Vec<GameBlock>,
        }
        let all: Blocks = self.game_page(token, "/blocks", None).await?;
        Ok(all.blocks)
    }

    /// Sends one of the emergency steps: `maintenance`, one of its steps, `blocks` or the end of a block.
    pub async fn game_emergency(
        &self,
        token: &str,
        path: &str,
        body: Value,
    ) -> Result<(), ClientError> {
        let path = format!("{BASE}/{path}");
        self.send(Method::Post, &path, Some(token), Some(body.to_string()))
            .await?;
        Ok(())
    }

    /// Everything in one release or candidate.
    pub async fn game_release(&self, token: &str, id: i64) -> Result<Release, ClientError> {
        let (mut release, mut after) = (Release::default(), None);
        let path = format!("/releases/{id}/contents");
        loop {
            let page: ReleasePage = self.game_page(token, &path, after).await?;
            after = page.next;
            release.add(page).map_err(damaged)?;
            if after.is_none() {
                return Ok(release);
            }
        }
    }

    async fn submit_build(
        &self,
        token: &str,
        path: &str,
        packs: &[Packed],
        request: &Value,
    ) -> Result<Value, ClientError> {
        for pack in packs {
            let path = format!("{BASE}/packs/{}", pack.hash);
            self.send(Method::Put, &path, Some(token), Some(pack.text.clone()))
                .await?;
        }
        let path = format!("{BASE}{path}");
        let reply = self
            .send(Method::Post, &path, Some(token), Some(request.to_string()))
            .await?;
        parse(&reply.body)
    }

    /// Puts a build of the drafts in the dev channel. Returns its name.
    pub async fn submit_game_dev(
        &self,
        token: &str,
        packs: &[Packed],
        request: &Value,
    ) -> Result<String, ClientError> {
        let made = self
            .submit_build(token, "/dev-builds", packs, request)
            .await?;
        Ok(made["release"].as_str().unwrap_or_default().to_string())
    }

    /// Uploads a built release's packs and registers it. `path` is `/releases` or `/restores`. Returns its id.
    pub async fn submit_game_release(
        &self,
        token: &str,
        path: &str,
        packs: &[Packed],
        request: &Value,
    ) -> Result<i64, ClientError> {
        let made = self.submit_build(token, path, packs, request).await?;
        made["id"]
            .as_i64()
            .ok_or_else(|| ClientError::Protocol("the release has no id".into()))
    }

    /// Runs a step on a release: approve, test, live, drop or revoke.
    pub async fn step_game_release(
        &self,
        token: &str,
        id: i64,
        step: &str,
        body: Value,
    ) -> Result<(), ClientError> {
        let path = format!("{BASE}/releases/{id}/{step}");
        self.send(Method::Post, &path, Some(token), Some(body.to_string()))
            .await?;
        Ok(())
    }

    /// Copies a release's public files, which has to be done before it goes live while the wiki is open.
    pub async fn copy_game_files(&self, token: &str, id: i64) -> Result<(), ClientError> {
        let path = format!("{BASE}/releases/{id}/files");
        loop {
            let reply = self.send(Method::Post, &path, Some(token), None).await?;
            let copied: Value = parse(&reply.body)?;
            if copied["left"].as_u64() == Some(0) {
                return Ok(());
            }
        }
    }

    /// Opens the wiki to everyone with the live release, whose version the person typed.
    pub async fn open_game_wiki(&self, token: &str, version: &str) -> Result<(), ClientError> {
        let body = json!({ "version": version }).to_string();
        let path = format!("{BASE}/public");
        self.send(Method::Post, &path, Some(token), Some(body))
            .await?;
        Ok(())
    }

    /// Saves what the patch notes of a candidate say.
    pub async fn save_game_notes(
        &self,
        token: &str,
        id: i64,
        notes: &Notes,
    ) -> Result<(), ClientError> {
        let body = json!(notes).to_string();
        let path = format!("{BASE}/releases/{id}/notes");
        self.send(Method::Put, &path, Some(token), Some(body))
            .await?;
        Ok(())
    }

    /// Every suggestion with a status.
    pub async fn game_suggestions(
        &self,
        token: &str,
        status: &str,
    ) -> Result<GameSuggestions, ClientError> {
        let mut all = GameSuggestions::default();
        loop {
            let skip = all.suggestions.len();
            let path = format!("/suggestions?status={status}&skip={skip}");
            let page: GameSuggestions = self.game_page(token, &path, None).await?;
            (all.can_decide, all.counts) = (page.can_decide, page.counts);
            all.suggestions.extend(page.suggestions);
            if page.next.is_none() {
                return Ok(all);
            }
        }
    }

    /// Moves a suggestion to another status: `{ status, reason, draft }`.
    pub async fn decide_game_suggestion(
        &self,
        token: &str,
        id: &str,
        body: Value,
    ) -> Result<(), ClientError> {
        let path = format!("{BASE}/suggestions/{id}");
        self.send(Method::Post, &path, Some(token), Some(body.to_string()))
            .await?;
        Ok(())
    }

    /// The shared decks of a list (`reported`, `everyone`, `featured` or `removed`) with `words` in their name, author or address.
    pub async fn shared_decks(
        &self,
        token: &str,
        view: &str,
        words: &str,
    ) -> Result<SharedDecks, ClientError> {
        let words = encode_query_value(words);
        let path = format!("/builds?view={view}&q={words}");
        self.game_page(token, &path, None).await
    }

    /// The bytes of a picture in a player's guide.
    pub async fn player_picture(&self, token: &str, hash: &str) -> Result<Vec<u8>, ClientError> {
        let path = format!("{BASE}/player-pictures/{}", encode_query_value(hash));
        Ok(self
            .send(Method::Get, &path, Some(token), None)
            .await?
            .bytes)
    }

    /// Keeps, removes, restores or features a shared deck: `{ action, reason, block }`.
    pub async fn decide_shared_deck(
        &self,
        token: &str,
        address: &str,
        body: Value,
    ) -> Result<(), ClientError> {
        let path = format!("{BASE}/builds/{address}/decide");
        self.send(Method::Post, &path, Some(token), Some(body.to_string()))
            .await?;
        Ok(())
    }
}

fn damaged(error: StageError) -> ClientError {
    ClientError::Protocol(error.to_string())
}
