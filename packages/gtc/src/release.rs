//! `gtc release`, its steps, `gtc restore` and `gtc backup`.

use crate::files::{Project, write};
use crate::pull::save_images;
use crate::report;
use crate::server::Server;
use anyhow::{Context, Result, bail};
use game_content::{
    Built, ChangeKind, Record, Release, ReleaseClass, ReleaseList, ReleaseRow, StageError, build,
    changed_types, changes, web_parts,
};
use serde_json::json;
use std::collections::BTreeSet;
use std::path::Path;

pub fn list(project: &Project) -> Result<()> {
    let all = Server::new(project)?.releases()?;
    for release in &all.releases {
        println!("{}", line(release, &all));
    }
    if let Some(dev) = &all.dev {
        println!("dev has {}, from {}", dev.release, dev.created_at);
    }
    match &all.last_backup {
        Some(at) => println!("last full backup: {at}"),
        None => println!("there is no full backup yet"),
    }
    Ok(())
}

pub fn find<'a>(all: &'a ReleaseList, name: &str) -> Result<&'a ReleaseRow> {
    all.find(name)
        .with_context(|| format!("there is no release {name}"))
}

fn line(release: &ReleaseRow, all: &ReleaseList) -> String {
    let class = ReleaseClass::from_name(&release.class).map_or("", ReleaseClass::label);
    let mut words = vec![release.name(), class.to_string()];
    words.push(match release.records {
        1 => "1 record".into(),
        n => format!("{n} records"),
    });
    if let Some(old) = &release.restores {
        words.push(format!("brings back {old}"));
    }
    if Some(release.id) == all.live {
        words.push("live now".into());
    } else if release.status == "live" {
        words.push("live before".into());
    } else {
        words.push(release.status.clone());
        if release.outdated {
            words.push("outdated".into());
        }
    }
    if release.blocked {
        words.push("blocked".into());
    } else if release.revoked_at.is_some() {
        words.push("withdrawn".into());
    }
    if let Some(slot) = all.slot_of(release.id) {
        words.push(format!("in the {slot} test slot"));
    }
    words.join(", ")
}

fn built(result: Result<Built, StageError>) -> Result<Built> {
    match result {
        Err(StageError::Problems(problems)) => {
            report(&problems)?;
            bail!("the release has problems")
        }
        other => {
            let built = other?;
            report(&built.warnings)?;
            Ok(built)
        }
    }
}

/// Prints what changes between two releases.
fn show(before: Option<&Release>, after: &Release, built: &Built) {
    println!("{}: {}", built.class.label(), built.reasons.join(", "));
    let types = changed_types(before, after);
    if !types.is_empty() {
        println!("types changed: {}", types.join(", "));
    }
    for change in changes(before, after) {
        let kind = match change.kind {
            ChangeKind::New => "new",
            ChangeKind::Changed => "changed",
            ChangeKind::Retired => "retired",
            ChangeKind::Returned => "returned",
        };
        println!("  {kind}  {} ({})", change.name, change.key);
        if change.kind != ChangeKind::New {
            for field in &change.fields {
                println!(
                    "    {}: {:?} -> {:?}",
                    field.label, field.before, field.after
                );
            }
        }
        if !change.now_public.is_empty() {
            println!("    becomes public: {}", change.now_public.join(", "));
        }
    }
}

pub fn candidate(project: &Project, options: &[&str]) -> Result<()> {
    let (mut major, mut live_types, mut leave_out) = (false, false, BTreeSet::new());
    let mut options = options.iter();
    while let Some(option) = options.next() {
        match *option {
            "--major" => major = true,
            "--live-types" => live_types = true,
            "--leave-out" => {
                leave_out.insert(*options.next().context("--leave-out needs a key")?);
            }
            other => bail!("unknown option {other}"),
        }
    }
    let server = Server::new(project)?;
    let stage = server.stage()?;
    let ids = leave_out
        .iter()
        .map(|key| {
            let draft = stage.drafts.values().find(|d| d.record.key == *key);
            draft
                .map(|d| d.record.id)
                .with_context(|| format!("there is no draft {key}"))
        })
        .collect::<Result<BTreeSet<_>>>()?;
    let next = stage.candidate(&ids, live_types);
    for key in &next.waiting {
        eprintln!("left out: {key} has values that only the uploaded types know");
    }
    let built = built(build(stage.live(), &next.release, next.needs_build, None))?;
    show(stage.live(), &next.release, &built);
    let request = built.candidate_request(&next, &stage, major)?;
    let name = server.submit("/releases", &built.packs, &request)?;
    println!("made {name}");
    Ok(())
}

pub fn step(project: &Project, step: &str, name: &str) -> Result<()> {
    let server = Server::new(project)?;
    let releases = server.releases()?;
    let release = find(&releases, name)?;
    server.step(release.id, step, &json!({ "slot": release.slot() }))?;
    println!(
        "{} {}",
        release.candidate_name(),
        match step {
            "approve" => "is approved".into(),
            "test" => format!("is in the {} test slot", release.slot()),
            _ => "is dropped".to_string(),
        }
    );
    Ok(())
}

pub fn live(project: &Project, name: &str, version: &str) -> Result<()> {
    let server = Server::new(project)?;
    let releases = server.releases()?;
    let release = find(&releases, name)?;
    if release.needs_maintenance() {
        bail!(
            "{name} needs a new build of the game. Put it live in Space, which closes the game for it"
        );
    }
    if releases.opened.is_some() {
        copy_files(&server, release.id)?;
    }
    server.step(release.id, "live", &json!({ "version": version }))?;
    println!("{version} is live");
    Ok(())
}

/// Copies the public files of a release that aren't public yet, some at a time.
fn copy_files(server: &Server, id: i64) -> Result<()> {
    loop {
        match server.copy_files(id)? {
            0 => return Ok(()),
            left => println!("{left} public files left"),
        }
    }
}

/// Lists everything anyone could read, and opens the wiki once the live version is typed.
pub fn open(project: &Project, version: Option<&str>) -> Result<()> {
    let server = Server::new(project)?;
    let releases = server.releases()?;
    let live = releases.live.context("nothing is live yet")?;
    let release = server.release(live)?;
    for (kind, names) in release.public_names() {
        println!("{kind} ({}): {}", names.len(), names.join(", "));
    }
    let Some(version) = version else {
        println!(
            "nothing is opened yet. Read the list, then give the live version to open the wiki"
        );
        return Ok(());
    };
    copy_files(&server, live)?;
    server.open(version)?;
    println!("the wiki is open, with {version}");
    Ok(())
}

pub fn close(project: &Project) -> Result<()> {
    Server::new(project)?.close()?;
    println!("the wiki is closed");
    Ok(())
}

pub fn restore(project: &Project, version: &str) -> Result<()> {
    let server = Server::new(project)?;
    let releases = server.releases()?;
    let old = find(&releases, version)?;
    let contents = server.release(old.id)?;
    let stage = server.stage()?;
    let restored = stage.restore(&contents);
    let built = built(build(
        stage.live(),
        &restored.release,
        false,
        Some(&contents),
    ))?;
    show(stage.live(), &restored.release, &built);
    for note in &restored.notes {
        println!("note: {note}");
    }
    let request = built.restore_request(&restored, old.id)?;
    let name = server.submit("/restores", &built.packs, &request)?;
    println!("made {name}, which brings back {version}");
    Ok(())
}

/// Saves every table, pack and image in a new folder. `scripts/restore-game-content.ts` in the website's repository puts it back.
pub fn backup(project: &Project, folder: &str) -> Result<()> {
    let folder = Path::new(folder);
    if folder.exists() {
        bail!("{} already exists; choose a new folder", folder.display());
    }
    let server = Server::new(project)?;
    let (mut packs, mut images) = (BTreeSet::new(), BTreeSet::new());
    // The uploaded types first, then the set of each release.
    let (mut types, mut records) = (vec![Release::default()], Vec::<Record>::new());
    let mut count = 0;
    for table in server.export_tables()? {
        let rows = server.export_table(&table)?;
        count += rows.len();
        for row in &rows {
            for name in [
                "server_pack",
                "client_pack",
                "rules_pack",
                "public_pack",
                "staff_pack",
                "web_pack",
            ] {
                packs.extend(row[name].as_str().map(str::to_string));
            }
            let Some(body) = row["body"].as_str() else {
                continue;
            };
            match table.as_str() {
                "gc_types" => types[0].types.push(serde_json::from_str(body)?),
                "gc_type_sets" => types.push(Release {
                    types: serde_json::from_str(body)?,
                    ..Release::default()
                }),
                "gc_drafts" | "gc_revisions" => records.push(serde_json::from_str(body)?),
                _ => {}
            }
        }
        write(
            &folder.join(format!("{table}.json")),
            &serde_json::to_string_pretty(&rows)?,
        )?;
    }
    let mut left: Vec<String> = packs.iter().cloned().collect();
    while let Some(hash) = left.pop() {
        let text = server.pack(&hash)?;
        // The list of the website's files names the parts they are in.
        let parts = web_parts(&text)?.into_iter();
        left.extend(parts.filter(|part| packs.insert(part.clone())));
        write(&folder.join("packs").join(format!("{hash}.json")), &text)?;
    }
    for record in &records {
        // An image can belong to a field of an older version of the type.
        for release in &types {
            images.extend(release.images_of(record).into_iter().map(str::to_string));
        }
    }
    save_images(&server, &folder.join("images"), &images)?;
    server.note_backup()?;
    println!(
        "saved {count} rows, {} packs and {} images in {}",
        packs.len(),
        images.len(),
        folder.display()
    );
    Ok(())
}
