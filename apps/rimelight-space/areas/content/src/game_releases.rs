//! Game releases (`/p/:key/content/releases`): the list, and one dialog that reviews a release and takes its next step. The
//! dialog also builds a new candidate from the ready drafts, and a restore of an older version. Everything is compiled here,
//! by the same core as `gtc`; the server only stores it and moves what is live.

use game_content::{
    Built, Candidate, Change, ChangeKind, Maintenance, Notes, PackKind, Release, ReleaseClass,
    ReleaseList, ReleaseRow, Restored, Severity, Stage, StageError, build, change, changed_types,
    changes, check, dev_request, languages, pack_up, public_changes,
};
use serde_json::{Value, json};
use space_client::api::ApiClient;
use space_client::error::ClientError;
use space_client::game_content::{GameBlock, GameBuild, GameServer, GameServers};
use space_page_kit::calendar::Date;
use space_page_kit::dates::{MONTHS, parse_iso, today};
use space_page_kit::load::LoadState;
use space_page_kit::lock::lock;
use space_page_kit::page_data::{DataCell, DataSource, error_text};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// A full backup older than this is worth a warning.
const BACKUP_DAYS: i64 = 7;

/// How long the players of a server have to leave before it restarts.
const FINISH_MINUTES: u32 = 10;

const MAINTAIN_NOTE: &str = "It needs a new build, so it goes live while the game is closed. Nobody new gets in, and the running \
    servers stop within the minutes below. Then you start its servers, check the game, and open it.";

/// One row of the table.
#[derive(Debug, Clone, PartialEq)]
pub struct ReleaseLine {
    pub id: String,
    pub name: String,
    pub class: String,
    pub status: String,
    pub records: String,
    pub made_by: String,
    pub made_on: String,
}

/// What the dialog's main button does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Action {
    #[default]
    None,
    /// Makes the candidate, or the restore, that is on screen.
    Make,
    Approve,
    Test,
    Live,
    /// Shows what bringing this version back would change.
    Restore,
    /// Opens the wiki to everyone.
    Open,
    Drop,
    /// Closes the game, and lets its servers finish.
    Maintain,
    /// Lets new servers and staff play the game update, while everyone else waits.
    Switch,
    /// Ends the maintenance, with its game update live.
    OpenGame,
    CancelMaintenance,
    /// Lets no server or match start with a release any more.
    Withdraw,
    /// Refuses what the servers of a release send.
    Block,
    BlockRecord,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Action::None => "",
            Action::Make => "Make release",
            Action::Approve => "Approve",
            Action::Test => "Put in test",
            Action::Live => "Put live",
            Action::Restore => "Bring back",
            Action::Open => "Open the wiki",
            Action::Drop => "Drop",
            Action::Maintain => "Close the game",
            Action::Switch => "Start its servers",
            Action::OpenGame => "Open the game",
            Action::CancelMaintenance => "Cancel maintenance",
            Action::Withdraw => "Withdraw",
            Action::Block => "Block",
            Action::BlockRecord => "Block it",
        }
    }
}

/// What the person fills in before the main button works.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Asks {
    /// The key of a record.
    pub key: bool,
    pub reason: bool,
    /// How long the running servers have.
    pub minutes: bool,
}

/// What they filled in.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Answers {
    pub key: String,
    pub reason: String,
    pub minutes: String,
}

/// One changed record in the dialog.
#[derive(Debug, Clone, PartialEq)]
pub struct ReleaseChange {
    pub id: String,
    pub title: String,
    pub kind: &'static str,
    pub details: String,
    pub included: bool,
}

/// The dialog as the window shows it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReleaseReview {
    pub title: String,
    /// The class, with the reasons for it.
    pub summary: String,
    /// What stops it.
    pub problems: Vec<String>,
    /// What is worth knowing.
    pub notes: Vec<String>,
    pub changes: Vec<ReleaseChange>,
    /// Whether changes can be left out, and the version can be a major one.
    pub choosing: bool,
    /// The button on each included line. Empty when there is none.
    pub line_action: &'static str,
    pub major: bool,
    /// Whether it takes the changed types. None when there are none.
    pub new_types: Option<bool>,
    pub action: Action,
    pub action_ready: bool,
    /// The version to type before it goes live.
    pub confirm: String,
    pub asks: Asks,
    /// The other buttons.
    pub more: Vec<Action>,
    pub patch: Option<PatchNotes>,
}

/// The patch notes of a release that isn't approved yet.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PatchNotes {
    /// Each language, and what it says there.
    pub texts: Vec<(String, String)>,
    /// What readers notice. `included` is whether the patch notes tell it.
    pub changes: Vec<ReleaseChange>,
}

/// What is on screen in the dialog.
enum Review {
    New {
        stage: Stage,
        leave_out: BTreeSet<Uuid>,
        major: bool,
        live_types: bool,
    },
    Restore {
        stage: Stage,
        old: Release,
        row: ReleaseRow,
    },
    /// A build that was put in the dev channel, and why drafts were left out of it.
    Dev { name: String, left_out: Vec<String> },
    View {
        row: ReleaseRow,
        before: Option<Release>,
        after: Release,
        /// The patch notes as they are on screen.
        patch: Notes,
        /// What readers notice of it, in English.
        public: Vec<(Uuid, Value)>,
    },
    /// The running game servers and the builds that may play.
    Servers(GameServers),
    /// The blocks, and one more record to block.
    Blocks(Vec<GameBlock>),
    /// Closing the game without a release.
    Close,
    /// Withdrawing or blocking a release that `servers` play now.
    Stop {
        row: ReleaseRow,
        block: bool,
        servers: Vec<GameServer>,
    },
    /// Everything that anyone can read once the wiki is open.
    Open {
        id: i64,
        version: String,
        names: Vec<(String, String)>,
    },
}

/// A release made on screen: where it goes, the request and what was built.
struct Making {
    path: &'static str,
    request: Value,
    built: Built,
}

fn class_name(name: &str) -> &'static str {
    ReleaseClass::from_name(name).map_or("", ReleaseClass::label)
}

fn day(iso: &str) -> Option<Date> {
    parse_iso(iso.get(..10)?)
}

pub(crate) fn day_text(iso: &str) -> String {
    day(iso)
        .and_then(|d| {
            let month = MONTHS.get(d.month as usize - 1)?;
            Some(format!("{} {month} {}", d.day, d.year))
        })
        .unwrap_or_default()
}

fn status(list: &ReleaseList, row: &ReleaseRow) -> &'static str {
    let slot = list.slot_of(row.id);
    match row.status.as_str() {
        _ if row.blocked => "Blocked",
        _ if row.revoked_at.is_some() => "Withdrawn",
        _ if in_maintenance(list, row).is_some() => "In maintenance",
        "live" if list.live == Some(row.id) => "Live",
        "live" => "Live before",
        "dropped" => "Dropped",
        _ if row.outdated => "Outdated",
        _ if slot == Some("hotfix") => "In test: hotfix",
        _ if slot.is_some() => "In test: next",
        "approved" => "Approved",
        _ => "To review",
    }
}

fn lines(list: &ReleaseList) -> Vec<ReleaseLine> {
    list.releases
        .iter()
        .map(|row| ReleaseLine {
            id: row.id.to_string(),
            name: row.name(),
            class: class_name(&row.class).into(),
            status: status(list, row).into(),
            records: row.records.to_string(),
            made_by: row.created_by.clone().unwrap_or_default(),
            made_on: day_text(&row.created_at),
        })
        .collect()
}

/// A warning when the last full backup is old or missing. Nothing to back up needs no warning.
fn backup_note(list: &ReleaseList, today: Date) -> String {
    if list.releases.is_empty() {
        return String::new();
    }
    match &list.last_backup {
        None => "There is no full backup yet. Make one with gtc backup.".into(),
        Some(at) if day(at).is_none_or(|d| d.add_days(BACKUP_DAYS) < today) => {
            format!(
                "The last full backup is from {}. Make a new one with gtc backup.",
                day_text(at)
            )
        }
        Some(_) => String::new(),
    }
}

/// The maintenance that a release goes live in.
fn in_maintenance<'a>(list: &'a ReleaseList, row: &ReleaseRow) -> Option<&'a Maintenance> {
    list.maintenance
        .as_ref()
        .filter(|m| m.release == Some(row.id))
}

/// Where the maintenance stands. Empty while the game is open.
fn maintenance_note(list: &ReleaseList) -> String {
    let Some(now) = &list.maintenance else {
        return String::new();
    };
    let row = now.release.and_then(|id| list.get(id));
    let what = match row {
        Some(row) => format!("The game is closed for {}.", row.version),
        None => "The game is closed.".into(),
    };
    let next = match (now.minutes_left, row) {
        _ if now.switched => {
            "Its servers can start, and only staff get in. Check it, then open the game.".into()
        }
        (0, Some(_)) => "The old servers have stopped, so its servers can start.".into(),
        (0, None) => "Only staff get in.".into(),
        (1, _) => "The running servers stop within a minute.".into(),
        (n, _) => format!("The running servers stop within {n} minutes."),
    };
    format!("{what} {next}")
}

fn block_line(block: &GameBlock, can_lift: bool) -> ReleaseChange {
    let by = block.created_by.as_deref().unwrap_or("someone who left");
    let title = match (&block.record, &block.release) {
        (Some(key), _) => key.clone(),
        (None, release) => format!("Release {}", release.as_deref().unwrap_or_default()),
    };
    ReleaseChange {
        id: block.id.to_string(),
        title,
        kind: "",
        details: format!(
            "{}\nBlocked on {} by {by}.",
            block.reason,
            day_text(&block.created_at)
        ),
        included: can_lift && block.record.is_some(),
    }
}

/// How many servers and players are on a release now.
fn playing(row: &ReleaseRow, servers: &[GameServer]) -> String {
    let names = [row.name(), row.candidate_name()];
    let on = servers
        .iter()
        .filter(|s| !s.silent && names.contains(&s.release));
    let (servers, players) = on.fold((0, 0), |(n, p), s| (n + 1, p + s.players));
    let count = |n, one: &str| match n {
        1 => format!("1 {one}"),
        n => format!("{n} {one}s"),
    };
    let verb = if servers == 1 { "plays" } else { "play" };
    format!(
        "{} {verb} it now, with {}.",
        count(servers, "server"),
        count(players, "player")
    )
}

/// What the dev channel holds.
fn dev_note(list: &ReleaseList) -> String {
    list.dev.as_ref().map_or_else(String::new, |dev| {
        format!(
            "Dev has {}, from {}.",
            dev.release,
            day_text(&dev.created_at)
        )
    })
}

pub(crate) fn shown(change: Change, included: bool) -> ReleaseChange {
    let is_new = change.kind == ChangeKind::New;
    let mut details: Vec<String> = change
        .fields
        .iter()
        .map(|f| match (f.before.as_str(), f.after.as_str()) {
            (_, after) if is_new => format!("{}: {after}", f.label),
            ("", after) => format!("{}: {after} (was empty)", f.label),
            (before, "") => format!("{}: empty (was {before})", f.label),
            (before, after) => format!("{}: {before} → {after}", f.label),
        })
        .collect();
    if !change.now_public.is_empty() {
        details.push(format!("Becomes public: {}", change.now_public.join(", ")));
    }
    ReleaseChange {
        id: change.id.to_string(),
        title: if change.name == change.key {
            change.key
        } else {
            format!("{}, {}", change.name, change.key)
        },
        kind: match change.kind {
            ChangeKind::New => "New",
            ChangeKind::Changed => "Changed",
            ChangeKind::Retired => "Retired",
            ChangeKind::Returned => "Back again",
        },
        details: details.join("\n"),
        included,
    }
}

/// One line of the patch notes, as readers get it.
fn patch_line(id: Uuid, change: &Value, included: bool) -> ReleaseChange {
    let change = &change["en"];
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    let facts = change["facts"].as_array().into_iter().flatten();
    let mut details: Vec<String> = facts
        .map(|f| match (text(&f[1]), text(&f[2])) {
            (old, new) if old.is_empty() => format!("{}: {new} (was empty)", text(&f[0])),
            (old, new) if new.is_empty() => format!("{}: empty (was {old})", text(&f[0])),
            (old, new) => format!("{}: {old} → {new}", text(&f[0])),
        })
        .collect();
    if change["text"] == true {
        details.push("Its text or picture changed.".into());
    }
    ReleaseChange {
        id: id.to_string(),
        title: text(&change["name"]),
        kind: match change["kind"].as_str() {
            Some("new") => "New",
            Some("retired") => "Retired",
            Some("returned") => "Back again",
            _ => "Changed",
        },
        details: details.join("\n"),
        included,
    }
}

fn summary(class: &str, reasons: &[String]) -> String {
    match reasons {
        [] => class.into(),
        _ => format!("{class}: {}.", reasons.join(", ")),
    }
}

fn type_note(before: Option<&Release>, after: &Release) -> Option<String> {
    let types = changed_types(before, after);
    (!types.is_empty()).then(|| format!("Types that changed: {}.", types.join(", ")))
}

fn problem_texts(error: StageError) -> Vec<String> {
    match error {
        StageError::Problems(problems) => problems.into_iter().map(|p| p.text).collect(),
        StageError::Nothing => vec!["Nothing is ready to release.".into()],
        other => vec![other.to_string()],
    }
}

fn candidate(
    stage: &Stage,
    leave_out: &BTreeSet<Uuid>,
    live_types: bool,
) -> (Candidate, Result<Built, StageError>) {
    let candidate = stage.candidate(leave_out, live_types);
    let built = if candidate.records.is_empty() && stage.live().is_none() {
        Err(StageError::Nothing)
    } else {
        build(
            stage.live(),
            &candidate.release,
            candidate.needs_build,
            None,
        )
    };
    (candidate, built)
}

fn restore(stage: &Stage, old: &Release) -> (Restored, Result<Built, StageError>) {
    let restored = stage.restore(old);
    let built = build(stage.live(), &restored.release, false, Some(old));
    (restored, built)
}

/// One running server: what it plays, who is on it, and what is wrong with it.
fn server_line(server: &GameServer, can_finish: bool) -> ReleaseChange {
    let finishing = server.finishing || server.finish_by.is_some();
    let mut details = vec![match server.players {
        0 => "Nobody is playing.".into(),
        1 => "1 player.".into(),
        n => format!("{n} players."),
    }];
    if server.build != server.release {
        details.push(format!("Its build was made with {}.", server.build));
    }
    if server.fallback {
        details.push("It couldn't get its release, so it plays the one in its build.".into());
    }
    if finishing {
        details.push("It lets nobody else in and restarts soon.".into());
    }
    if server.silent {
        details.push("It hasn't reported for a few minutes. It may have stopped.".into());
    }
    let place = if server.environment == "live" {
        String::from("live")
    } else {
        format!("{}, {}", server.environment, server.channel)
    };
    ReleaseChange {
        id: server.id.clone(),
        title: format!("{} ({place}) plays {}", server.label, server.release),
        kind: "",
        details: details.join("\n"),
        included: can_finish && !finishing && !server.silent,
    }
}

fn build_line(build: &GameBuild) -> String {
    let by = build.created_by.as_deref().unwrap_or("someone who left");
    format!(
        "{}, registered on {} by {by}",
        build.release,
        day_text(&build.created_at)
    )
}

impl Review {
    fn view(&self, list: &ReleaseList) -> ReleaseReview {
        match self {
            Review::Servers(all) => ReleaseReview {
                title: "Game servers".into(),
                summary: match all.servers.len() {
                    0 => "No server is running.".into(),
                    _ => String::new(),
                },
                notes: match all.builds.as_slice() {
                    [] => vec!["No build is registered for live yet.".into()],
                    builds => std::iter::once("Builds that may play on live:".into())
                        .chain(builds.iter().map(build_line))
                        .collect(),
                },
                changes: all
                    .servers
                    .iter()
                    .map(|s| server_line(s, all.can_finish))
                    .collect(),
                line_action: "Restart soon",
                ..ReleaseReview::default()
            },
            Review::Blocks(blocks) => ReleaseReview {
                title: "Blocks".into(),
                summary: "The rewards and other changes that name a blocked record are refused, on every server. That ends \
                    with a release that changes the record, or when you lift the block."
                    .into(),
                notes: match blocks.len() {
                    0 => vec!["Nothing is blocked.".into()],
                    _ => Vec::new(),
                },
                changes: blocks
                    .iter()
                    .map(|b| block_line(b, list.can_release))
                    .collect(),
                line_action: "Lift",
                action: if list.can_release {
                    Action::BlockRecord
                } else {
                    Action::None
                },
                action_ready: true,
                asks: Asks {
                    key: list.can_release,
                    reason: list.can_release,
                    minutes: false,
                },
                ..ReleaseReview::default()
            },
            Review::Close => ReleaseReview {
                title: "Close the game".into(),
                summary: "Nobody new gets in, and the running servers stop within the minutes below. The game stays closed \
                    until you open it."
                    .into(),
                action: Action::Maintain,
                action_ready: true,
                asks: Asks {
                    minutes: true,
                    ..Asks::default()
                },
                ..ReleaseReview::default()
            },
            Review::Stop {
                row,
                block,
                servers,
            } => ReleaseReview {
                title: format!(
                    "{} {}",
                    if *block { "Block" } else { "Withdraw" },
                    row.name()
                ),
                summary: playing(row, servers),
                problems: if *block {
                    vec!["Its servers stop at once, and what they haven't saved yet is lost. This can't be lifted.".into()]
                } else {
                    Vec::new()
                },
                notes: vec![if *block {
                    "Everything its servers send from now on is refused. Servers and players go back to the release before it."
                } else {
                    "No server or match starts with it any more. What its servers save until they stop still counts. Servers and \
                     players go back to the release before it."
                }
                .into()],
                action: if *block {
                    Action::Block
                } else {
                    Action::Withdraw
                },
                action_ready: true,
                asks: Asks {
                    key: false,
                    reason: true,
                    minutes: !block,
                },
                ..ReleaseReview::default()
            },
            Review::New {
                stage,
                leave_out,
                major,
                live_types,
            } => {
                let (candidate, built) = candidate(stage, leave_out, *live_types);
                let empty = Release::default();
                let before = stage.live().unwrap_or(&empty);
                let everything = stage.candidate(&BTreeSet::new(), false).release;
                let mut changes: Vec<ReleaseChange> = stage
                    .drafts
                    .values()
                    .filter(|d| d.ready)
                    .filter_map(|d| {
                        let id = d.record.id;
                        Some(shown(
                            change(before, &everything, id)?,
                            !leave_out.contains(&id),
                        ))
                    })
                    .collect();
                changes.sort_by(|a, b| a.title.cmp(&b.title));
                let mut notes: Vec<String> = type_note(stage.live(), &candidate.release)
                    .into_iter()
                    .collect();
                if !candidate.waiting.is_empty() {
                    notes.push(format!(
                        "These wait, because they use the changed types: {}.",
                        candidate.waiting.join(", ")
                    ));
                }
                match stage.drafts.values().filter(|d| !d.ready).count() {
                    0 => {}
                    1 => notes.push("1 draft isn't marked ready, so it stays out.".into()),
                    n => notes.push(format!("{n} drafts aren't marked ready, so they stay out.")),
                }
                ReleaseReview {
                    title: "New release".into(),
                    choosing: true,
                    major: *major,
                    new_types: stage.types_changed().then_some(!live_types),
                    ..made(built, notes, changes)
                }
            }
            Review::Restore { stage, old, row } => {
                let (restored, built) = restore(stage, old);
                let changes = changes(stage.live(), &restored.release)
                    .into_iter()
                    .map(|c| shown(c, true))
                    .collect();
                let review = made(built, restored.notes, changes);
                ReleaseReview {
                    title: format!("Bring back {}", row.version),
                    problems: if restored.changed.is_empty() {
                        vec!["That version has the same contents as live.".into()]
                    } else {
                        review.problems
                    },
                    ..review
                }
            }
            Review::Dev { name, left_out } => ReleaseReview {
                title: format!("Dev has {name}"),
                summary: match left_out.len() {
                    0 => "Every draft is in it.".into(),
                    _ => "These drafts were left out:".into(),
                },
                notes: left_out.clone(),
                ..ReleaseReview::default()
            },
            Review::Open { version, names, .. } => ReleaseReview {
                title: "Open the wiki".into(),
                summary: "Everyone can read this once it is open, without an account.".into(),
                changes: names
                    .iter()
                    .map(|(kind, names)| ReleaseChange {
                        id: kind.clone(),
                        title: kind.clone(),
                        kind: "",
                        details: names.clone(),
                        included: true,
                    })
                    .collect(),
                action: Action::Open,
                action_ready: true,
                confirm: version.clone(),
                ..ReleaseReview::default()
            },
            Review::View {
                row,
                before,
                after,
                patch,
                public,
            } => {
                let action = match next_step(list, row) {
                    Action::Approve if !list.can_approve => Action::None,
                    Action::Test
                    | Action::Live
                    | Action::Maintain
                    | Action::Switch
                    | Action::OpenGame
                        if !list.can_release =>
                    {
                        Action::None
                    }
                    Action::Restore if !list.can_make => Action::None,
                    action => action,
                };
                let warnings = check(after, before.as_ref())
                    .into_iter()
                    .filter(|p| p.severity == Severity::Warning)
                    .map(|p| p.text);
                let mut notes: Vec<String> = type_note(before.as_ref(), after)
                    .into_iter()
                    .chain(warnings)
                    .collect();
                if let Some(old) = &row.restores {
                    notes.insert(0, format!("It brings back {old}."));
                }
                if let Some(at) = &row.revoked_at {
                    let reason = row.revoke_reason.as_deref().unwrap_or_default();
                    let what = if row.blocked { "Blocked" } else { "Withdrawn" };
                    notes.insert(0, format!("{what} since {}: {reason}", day_text(at)));
                }
                match action {
                    Action::Maintain => notes.insert(0, MAINTAIN_NOTE.into()),
                    Action::Switch | Action::OpenGame => notes.insert(0, maintenance_note(list)),
                    _ => {}
                }
                if row.outdated {
                    notes.insert(
                        0,
                        "Another release went live since. Drop this one and make a new one.".into(),
                    );
                }
                let writes = row.status == "candidate"
                    && !row.outdated
                    && (list.can_release || list.can_approve);
                let patch = writes.then(|| PatchNotes {
                    texts: languages(after)
                        .into_iter()
                        .map(|l| (l.into(), patch.text.get(l).cloned().unwrap_or_default()))
                        .collect(),
                    changes: public
                        .iter()
                        .map(|(id, change)| patch_line(*id, change, !patch.leave_out.contains(id)))
                        .collect(),
                });
                ReleaseReview {
                    title: format!("{} · {}", row.name(), status(list, row)),
                    summary: summary(class_name(&row.class), &row.reasons),
                    notes,
                    changes: changes(before.as_ref(), after)
                        .into_iter()
                        .map(|c| shown(c, true))
                        .collect(),
                    action,
                    action_ready: action != Action::None,
                    confirm: if matches!(action, Action::Live | Action::Switch) {
                        row.version.clone()
                    } else {
                        String::new()
                    },
                    asks: Asks {
                        minutes: action == Action::Maintain,
                        ..Asks::default()
                    },
                    more: more_steps(list, row),
                    patch,
                    ..ReleaseReview::default()
                }
            }
        }
    }

    /// The release on screen, ready to be sent.
    fn making(&self) -> Option<Making> {
        match self {
            Review::New {
                stage,
                leave_out,
                major,
                live_types,
            } => {
                let (candidate, built) = candidate(stage, leave_out, *live_types);
                let built = built.ok()?;
                Some(Making {
                    path: "/releases",
                    request: built.candidate_request(&candidate, stage, *major).ok()?,
                    built,
                })
            }
            Review::Restore { stage, old, row } => {
                let (restored, built) = restore(stage, old);
                let built = built.ok()?;
                Some(Making {
                    path: "/restores",
                    request: built.restore_request(&restored, row.id).ok()?,
                    built,
                })
            }
            _ => None,
        }
    }
}

/// The review of a release that isn't made yet.
fn made(
    built: Result<Built, StageError>,
    mut notes: Vec<String>,
    changes: Vec<ReleaseChange>,
) -> ReleaseReview {
    let (summary, problems) = match built {
        Ok(built) => {
            notes.extend(built.warnings.into_iter().map(|p| p.text));
            (summary(built.class.label(), &built.reasons), Vec::new())
        }
        Err(error) => (String::new(), problem_texts(error)),
    };
    ReleaseReview {
        title: String::new(),
        summary,
        action: Action::Make,
        action_ready: problems.is_empty(),
        problems,
        notes,
        changes,
        ..ReleaseReview::default()
    }
}

fn next_step(list: &ReleaseList, row: &ReleaseRow) -> Action {
    match row.status.as_str() {
        "live" if list.live != Some(row.id) && row.revoked_at.is_none() => Action::Restore,
        "candidate" if !row.outdated => Action::Approve,
        "approved" if !row.outdated => {
            if let Some(now) = in_maintenance(list, row) {
                if now.switched {
                    Action::OpenGame
                } else {
                    Action::Switch
                }
            } else if row.needs_test() && list.slot_of(row.id).is_none() {
                Action::Test
            } else if row.needs_maintenance() {
                Action::Maintain
            } else {
                Action::Live
            }
        }
        _ => Action::None,
    }
}

/// What else can be done with a release.
fn more_steps(list: &ReleaseList, row: &ReleaseRow) -> Vec<Action> {
    let mut steps = Vec::new();
    if !list.can_release {
        return steps;
    }
    match row.status.as_str() {
        "live" => {
            if row.revoked_at.is_none() {
                steps.push(Action::Withdraw);
            }
            if !row.blocked {
                steps.push(Action::Block);
            }
        }
        "candidate" | "approved" => steps.push(match in_maintenance(list, row) {
            Some(_) => Action::CancelMaintenance,
            None => Action::Drop,
        }),
        _ => {}
    }
    steps
}

/// The window side of the page.
pub trait ReleasesWindow: slint::ComponentHandle + 'static {
    fn show_state(&self, state: LoadState);
    fn show_error(&self, text: &str);
    /// `can` is whether the person can build dev, make a release, open the wiki, close the game and open it now.
    fn show_releases(&self, rows: Vec<ReleaseLine>, can: [bool; 5], note: &str);
    /// Opens the dialog, or fills it again. None closes it.
    fn show_review(&self, review: Option<ReleaseReview>);
    fn show_busy(&self, busy: bool);
    fn show_review_error(&self, text: &str);
    fn on_reload(&self, f: impl Fn() + 'static);
    fn on_open(&self, f: impl Fn(String) + 'static);
    fn on_new(&self, f: impl Fn() + 'static);
    fn on_build_dev(&self, f: impl Fn() + 'static);
    fn on_servers(&self, f: impl Fn() + 'static);
    fn on_blocks(&self, f: impl Fn() + 'static);
    fn on_close_game(&self, f: impl Fn() + 'static);
    fn on_open_game(&self, f: impl Fn() + 'static);
    /// Gets the line whose button was used.
    fn on_line(&self, f: impl Fn(String) + 'static);
    fn on_include(&self, f: impl Fn(String, bool) + 'static);
    fn on_major(&self, f: impl Fn(bool) + 'static);
    fn on_new_types(&self, f: impl Fn(bool) + 'static);
    fn on_act(&self, f: impl Fn(Answers) + 'static);
    /// Gets which of the other buttons was used.
    fn on_more(&self, f: impl Fn(usize) + 'static);
    fn on_open_wiki(&self, f: impl Fn() + 'static);
    /// Gets a language and what the patch notes say in it now.
    fn on_patch_text(&self, f: impl Fn(String, String) + 'static);
    /// Gets a record and whether the patch notes tell its changes.
    fn on_patch_change(&self, f: impl Fn(String, bool) + 'static);
    fn on_save_patch(&self, f: impl Fn() + 'static);
    fn on_cancel(&self, f: impl Fn() + 'static);
}

#[derive(Default)]
struct Shared {
    /// Counts the loads, so a late answer to an old one is dropped.
    generation: u64,
    list: ReleaseList,
    review: Option<Review>,
    busy: bool,
}

/// The releases page. Clones share the state.
pub struct Releases<W: ReleasesWindow> {
    ui: slint::Weak<W>,
    data: DataCell,
    shared: Arc<Mutex<Shared>>,
}

impl<W: ReleasesWindow> Clone for Releases<W> {
    fn clone(&self) -> Self {
        Self {
            ui: self.ui.clone(),
            data: self.data.clone(),
            shared: self.shared.clone(),
        }
    }
}

/// Wires the page's callbacks on `ui`. `data` is the session's slot, as the other pages use it.
pub fn wire<W: ReleasesWindow>(ui: &W, data: DataCell) -> Releases<W> {
    let page = Releases {
        ui: ui.as_weak(),
        data,
        shared: Arc::default(),
    };
    let p = page.clone();
    ui.on_reload(move || p.load());
    let p = page.clone();
    ui.on_open(move |id| p.open(id.parse().unwrap_or_default()));
    let p = page.clone();
    ui.on_new(move || p.new_release());
    let p = page.clone();
    ui.on_build_dev(move || p.build_dev());
    let p = page.clone();
    ui.on_servers(move || p.servers(None));
    let p = page.clone();
    ui.on_blocks(move || p.blocks(None));
    let p = page.clone();
    ui.on_close_game(move || p.show(Review::Close));
    let p = page.clone();
    ui.on_open_game(move || p.maintenance("maintenance/open", json!({}), None));
    let p = page.clone();
    ui.on_line(move |id| {
        let blocks = matches!(lock(&p.shared).review, Some(Review::Blocks(_)));
        if blocks {
            p.blocks(Some((format!("blocks/{id}/lift"), json!({}))));
        } else {
            p.servers(Some(id));
        }
    });
    let p = page.clone();
    ui.on_include(move |id, included| p.include(&id, included));
    let p = page.clone();
    ui.on_major(move |on| {
        if let Some(Review::New { major, .. }) = &mut lock(&p.shared).review {
            *major = on;
        }
    });
    let p = page.clone();
    ui.on_new_types(move |on| {
        p.change_review(|review| {
            if let Review::New { live_types, .. } = review {
                *live_types = !on;
            }
        });
    });
    let p = page.clone();
    ui.on_act(move |answers| p.act(answers));
    let p = page.clone();
    ui.on_more(move |index| p.more(index));
    let p = page.clone();
    ui.on_open_wiki(move || p.show_public());
    let p = page.clone();
    ui.on_patch_text(move |language, text| {
        if let Some(Review::View { patch, .. }) = &mut lock(&p.shared).review {
            if text.trim().is_empty() {
                patch.text.remove(&language);
            } else {
                patch.text.insert(language, text);
            }
        }
    });
    let p = page.clone();
    ui.on_patch_change(move |id, included| {
        let Ok(id) = Uuid::parse_str(&id) else { return };
        p.change_review(|review| {
            if let Review::View { patch, .. } = review {
                if included {
                    patch.leave_out.remove(&id);
                } else {
                    patch.leave_out.insert(id);
                }
            }
        });
    });
    let p = page.clone();
    ui.on_save_patch(move || p.save_patch());
    let p = page.clone();
    ui.on_cancel(move || p.close());
    page
}

fn show_list<W: ReleasesWindow>(ui: &W, list: &ReleaseList) {
    ui.show_state(if list.releases.is_empty() {
        LoadState::Empty
    } else {
        LoadState::Loaded
    });
    let note = [
        maintenance_note(list),
        dev_note(list),
        backup_note(list, today()),
    ]
    .join(" ");
    let released = list.can_release && list.live.is_some();
    let closed = list.maintenance.as_ref();
    let can = [
        list.can_build,
        list.can_make,
        released && list.opened.is_none(),
        released && closed.is_none(),
        released && closed.is_some_and(|m| m.release.is_none()),
    ];
    ui.show_releases(lines(list), can, note.trim());
}

/// Fetches the list, and the release `id` with what it was made on.
async fn view(
    api: &ApiClient,
    token: &str,
    id: i64,
) -> Result<(ReleaseList, Option<Review>), ClientError> {
    let list = api.game_releases(token).await?;
    let Some(row) = list.get(id).cloned() else {
        return Ok((list, None));
    };
    let after = api.game_release(token, id).await?;
    let before = match row.base_id {
        Some(base) => Some(api.game_release(token, base).await?),
        None => None,
    };
    let public = match &before {
        Some(before) if row.status == "candidate" => public_changes(before, &after),
        _ => Vec::new(),
    };
    let review = Review::View {
        patch: row.notes.clone(),
        row,
        before,
        after,
        public,
    };
    Ok((list, Some(review)))
}

impl<W: ReleasesWindow> Releases<W> {
    /// Runs `work`, then shows the list and the review it returns. The page is busy meanwhile.
    fn run<F, Fut>(&self, work: F)
    where
        F: FnOnce(Arc<ApiClient>, String) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<(ReleaseList, Option<Review>), ClientError>>,
    {
        let source: Option<Arc<DataSource>> = self.data.borrow().clone();
        let (Some(ui), Some(source)) = (self.ui.upgrade(), source) else {
            return;
        };
        let generation = {
            let mut s = lock(&self.shared);
            s.generation += 1;
            s.busy = true;
            s.generation
        };
        ui.show_busy(true);
        ui.show_error("");
        ui.show_review_error("");
        let shared = self.shared.clone();
        source.fetch(&self.ui, work, move |ui: &W, result| {
            let mut s = lock(&shared);
            if s.generation != generation {
                return;
            }
            s.busy = false;
            ui.show_busy(false);
            match result {
                Ok((list, review)) => {
                    show_list(ui, &list);
                    let shown = review.as_ref().map(|r| r.view(&list));
                    s.list = list;
                    s.review = review;
                    drop(s);
                    ui.show_review(shown);
                }
                Err(e) if s.review.is_some() => ui.show_review_error(&error_text(&e)),
                Err(e) => {
                    ui.show_state(LoadState::Error);
                    ui.show_error(&error_text(&e));
                }
            }
        });
    }

    pub fn load(&self) {
        if let Some(ui) = self.ui.upgrade() {
            ui.show_state(LoadState::Loading);
        }
        lock(&self.shared).review = None;
        self.run(|api, token| async move { Ok((api.game_releases(&token).await?, None)) });
    }

    fn open(&self, id: i64) {
        self.run(move |api, token| async move { view(&api, &token, id).await });
    }

    fn new_release(&self) {
        self.run(|api, token| async move {
            let list = api.game_releases(&token).await?;
            let review = Review::New {
                stage: api.game_stage(&token).await?,
                leave_out: BTreeSet::new(),
                major: false,
                live_types: false,
            };
            Ok((list, Some(review)))
        });
    }

    /// Compiles every draft that passes the checks, for the dev channel.
    fn build_dev(&self) {
        self.run(|api, token| async move {
            let (release, left_out) = api.game_stage(&token).await?.passing();
            let mut left_out: Vec<String> = left_out.into_iter().map(|p| p.text).collect();
            left_out.dedup();
            let failed = |text: String| ClientError::Protocol(text);
            // An error that no draft causes is in what is live, so no build can leave it out.
            if let Some(problem) = check(&release, None)
                .into_iter()
                .find(|p| p.severity == Severity::Error)
            {
                return Err(failed(problem.text));
            }
            let (compiled, packs) =
                pack_up(&release, &PackKind::GAME).map_err(|e| failed(e.to_string()))?;
            let request = dev_request(None, &release, &compiled, &packs);
            let name = api.submit_game_dev(&token, &packs, &request).await?;
            let list = api.game_releases(&token).await?;
            Ok((list, Some(Review::Dev { name, left_out })))
        });
    }

    /// Shows the running servers, after telling the one in `finish` to restart.
    fn servers(&self, finish: Option<String>) {
        self.run(|api, token| async move {
            if let Some(id) = finish {
                api.finish_game_server(&token, &id, FINISH_MINUTES).await?;
            }
            let list = api.game_releases(&token).await?;
            let servers = api.game_servers(&token).await?;
            Ok((list, Some(Review::Servers(servers))))
        });
    }

    /// Shows the blocks, after sending a change to them.
    fn blocks(&self, change: Option<(String, Value)>) {
        self.run(|api, token| async move {
            if let Some((path, body)) = change {
                api.game_emergency(&token, &path, body).await?;
            }
            let list = api.game_releases(&token).await?;
            let blocks = api.game_blocks(&token).await?;
            Ok((list, Some(Review::Blocks(blocks))))
        });
    }

    /// Takes a step of the maintenance, then shows the release `then`.
    fn maintenance(&self, path: &'static str, body: Value, then: Option<i64>) {
        // The new version becomes public when the game opens, so its files have to be there.
        let copies =
            then.filter(|_| path == "maintenance" && lock(&self.shared).list.opened.is_some());
        self.run(move |api, token| async move {
            if let Some(id) = copies {
                api.copy_game_files(&token, id).await?;
            }
            api.game_emergency(&token, path, body).await?;
            match then {
                Some(id) => view(&api, &token, id).await,
                None => Ok((api.game_releases(&token).await?, None)),
            }
        });
    }

    /// Asks why a release is withdrawn or blocked, and shows who plays it.
    fn ask_stop(&self, row: ReleaseRow, block: bool) {
        self.run(move |api, token| async move {
            let list = api.game_releases(&token).await?;
            let servers = api.game_servers(&token).await?.servers;
            let review = Review::Stop {
                row,
                block,
                servers,
            };
            Ok((list, Some(review)))
        });
    }

    fn stop(&self, answers: Answers) {
        let (row, block) = match &lock(&self.shared).review {
            Some(Review::Stop { row, block, .. }) => (row.clone(), *block),
            _ => return,
        };
        let Some(minutes) = (if block {
            Some(0)
        } else {
            self.minutes(&answers)
        }) else {
            return;
        };
        self.run(move |api, token| async move {
            if block {
                let body = json!({ "release": row.id, "reason": answers.reason });
                api.game_emergency(&token, "blocks", body).await?;
            } else {
                let body = json!({ "minutes": minutes, "reason": answers.reason });
                api.step_game_release(&token, row.id, "revoke", body)
                    .await?;
            }
            view(&api, &token, row.id).await
        });
    }

    /// The minutes that were filled in. Says what is wrong with them otherwise.
    fn minutes(&self, answers: &Answers) -> Option<u32> {
        let minutes = answers.minutes.trim().parse().ok();
        if let (None, Some(ui)) = (minutes, self.ui.upgrade()) {
            ui.show_review_error("Give the minutes as a whole number.");
        }
        minutes
    }

    /// Opens the dialog with something that needs no request.
    fn show(&self, review: Review) {
        let Some(ui) = self.ui.upgrade() else { return };
        let shown = {
            let mut s = lock(&self.shared);
            let shown = review.view(&s.list);
            s.review = Some(review);
            shown
        };
        ui.show_review_error("");
        ui.show_review(Some(shown));
    }

    /// Takes the step of one of the dialog's other buttons.
    fn more(&self, index: usize) {
        let Some(row) = self.row() else { return };
        let step = more_steps(&lock(&self.shared).list, &row)
            .get(index)
            .copied();
        match step {
            Some(Action::Drop) => self.step("drop"),
            Some(Action::Withdraw) => self.ask_stop(row, false),
            Some(Action::Block) => self.ask_stop(row, true),
            Some(Action::CancelMaintenance) => {
                self.maintenance("maintenance/cancel", json!({}), Some(row.id));
            }
            _ => {}
        }
    }

    fn include(&self, id: &str, included: bool) {
        let Ok(id) = Uuid::parse_str(id) else { return };
        self.change_review(|review| {
            if let Review::New { leave_out, .. } = review {
                if included {
                    leave_out.remove(&id);
                } else {
                    leave_out.insert(id);
                }
            }
        });
    }

    /// Changes the release on screen, and shows what it holds now.
    fn change_review(&self, f: impl FnOnce(&mut Review)) {
        let Some(ui) = self.ui.upgrade() else { return };
        let shown = {
            let mut guard = lock(&self.shared);
            let s = &mut *guard;
            let Some(review) = &mut s.review else { return };
            f(review);
            review.view(&s.list)
        };
        ui.show_review(Some(shown));
    }

    /// Takes the step of the dialog's main button.
    fn act(&self, answers: Answers) {
        let (action, making) = {
            let s = lock(&self.shared);
            match s.review.as_ref().filter(|_| !s.busy) {
                None => return,
                Some(Review::View { row, .. }) => (next_step(&s.list, row), None),
                Some(Review::Open { .. }) => (Action::Open, None),
                Some(Review::Blocks(_)) => (Action::BlockRecord, None),
                Some(Review::Close) => (Action::Maintain, None),
                Some(Review::Stop { .. }) => (Action::Withdraw, None),
                Some(review) => (Action::Make, review.making()),
            }
        };
        match action {
            Action::None => {}
            Action::Make => {
                let Some(making) = making else { return };
                self.run(move |api, token| async move {
                    let (path, packs) = (making.path, &making.built.packs);
                    let id = api
                        .submit_game_release(&token, path, packs, &making.request)
                        .await?;
                    view(&api, &token, id).await
                });
            }
            Action::Approve => self.step("approve"),
            Action::Test => self.step("test"),
            Action::Live => self.step("live"),
            Action::Restore => self.bring_back(),
            Action::Open => self.open_wiki(),
            Action::Maintain => {
                let Some(minutes) = self.minutes(&answers) else {
                    return;
                };
                let id = self.row().map(|row| row.id);
                let body = json!({ "release": id, "minutes": minutes });
                self.maintenance("maintenance", body, id);
            }
            Action::Switch => {
                let Some(row) = self.row() else { return };
                let body = json!({ "version": row.version });
                self.maintenance("maintenance/switch", body, Some(row.id));
            }
            Action::OpenGame => {
                let id = self.row().map(|row| row.id);
                self.maintenance("maintenance/open", json!({}), id);
            }
            Action::BlockRecord => {
                let body = json!({ "record": answers.key.trim(), "reason": answers.reason });
                self.blocks(Some(("blocks".into(), body)));
            }
            Action::Withdraw | Action::Block => self.stop(answers),
            // These are never the main button.
            Action::Drop | Action::CancelMaintenance => {}
        }
    }

    /// Shows everything that opening the wiki makes public.
    fn show_public(&self) {
        self.run(|api, token| async move {
            let list = api.game_releases(&token).await?;
            let Some(row) = list.live.and_then(|id| list.get(id)) else {
                return Ok((list, None));
            };
            let (id, version) = (row.id, row.version.clone());
            let release = api.game_release(&token, id).await?;
            let names = release.public_names().into_iter();
            let names = names.map(|(kind, names)| {
                let label = format!("{kind} ({})", names.len());
                (label, names.join(", "))
            });
            let names = names.collect();
            Ok((list, Some(Review::Open { id, version, names })))
        });
    }

    fn open_wiki(&self) {
        let (id, version) = match &lock(&self.shared).review {
            Some(Review::Open { id, version, .. }) => (*id, version.clone()),
            _ => return,
        };
        self.run(move |api, token| async move {
            api.copy_game_files(&token, id).await?;
            api.open_game_wiki(&token, &version).await?;
            Ok((api.game_releases(&token).await?, None))
        });
    }

    /// The patch notes on screen, when they aren't saved yet.
    fn new_patch(&self) -> Option<Notes> {
        match &lock(&self.shared).review {
            Some(Review::View { row, patch, .. }) if *patch != row.notes => Some(patch.clone()),
            _ => None,
        }
    }

    fn save_patch(&self) {
        let (Some(row), Some(patch)) = (self.row(), self.new_patch()) else {
            return;
        };
        self.run(move |api, token| async move {
            api.save_game_notes(&token, row.id, &patch).await?;
            view(&api, &token, row.id).await
        });
    }

    fn row(&self) -> Option<ReleaseRow> {
        let s = lock(&self.shared);
        match s.review.as_ref().filter(|_| !s.busy)? {
            Review::View { row, .. } => Some(row.clone()),
            _ => None,
        }
    }

    fn step(&self, step: &'static str) {
        let Some(row) = self.row() else { return };
        // Going live asks for the version. The dialog enables its button only once the person typed it.
        let body = json!({ "version": row.version, "slot": row.slot() });
        // The patch notes are approved with the release, so they are saved first.
        let patch = self.new_patch().filter(|_| step == "approve");
        let copies = step == "live" && lock(&self.shared).list.opened.is_some();
        self.run(move |api, token| async move {
            if let Some(patch) = patch {
                api.save_game_notes(&token, row.id, &patch).await?;
            }
            if copies {
                api.copy_game_files(&token, row.id).await?;
            }
            api.step_game_release(&token, row.id, step, body).await?;
            view(&api, &token, row.id).await
        });
    }

    fn bring_back(&self) {
        let Some(row) = self.row() else { return };
        self.run(move |api, token| async move {
            let list = api.game_releases(&token).await?;
            let old = api.game_release(&token, row.id).await?;
            let stage = api.game_stage(&token).await?;
            Ok((list, Some(Review::Restore { stage, old, row })))
        });
    }

    fn close(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let busy = {
            let mut s = lock(&self.shared);
            s.review = None;
            s.busy
        };
        ui.show_review(None);
        // Whatever is still on its way must not open the dialog again, so its answer is dropped for a fresh list.
        if busy {
            self.load();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: i64, version: &str, status: &str, class: &str) -> ReleaseRow {
        serde_json::from_value(json!({
            "id": id, "version": version, "rc": 1, "status": status, "class": class, "reasons": [], "base_id": null,
            "restores": null, "records": 1, "outdated": false, "created_at": "2026-12-23T10:00:00.000Z", "created_by": "Ada", "notes": {},
            "blocked": false,
        }))
        .unwrap()
    }

    fn list(releases: Vec<ReleaseRow>) -> ReleaseList {
        ReleaseList {
            live: Some(2),
            can_release: true,
            can_make: true,
            releases,
            ..ReleaseList::default()
        }
    }

    #[test]
    fn each_release_offers_its_next_step() {
        let mut list = list(vec![]);
        let step = |list: &ReleaseList, row: &ReleaseRow| next_step(list, row);
        assert_eq!(
            step(&list, &row(1, "0.1.0", "live", "game")),
            Action::Restore
        );
        assert_eq!(step(&list, &row(2, "0.1.1", "live", "data")), Action::None);
        let mut next = row(3, "0.1.2", "candidate", "data");
        assert_eq!(step(&list, &next), Action::Approve);
        next.status = "approved".into();
        assert_eq!(step(&list, &next), Action::Test);
        assert_eq!(next.slot(), "hotfix");
        list.hotfix = Some(3);
        assert_eq!(step(&list, &next), Action::Live);
        next.outdated = true;
        assert_eq!(step(&list, &next), Action::None);
        assert_eq!(
            step(&list, &row(4, "0.1.2", "approved", "text")),
            Action::Live
        );
    }

    #[test]
    fn a_game_update_goes_live_in_maintenance() {
        let mut list = list(vec![]);
        let mut next = row(3, "0.2.0", "approved", "game");
        next.base_id = Some(2);
        list.next = Some(3);
        assert_eq!(next_step(&list, &next), Action::Maintain);
        assert_eq!(more_steps(&list, &next), [Action::Drop]);
        list.releases.push(next.clone());
        let mut now = Maintenance {
            release: Some(3),
            switched: false,
            minutes_left: 4,
        };
        list.maintenance = Some(now.clone());
        assert_eq!(next_step(&list, &next), Action::Switch);
        assert_eq!(more_steps(&list, &next), [Action::CancelMaintenance]);
        assert_eq!(
            maintenance_note(&list),
            "The game is closed for 0.2.0. The running servers stop within 4 minutes."
        );
        now.switched = true;
        list.maintenance = Some(now);
        assert_eq!(next_step(&list, &next), Action::OpenGame);
    }

    #[test]
    fn a_withdrawn_release_can_only_be_blocked() {
        let list = list(vec![]);
        let mut old = row(1, "0.1.0", "live", "data");
        assert_eq!(more_steps(&list, &old), [Action::Withdraw, Action::Block]);
        old.revoked_at = Some("2026-12-24T10:00:00.000Z".into());
        assert_eq!(status(&list, &old), "Withdrawn");
        assert_eq!(next_step(&list, &old), Action::None);
        assert_eq!(more_steps(&list, &old), [Action::Block]);
        old.blocked = true;
        assert_eq!(status(&list, &old), "Blocked");
        assert_eq!(more_steps(&list, &old), []);
    }

    #[test]
    fn a_server_reads_plainly() {
        let mut server: GameServer = serde_json::from_value(json!({
            "id": "s1", "environment": "test", "channel": "next", "label": "Test 1", "build": "0.1.0", "release": "0.1.1",
            "players": 1, "fallback": false, "finishing": false, "finish_by": null, "silent": false,
        }))
        .unwrap();
        let line = server_line(&server, true);
        assert_eq!(line.title, "Test 1 (test, next) plays 0.1.1");
        assert_eq!(line.details, "1 player.\nIts build was made with 0.1.0.");
        assert!(line.included && !server_line(&server, false).included);
        server.finish_by = Some(1);
        assert!(!server_line(&server, true).included, "it was told already");
    }

    #[test]
    fn a_patch_note_reads_plainly() {
        let change = json!({ "type": "Item", "en": { "name": "Apple", "kind": "changed", "text": true, "facts": [
            ["Cap", "42", "43"], ["Rarity", null, "Rare"], ["Found in", "Orchard", null],
        ] } });
        let line = patch_line(Uuid::nil(), &change, true);
        assert_eq!((line.kind, line.title.as_str()), ("Changed", "Apple"));
        assert_eq!(
            line.details,
            "Cap: 42 → 43\nRarity: Rare (was empty)\nFound in: empty (was Orchard)\nIts text or picture changed."
        );
    }

    #[test]
    fn an_old_backup_warns() {
        let mut list = list(vec![row(1, "0.1.0", "live", "game")]);
        let today = Date::new(2026, 12, 23).unwrap();
        assert!(backup_note(&list, today).starts_with("There is no full backup yet."));
        list.last_backup = Some("2026-12-16T09:00:00.000Z".into());
        assert_eq!(backup_note(&list, today), "");
        list.last_backup = Some("2026-12-15T09:00:00.000Z".into());
        assert!(
            backup_note(&list, today).starts_with("The last full backup is from 15 December 2026.")
        );
    }

    #[test]
    fn the_list_reads_plainly() {
        let shown = lines(&list(vec![
            row(3, "0.1.2", "candidate", "text"),
            row(2, "0.1.1", "live", "data"),
        ]));
        assert_eq!(
            (shown[0].name.as_str(), shown[0].status.as_str()),
            ("0.1.2-rc.1", "To review")
        );
        assert_eq!(
            (shown[1].name.as_str(), shown[1].status.as_str()),
            ("0.1.1", "Live")
        );
        assert_eq!(
            (shown[0].class.as_str(), shown[0].made_on.as_str()),
            ("Text fix", "23 December 2026")
        );
    }
}
