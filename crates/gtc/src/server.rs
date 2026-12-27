//! The Space API calls `gtc` makes.

use crate::files::Project;
use anyhow::{Context, Result, anyhow, bail};
use game_content::{
    Compiled, Packed, Record, Release, ReleaseList, ReleasePage, Stage, StagePage, TypeDef,
    canonical, dev_request,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use ureq::Agent;
use uuid::Uuid;

pub struct Server {
    agent: Agent,
    base: String,
    token: String,
}

#[derive(Debug, Deserialize)]
pub struct Draft {
    pub id: Uuid,
    pub key: String,
    pub code: Option<u32>,
    /// Counts the saves of a draft, so an older copy can't overwrite a newer one.
    pub revision: i64,
    pub body: Option<String>,
}

impl Server {
    pub fn new(project: &Project) -> Result<Self> {
        let server = std::env::var("GTC_SERVER").unwrap_or_else(|_| project.config.server.clone());
        let token = std::env::var("GTC_TOKEN")
            .context("set GTC_TOKEN to your Space session to use the server")?;
        let agent = Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .new_agent();
        let title = &project.config.title;
        Ok(Self {
            agent,
            base: format!("{}/v1/game-content/{title}", server.trim_end_matches('/')),
            token,
        })
    }

    fn read<T: DeserializeOwned>(
        &self,
        what: &str,
        answer: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    ) -> Result<T> {
        let mut answer = answer.with_context(|| format!("{what}: no answer from {}", self.base))?;
        let status = answer.status();
        let text = answer
            .body_mut()
            .with_config()
            .limit(200 * 1024 * 1024)
            .read_to_string()?;
        if !status.is_success() {
            let message = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v["message"].as_str().map(str::to_string))
                .unwrap_or_else(|| format!("the server answered {status}"));
            bail!("{what}: {message}");
        }
        serde_json::from_str(&text).with_context(|| format!("{what}: unexpected answer"))
    }

    fn get<T: DeserializeOwned>(&self, what: &str, path: &str) -> Result<T> {
        let answer = self
            .agent
            .get(format!("{}{path}", self.base))
            .header("Authorization", format!("Bearer {}", self.token))
            .call();
        self.read(what, answer)
    }

    fn send<T: DeserializeOwned>(
        &self,
        what: &str,
        method: &str,
        path: &str,
        body: &impl Serialize,
    ) -> Result<T> {
        let url = format!("{}{path}", self.base);
        let request = match method {
            "PUT" => self.agent.put(url),
            _ => self.agent.post(url),
        };
        let answer = request
            .header("Authorization", format!("Bearer {}", self.token))
            .send_json(body);
        self.read(what, answer)
    }

    /// Uploads the type files as a draft. Returns how many differ from what the server had.
    pub fn push_types(&self, types: &[TypeDef]) -> Result<usize> {
        let items: Vec<Value> = types
            .iter()
            .map(|t| {
                let body = canonical::to_string(t)?;
                Ok(json!({ "id": t.id, "hash": canonical::sha256(body.as_bytes()), "body": body }))
            })
            .collect::<Result<_>>()?;
        let answer: Value = self.send(
            "uploading the types",
            "PUT",
            "/types",
            &json!({ "types": items }),
        )?;
        Ok(answer["changed"].as_u64().unwrap_or_default() as usize)
    }

    /// What is live, and every draft on top of it.
    pub fn stage(&self) -> Result<Stage> {
        let mut stage = Stage::default();
        let mut after = String::new();
        loop {
            let page: StagePage = self.get("fetching the content", &format!("/contents{after}"))?;
            let next = page.next;
            stage.add(page)?;
            match next {
                Some(id) => after = format!("?after={id}"),
                None => return Ok(stage),
            }
        }
    }

    pub fn releases(&self) -> Result<ReleaseList> {
        self.get("listing the releases", "/releases")
    }

    /// Lets the builds made with a release play on live.
    pub fn register_game_build(&self, build: &Value) -> Result<()> {
        let _: Value = self.send("registering the build", "POST", "/builds", build)?;
        Ok(())
    }

    /// The build each Git branch uses.
    pub fn pins(&self) -> Result<Vec<Value>> {
        let answer: Value = self.get("listing the pinned builds", "/pins")?;
        Ok(serde_json::from_value(answer["pins"].clone())?)
    }

    /// Forgets the builds of a branch.
    pub fn remove_pin(&self, branch: &str) -> Result<()> {
        let answer = self
            .agent
            .delete(format!("{}/pins", self.base))
            .query("branch", branch)
            .header("Authorization", format!("Bearer {}", self.token))
            .call();
        let _: Value = self.read("removing the pin", answer)?;
        Ok(())
    }

    /// Everything in one release.
    pub fn release(&self, id: i64) -> Result<Release> {
        let mut release = Release::default();
        let mut after = String::new();
        loop {
            let path = format!("/releases/{id}/contents{after}");
            let page: ReleasePage = self.get("fetching the release", &path)?;
            let next = page.next;
            release.add(page)?;
            match next {
                Some(id) => after = format!("?after={id}"),
                None => return Ok(release),
            }
        }
    }

    /// Uploads a built release's packs and registers it. `path` is `/releases` or `/restores`. Returns its name.
    pub fn submit(&self, path: &str, packs: &[Packed], request: &Value) -> Result<String> {
        for pack in packs {
            self.upload_pack(pack)?;
        }
        let answer: Value = self.send("making the release", "POST", path, request)?;
        Ok(answer["release"].as_str().unwrap_or_default().to_string())
    }

    /// Runs a step on a release: approve, test, live or drop.
    pub fn step(&self, id: i64, step: &str, body: &Value) -> Result<()> {
        let _: Value = self.send(step, "POST", &format!("/releases/{id}/{step}"), body)?;
        Ok(())
    }

    /// Copies some of a release's public files. Returns how many are left.
    pub fn copy_files(&self, id: i64) -> Result<u64> {
        let path = format!("/releases/{id}/files");
        let answer: Value = self.send("copying the public files", "POST", &path, &json!({}))?;
        answer["left"].as_u64().context("unexpected answer")
    }

    /// Opens the wiki with the live release, or writes all it shows again when it is open.
    pub fn open(&self, version: &str) -> Result<()> {
        let body = json!({ "version": version });
        let _: Value = self.send("opening the wiki", "POST", "/public", &body)?;
        Ok(())
    }

    pub fn close(&self) -> Result<()> {
        let answer = self
            .agent
            .delete(format!("{}/public", self.base))
            .header("Authorization", format!("Bearer {}", self.token))
            .call();
        let _: Value = self.read("closing the wiki", answer)?;
        Ok(())
    }

    /// The tables of a full export, in the order to fetch them.
    pub fn export_tables(&self) -> Result<Vec<String>> {
        let answer: Value = self.get("starting the backup", "/backup")?;
        Ok(serde_json::from_value(answer["tables"].clone())?)
    }

    /// Every row of a table, as stored.
    pub fn export_table(&self, table: &str) -> Result<Vec<Value>> {
        let (mut rows, mut skip) = (Vec::new(), 0);
        loop {
            let mut page: Value = self.get(
                &format!("backing up {table}"),
                &format!("/backup/{table}?skip={skip}"),
            )?;
            rows.append(page["rows"].as_array_mut().context("unexpected answer")?);
            match page["next"].as_u64() {
                Some(next) => skip = next,
                None => return Ok(rows),
            }
        }
    }

    pub fn pack(&self, hash: &str) -> Result<String> {
        let answer: Value = self.get("fetching a pack", &format!("/packs/{hash}"))?;
        let text = answer["text"].as_str().context("unexpected answer")?;
        if canonical::sha256(text.as_bytes()) != hash {
            bail!("a pack arrived damaged; try again");
        }
        Ok(text.to_string())
    }

    pub fn note_backup(&self) -> Result<()> {
        let _: Value = self.send("noting the backup", "POST", "/backups", &json!({}))?;
        Ok(())
    }

    pub fn draft_by_key(&self, key: &str) -> Result<Option<Draft>> {
        let answer: Value = self.get("looking up a record", &format!("/records?key={key}"))?;
        let first = answer["records"].get(0).cloned();
        first
            .map(|v| serde_json::from_value(v).map_err(|e| anyhow!(e)))
            .transpose()
    }

    /// Creates a record. The server gives it its id and, unless one is asked for, the next free player code.
    pub fn create(
        &self,
        type_id: Uuid,
        key: &str,
        id: Option<Uuid>,
        code: Option<u32>,
    ) -> Result<Draft> {
        let body = json!({ "type": type_id, "key": key, "id": id, "code": code });
        self.send(&format!("creating {key}"), "POST", "/records", &body)
    }

    /// Saves a draft. `preview` says that it is a copy of a record that is still made in the game's editor.
    pub fn save(&self, record: &Record, revision: i64, ready: bool, preview: bool) -> Result<()> {
        let body = record.canonical()?;
        let request = json!({
            "revision": revision, "hash": canonical::sha256(body.as_bytes()), "body": body, "ready": ready,
            "needs_build": false, "preview": preview,
        });
        let path = format!("/records/{}/draft", record.id);
        let _: Value = self.send(&format!("saving {}", record.key), "PUT", &path, &request)?;
        Ok(())
    }

    /// Stores a pack under its hash. The server refuses it if the bytes don't match.
    pub fn upload_pack(&self, pack: &Packed) -> Result<()> {
        let answer = self
            .agent
            .put(format!("{}/packs/{}", self.base, pack.hash))
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Content-Type", "application/json")
            .send(&pack.text);
        let _: Value = self.read(&format!("uploading the {} pack", pack.kind.name()), answer)?;
        Ok(())
    }

    /// An image, by its hash.
    pub fn image(&self, hash: &str) -> Result<Vec<u8>> {
        let mut answer = self
            .agent
            .get(format!("{}/images/{hash}", self.base))
            .header("Authorization", format!("Bearer {}", self.token))
            .call()
            .context("fetching an image")?;
        if !answer.status().is_success() {
            bail!("fetching an image: the server answered {}", answer.status());
        }
        let bytes = answer.body_mut().read_to_vec()?;
        if canonical::sha256(&bytes) != hash {
            bail!("an image arrived damaged; try again");
        }
        Ok(bytes)
    }

    /// Stores an image. Returns its hash.
    pub fn upload_image(&self, bytes: &[u8]) -> Result<String> {
        let hash = canonical::sha256(bytes);
        let answer = self
            .agent
            .put(format!("{}/images/{hash}", self.base))
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Content-Type", "application/octet-stream")
            .send(bytes);
        let _: Value = self.read("uploading an image", answer)?;
        Ok(hash)
    }

    /// Uploads and registers a build of the drafts, so the game API accepts it. Returns its release name.
    pub fn register_build(
        &self,
        branch: Option<&str>,
        release: &Release,
        compiled: &Compiled,
        packs: &[Packed],
    ) -> Result<String> {
        for pack in packs {
            self.upload_pack(pack)?;
        }
        let build = dev_request(branch, release, compiled, packs);
        let answer: Value = self.send("registering the build", "POST", "/dev-builds", &build)?;
        answer["release"]
            .as_str()
            .map(str::to_string)
            .context("registering the build: the server gave it no name")
    }
}
