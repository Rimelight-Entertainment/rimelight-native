//! What a release is made from: the live contents and the drafts on top of them, as the server keeps them.

use crate::canonical::{self, sha256};
use crate::check::{check, value_fits};
use crate::compile::leaks;
use crate::types::shapes_within;
use crate::{
    Compiled, Mark, Need, PackKind, Problem, Record, Release, ReleaseClass, Severity, TypeDef,
    classify, compile,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

/// A record as the server stores it: the exact text that was hashed.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Stored {
    pub body: String,
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct StoredDraft {
    body: String,
    hash: String,
    ready: bool,
    needs_build: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct StoredEntry {
    live: Option<Stored>,
    draft: Option<StoredDraft>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct StoredLive {
    version: String,
    types: Vec<TypeDef>,
}

/// One page of the server's `contents` answer.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct StagePage {
    types: Vec<TypeDef>,
    live: Option<StoredLive>,
    languages: Vec<String>,
    records: Vec<StoredEntry>,
    /// Where the next page starts.
    pub next: Option<Uuid>,
}

/// A release or candidate in the server's list.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ReleaseRow {
    pub id: i64,
    pub version: String,
    pub rc: u32,
    /// `candidate`, `approved`, `live` once it was ever live, or `dropped`.
    pub status: String,
    pub class: String,
    pub reasons: Vec<String>,
    /// The release that was live when it was made.
    pub base_id: Option<i64>,
    /// The version it brings back.
    pub restores: Option<String>,
    /// How many records it changes.
    pub records: u32,
    /// Live moved since it was made, so it can only be dropped.
    pub outdated: bool,
    pub created_at: String,
    pub created_by: Option<String>,
}

impl ReleaseRow {
    /// `0.4.0` once it was live, `0.4.0-rc.2` before.
    pub fn name(&self) -> String {
        if self.status == "live" {
            self.version.clone()
        } else {
            self.candidate_name()
        }
    }

    pub fn candidate_name(&self) -> String {
        format!("{}-rc.{}", self.version, self.rc)
    }

    /// Whether it must have been in a test slot before it goes live.
    pub fn needs_test(&self) -> bool {
        self.class != ReleaseClass::Text.name() && self.restores.is_none()
    }

    /// The test slot it goes in: `next` for a version that needs a new build, and `hotfix` for anything smaller, so a fix
    /// can be tested while the next version is.
    pub fn slot(&self) -> &'static str {
        if self.class == ReleaseClass::Game.name() {
            "next"
        } else {
            "hotfix"
        }
    }
}

/// The build of the drafts that the dev channel holds.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct DevBuild {
    /// Such as `dev-12`.
    pub release: String,
    pub created_at: String,
    pub created_by: Option<String>,
}

/// The server's list of releases, newest first.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct ReleaseList {
    /// The release each channel holds.
    pub live: Option<i64>,
    pub hotfix: Option<i64>,
    pub next: Option<i64>,
    pub dev: Option<DevBuild>,
    /// What the person may do: build dev from the drafts, approve, and everything else about releases.
    pub can_build: bool,
    pub can_approve: bool,
    pub can_release: bool,
    pub last_backup: Option<String>,
    pub releases: Vec<ReleaseRow>,
}

impl ReleaseList {
    pub fn get(&self, id: i64) -> Option<&ReleaseRow> {
        self.releases.iter().find(|r| r.id == id)
    }

    /// The test slot a release is in.
    pub fn slot_of(&self, id: i64) -> Option<&'static str> {
        if self.hotfix == Some(id) {
            Some("hotfix")
        } else if self.next == Some(id) {
            Some("next")
        } else {
            None
        }
    }

    /// Finds a release by its name, or by `live`, `hotfix` or `next` for what the channel holds.
    pub fn find(&self, name: &str) -> Option<&ReleaseRow> {
        match name {
            "live" => self.get(self.live?),
            "hotfix" => self.get(self.hotfix?),
            "next" => self.get(self.next?),
            _ => self
                .releases
                .iter()
                .find(|r| r.name() == name || r.candidate_name() == name),
        }
    }
}

/// One page of a release's own contents.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ReleasePage {
    types: Vec<TypeDef>,
    languages: Vec<String>,
    records: Vec<Stored>,
    /// Where the next page starts.
    pub next: Option<Uuid>,
}

#[derive(Debug, thiserror::Error)]
pub enum StageError {
    #[error("a record arrived damaged; try again")]
    Damaged,
    #[error("{} must be fixed first", if .0.len() == 1 { "1 problem".into() } else { format!("{} problems", .0.len()) })]
    Problems(Vec<Problem>),
    #[error("the public pack shows something that is internal or not listed")]
    Leak,
    #[error("nothing changed, so there is nothing to release")]
    Nothing,
    #[error(transparent)]
    Canonical(#[from] canonical::Error),
}

fn read(body: &str, hash: &str) -> Result<Record, StageError> {
    if sha256(body.as_bytes()) != hash {
        return Err(StageError::Damaged);
    }
    serde_json::from_str(body).map_err(|_| StageError::Damaged)
}

/// Types in one order, so two sets compare equal and compile to the same bytes.
fn by_name(mut types: Vec<TypeDef>) -> Vec<TypeDef> {
    types.sort_by(|a, b| a.name.cmp(&b.name));
    types
}

/// The types a release is compiled with: without the previews of types that haven't moved, and the parts only those have.
pub fn moved(types: Vec<TypeDef>) -> Vec<TypeDef> {
    let used: BTreeSet<String> = types
        .iter()
        .filter(|t| !t.preview && !t.is_shape())
        .flat_map(|t| shapes_within(&types, t))
        .map(str::to_string)
        .collect();
    let stays = |t: &TypeDef| match t.is_shape() {
        true => used.contains(&t.name),
        false => !t.preview,
    };
    types.into_iter().filter(stays).collect()
}

impl Release {
    /// Adds a page of a release's contents.
    pub fn add(&mut self, page: ReleasePage) -> Result<(), StageError> {
        self.types = moved(by_name(page.types));
        self.languages = page.languages;
        for stored in page.records {
            let record = read(&stored.body, &stored.hash)?;
            self.records.insert(record.id, record);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub record: Record,
    pub hash: String,
    pub ready: bool,
    pub needs_build: bool,
}

/// The live contents and every draft.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stage {
    /// The uploaded types, which the next release uses.
    pub types: Vec<TypeDef>,
    pub languages: Vec<String>,
    /// The live version and its contents. None before the first release.
    pub live: Option<(String, Release)>,
    pub drafts: BTreeMap<Uuid, Draft>,
}

/// The contents of a candidate, and the drafts it takes.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub release: Release,
    /// Each draft's record and the hash of its contents.
    pub records: Vec<(Uuid, String)>,
    pub needs_build: bool,
    /// Whether it keeps the types that are live, instead of taking the uploaded ones.
    pub live_types: bool,
    /// The keys of ready drafts that can't go out yet, because they have values only the uploaded types know.
    pub waiting: Vec<String>,
}

/// An older version under the current types.
#[derive(Debug, Clone, PartialEq)]
pub struct Restored {
    pub release: Release,
    /// The records that differ from live.
    pub changed: Vec<Record>,
    /// What didn't come back exactly as it was, one sentence each.
    pub notes: Vec<String>,
}

impl Stage {
    /// Adds a page of the server's answer.
    pub fn add(&mut self, page: StagePage) -> Result<(), StageError> {
        self.types = by_name(page.types);
        self.languages.clone_from(&page.languages);
        if let Some(live) = page.live {
            let (version, release) = self.live.get_or_insert_default();
            *version = live.version;
            release.types = moved(by_name(live.types));
            release.languages = page.languages;
        }
        for entry in page.records {
            if let (Some(stored), Some((_, live))) = (entry.live, &mut self.live) {
                let record = read(&stored.body, &stored.hash)?;
                live.records.insert(record.id, record);
            }
            if let Some(draft) = entry.draft {
                let record = read(&draft.body, &draft.hash)?;
                self.drafts.insert(
                    record.id,
                    Draft {
                        record,
                        hash: draft.hash,
                        ready: draft.ready,
                        needs_build: draft.needs_build,
                    },
                );
            }
        }
        Ok(())
    }

    pub fn live(&self) -> Option<&Release> {
        self.live.as_ref().map(|(_, release)| release)
    }

    fn with<'a>(&self, drafts: impl Iterator<Item = &'a Draft>) -> Release {
        let mut records = self.live().map(|l| l.records.clone()).unwrap_or_default();
        records.extend(drafts.map(|d| (d.record.id, d.record.clone())));
        Release {
            types: moved(self.types.clone()),
            records,
            languages: self.languages.clone(),
        }
    }

    /// Live with every draft, whether or not it passes the checks, and the previews of types that haven't moved. This is
    /// for looking at, and is never compiled.
    pub fn everything(&self) -> Release {
        Release {
            types: self.types.clone(),
            ..self.with(self.drafts.values())
        }
    }

    /// The drafts that can go into a release: not the previews.
    fn releasable(&self) -> impl Iterator<Item = &Draft> {
        self.drafts.values().filter(|d| {
            let ty = self.types.iter().find(|t| t.id == d.record.type_id);
            !ty.is_some_and(|t| t.preview)
        })
    }

    /// Live with every draft that passes the checks, and the problems of those left out. An error that no draft causes stays
    /// for the caller's own check.
    pub fn passing(&self) -> (Release, Vec<Problem>) {
        let mut taken: BTreeSet<Uuid> = self.releasable().map(|d| d.record.id).collect();
        let mut left_out = Vec::new();
        loop {
            let release = self.with(
                self.drafts
                    .values()
                    .filter(|d| taken.contains(&d.record.id)),
            );
            // Leaving one out can break another that points to it, so this repeats until nothing more falls out.
            let failing: Vec<Problem> = check(&release, self.live())
                .into_iter()
                .filter(|p| p.severity == Severity::Error)
                .filter(|p| p.subject.is_some_and(|id| taken.contains(&id)))
                .collect();
            if failing.is_empty() {
                return (release, left_out);
            }
            for problem in &failing {
                taken.remove(&problem.subject.unwrap_or_default());
            }
            left_out.extend(failing);
        }
    }

    /// Whether the uploaded types differ from the live ones.
    pub fn types_changed(&self) -> bool {
        self.live()
            .is_some_and(|live| live.types != moved(self.types.clone()))
    }

    /// Live with the ready drafts, except those in `leave_out`. With `live_types` it keeps the types that are live, so a fix
    /// can go out while new fields wait for their build. A draft that uses such a field waits with them.
    pub fn candidate(&self, leave_out: &BTreeSet<Uuid>, live_types: bool) -> Candidate {
        let live = self.live().filter(|_| live_types);
        let known = |draft: &Draft| {
            live.is_none_or(|live| {
                let ty = live.type_by_id(draft.record.type_id);
                ty.is_some_and(|ty| {
                    draft.record.values.iter().all(|(id, value)| {
                        ty.field_by_id(*id)
                            .is_some_and(|f| value_fits(&live.types, f, value).is_ok())
                    })
                })
            })
        };
        let (ready, waiting): (Vec<&Draft>, Vec<&Draft>) = self
            .releasable()
            .filter(|d| d.ready && !leave_out.contains(&d.record.id))
            .partition(|d| known(d));
        let mut release = self.with(ready.iter().copied());
        if let Some(live) = live {
            release.types.clone_from(&live.types);
        }
        Candidate {
            release,
            records: ready
                .iter()
                .map(|d| (d.record.id, d.hash.clone()))
                .collect(),
            needs_build: ready.iter().any(|d| d.needs_build),
            live_types: live.is_some(),
            waiting: waiting.iter().map(|d| d.record.key.clone()).collect(),
        }
    }

    /// Brings back `old` under the types that are live now. Records added since stay, as retired ones. Marks come back as they
    /// were, except that a value the game client needs now can't be internal: it is not listed instead.
    pub fn restore(&self, old: &Release) -> Restored {
        let mut release = self.live().cloned().unwrap_or_default();
        let types = release.types.clone();
        let (mut changed, mut notes) = (Vec::new(), Vec::new());
        for (id, now) in &mut release.records {
            let ty = types.iter().find(|t| t.id == now.type_id);
            let next = match (old.records.get(id), ty) {
                (Some(before), Some(ty)) => bring_back(before, now, &types, ty, &mut notes),
                _ => {
                    if !now.retired {
                        notes.push(format!(
                            "{}: it was added later, so it stays as retired",
                            now.key
                        ));
                    }
                    Record {
                        retired: true,
                        ..now.clone()
                    }
                }
            };
            if next != *now {
                changed.push(next.clone());
                *now = next;
            }
        }
        Restored {
            release,
            changed,
            notes,
        }
    }
}

fn bring_back(
    before: &Record,
    now: &Record,
    types: &[TypeDef],
    ty: &TypeDef,
    notes: &mut Vec<String>,
) -> Record {
    let mut next = Record {
        // What the game's code and the players' data hold on to stays as it is.
        key: now.key.clone(),
        used_by_code: now.used_by_code,
        ..before.clone()
    };
    next.values.retain(|id, value| {
        let problem = match ty.field_by_id(*id) {
            None => Some(("a value".to_string(), "its field is gone".to_string())),
            Some(_) if value.is_null() => None,
            Some(field) => value_fits(types, field, value)
                .err()
                .map(|e| (field.label.clone(), e)),
        };
        if let Some((name, reason)) = &problem {
            notes.push(format!(
                "{}: {name} can't come back, because {reason}",
                now.key
            ));
        }
        problem.is_none()
    });
    // A required value that couldn't come back keeps the one that is live.
    for field in ty.fields.iter().filter(|f| f.required) {
        if !next.values.contains_key(&field.id)
            && let Some(value) = now.values.get(&field.id)
        {
            next.values.insert(field.id, value.clone());
            notes.push(format!("{}: {} stays as it is now", now.key, field.label));
        }
    }
    next.marks.retain(|id, _| ty.field_by_id(*id).is_some());
    let internal: Vec<_> = ty
        .fields
        .iter()
        .filter(|f| next.values.contains_key(&f.id) || f.default.is_some())
        .filter(|f| next.mark_of(f.id) == Some(Mark::Internal))
        .collect();
    let needed: Vec<_> = internal.iter().filter(|f| f.needed(Need::Client)).collect();
    if !needed.is_empty() {
        if next.mark == Some(Mark::Internal) {
            // The mark was on the whole record, so the values that can still be internal get their own.
            next.mark = Some(Mark::NotListed);
            for field in &internal {
                next.marks.insert(field.id, Mark::Internal);
            }
        }
        for field in needed {
            next.marks.insert(field.id, Mark::NotListed);
            notes.push(format!(
                "{}: {} was internal, but the game client needs it now. It comes back as not listed, so people who look \
                 through the game's files can find it",
                now.key, field.label
            ));
        }
    }
    next
}

/// The hash the server knows a set of types by.
fn types_hash(types: &[TypeDef]) -> Result<String, canonical::Error> {
    let mut lines = BTreeMap::new();
    for ty in types {
        lines.insert(ty.id, sha256(canonical::to_string(ty)?.as_bytes()));
    }
    let text: String = lines
        .iter()
        .map(|(id, hash)| format!("{id} {hash}\n"))
        .collect();
    Ok(sha256(text.as_bytes()))
}

/// A pack as it is stored: named by the hash of its text.
#[derive(Debug, Clone, PartialEq)]
pub struct Packed {
    pub kind: PackKind,
    pub hash: String,
    pub text: String,
}

/// A release that passed the checks, with its packs.
#[derive(Debug, Clone, PartialEq)]
pub struct Built {
    pub compiled: Compiled,
    /// The hash of every image in the release. They must be uploaded too.
    pub images: BTreeSet<String>,
    /// In the order of [`PackKind::ALL`].
    pub packs: Vec<Packed>,
    pub class: ReleaseClass,
    pub reasons: Vec<String>,
    pub warnings: Vec<Problem>,
}

/// Compiles a release that was checked, and writes the packs `kinds`, in that order.
pub fn pack_up(
    release: &Release,
    kinds: &[PackKind],
) -> Result<(Compiled, Vec<Packed>), canonical::Error> {
    let compiled = compile(release, kinds)?;
    let packs = compiled
        .packs
        .iter()
        .map(|(kind, pack)| {
            let text = canonical::to_pretty(pack)?;
            Ok(Packed {
                kind: *kind,
                hash: sha256(text.as_bytes()),
                text,
            })
        })
        .collect::<Result<_, canonical::Error>>()?;
    Ok((compiled, packs))
}

/// Checks and compiles the next release. `restored` is the version a restore brings back: translations it never had only warn.
pub fn build(
    live: Option<&Release>,
    next: &Release,
    needs_build: bool,
    restored: Option<&Release>,
) -> Result<Built, StageError> {
    let known = match (live, restored) {
        (Some(live), Some(old)) => {
            let mut known = live.clone();
            known.languages.clone_from(&next.languages);
            known
                .records
                .extend(old.records.iter().map(|(id, r)| (*id, r.clone())));
            Some(known)
        }
        (live, _) => live.cloned(),
    };
    let (errors, warnings): (Vec<_>, Vec<_>) = check(next, known.as_ref())
        .into_iter()
        .partition(|p| p.severity == Severity::Error);
    if !errors.is_empty() {
        return Err(StageError::Problems(errors));
    }
    let (class, reasons) = match live {
        None => (
            ReleaseClass::Game,
            vec!["it is the first release".to_string()],
        ),
        Some(live) => {
            let found = classify(live, next, needs_build)?.ok_or(StageError::Nothing)?;
            (found.class, found.reasons)
        }
    };
    if leaks(next) {
        return Err(StageError::Leak);
    }
    let (compiled, packs) = pack_up(next, &PackKind::ALL)?;
    Ok(Built {
        compiled,
        images: next.images(),
        packs,
        class,
        reasons,
        warnings,
    })
}

/// The request that registers a build made from drafts, once its packs are uploaded. One with a `branch` was pulled into a
/// repository, and one without goes to the dev channel.
pub fn dev_request(
    branch: Option<&str>,
    release: &Release,
    compiled: &Compiled,
    packs: &[Packed],
) -> Value {
    let mut out = hashes(compiled, packs);
    out["branch"] = json!(branch);
    out["images"] = json!(release.images());
    out
}

/// What the server keeps about a compiled release.
fn hashes(compiled: &Compiled, packs: &[Packed]) -> Value {
    let mut out = json!({
        "content_hash": compiled.content_hash,
        "server_fingerprint": compiled.server_fingerprint,
        "client_fingerprint": compiled.client_fingerprint,
    });
    for pack in packs {
        out[format!("{}_pack", pack.kind.name())] = json!(pack.hash);
    }
    out
}

impl Built {
    /// The request that makes a candidate, once the packs are uploaded.
    pub fn candidate_request(
        &self,
        candidate: &Candidate,
        stage: &Stage,
        major: bool,
    ) -> Result<Value, canonical::Error> {
        let records: Vec<Value> = candidate
            .records
            .iter()
            .map(|(id, hash)| json!({ "id": id, "hash": hash }))
            .collect();
        let mut out = self.report(records);
        out["base"] = json!(stage.live.as_ref().map(|(version, _)| version));
        // Without one, it keeps the live types.
        out["types_hash"] = match candidate.live_types {
            true => Value::Null,
            false => json!(types_hash(&stage.types)?),
        };
        out["major"] = json!(major);
        Ok(out)
    }

    /// The request that makes a restore of the release `old`, once the packs are uploaded.
    pub fn restore_request(
        &self,
        restored: &Restored,
        old: i64,
    ) -> Result<Value, canonical::Error> {
        let records = restored
            .changed
            .iter()
            .map(|r| {
                let body = r.canonical()?;
                Ok(json!({ "id": r.id, "hash": sha256(body.as_bytes()), "body": body }))
            })
            .collect::<Result<_, canonical::Error>>()?;
        let mut out = self.report(records);
        out["restores"] = json!(old);
        Ok(out)
    }

    fn report(&self, records: Vec<Value>) -> Value {
        let mut out = hashes(&self.compiled, &self.packs);
        out["records"] = json!(records);
        out["class"] = json!(self.class.name());
        out["reasons"] = json!(self.reasons);
        out["compiler"] = json!(env!("CARGO_PKG_VERSION"));
        out["images"] = json!(self.images);
        out
    }
}
