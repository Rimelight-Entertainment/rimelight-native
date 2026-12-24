//! `gtc pull` and `gtc check`.

use crate::files::{Project, image_name, read, write};
use crate::report;
use crate::server::Server;
use anyhow::{Context, Result, bail};
use game_content::{
    Compiled, PackKind, Packed, Release, canonical, check as find_problems, cpp, moved, pack_up,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

const LOCK: &str = "content.lock";
/// What the game loads. The rules pack stays on the server.
const BAKED: [PackKind; 2] = [PackKind::Server, PackKind::Client];

/// Which content the repository uses. The game sends `release` to the API with every call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Lock {
    release: String,
    compiler: String,
    content_hash: String,
    server_fingerprint: String,
    client_fingerprint: String,
    server_pack: String,
    client_pack: String,
}

/// Fetches a release, or the drafts, and writes the packs, the lock file, the generated code and the images. `from` is `drafts`, `live`,
/// `hotfix`, `next` or the name of a release.
pub fn pull(project: &Project, from: &str) -> Result<()> {
    let server = Server::new(project)?;
    let (release, name) = if from == "drafts" {
        (drafts(&server)?, None)
    } else {
        let releases = server.releases()?;
        let listed = crate::release::find(&releases, from)?;
        (server.release(listed.id)?, Some(listed.name()))
    };
    // The code is generated from the files here, so they must be the types the content was made with.
    let types = moved(project.types()?);
    if types.len() != release.types.len()
        || types.iter().any(|t| release.type_by_id(t.id) != Some(t))
    {
        match from {
            "drafts" => {
                bail!("the type files differ from the ones in Space; run gtc types push first")
            }
            _ => bail!("the type files here aren't the ones {from} was made with"),
        }
    }
    let (compiled, packs) = pack_up(&release, &PackKind::GAME)?;
    let images = release.images();
    let name = match name {
        Some(name) => name,
        None => server.register_build(Some(&branch(project)), &release, &compiled, &packs)?,
    };
    let folder = project.path(&project.config.packs);
    for pack in packs.iter().filter(|p| BAKED.contains(&p.kind)) {
        write(
            &folder.join(format!("{}.json", pack.kind.name())),
            &pack.text,
        )?;
    }
    write(
        &folder.join(LOCK),
        &canonical::to_pretty(&lock(name.clone(), &compiled, &packs))?,
    )?;
    let changed = write_code(project, &release)?;
    let new_images = save_images(&server, &project.path(&project.config.images), &images)?;
    println!(
        "pulled {name}: {} records, {changed} code files changed, {new_images} new images",
        release.records.len()
    );
    Ok(())
}

/// Live with every draft that passes the checks. Those left out are printed with the reason.
fn drafts(server: &Server) -> Result<Release> {
    let (release, left_out) = server.stage()?.passing();
    for problem in &left_out {
        eprintln!("left out: {}", problem.text);
    }
    report(&find_problems(&release, None))?;
    Ok(release)
}

/// Builds the drafts for the dev channel. Nothing in the repository changes.
pub fn build_dev(project: &Project) -> Result<()> {
    let server = Server::new(project)?;
    let release = drafts(&server)?;
    let (compiled, packs) = pack_up(&release, &PackKind::GAME)?;
    let name = server.register_build(None, &release, &compiled, &packs)?;
    println!("dev has {name}: {} records", release.records.len());
    Ok(())
}

/// Registers the build that is made from what is here, so that it may play on live. The checks run again first, because the
/// build has exactly these files in it.
pub fn register(project: &Project) -> Result<()> {
    check(project)?;
    let lock = read_lock(project)?;
    Server::new(project)?.register_game_build(&json!({
        "release": lock.release,
        "server_fingerprint": lock.server_fingerprint,
        "client_fingerprint": lock.client_fingerprint,
    }))?;
    println!("builds made with {} may play on live", lock.release);
    Ok(())
}

fn read_lock(project: &Project) -> Result<Lock> {
    let path = project.path(&project.config.packs).join(LOCK);
    serde_json::from_str(&read(&path)?).context("in content.lock")
}

/// Prints the build that each Git branch uses.
pub fn pins(project: &Project) -> Result<()> {
    for pin in Server::new(project)?.pins()? {
        let text = |name: &str| pin[name].as_str().unwrap_or("?").to_string();
        println!(
            "{}: {}, {} by {}",
            text("branch"),
            text("release"),
            text("created_at"),
            text("created_by")
        );
    }
    Ok(())
}

/// Forgets the builds of a branch that is gone.
pub fn remove_pin(project: &Project, branch: &str) -> Result<()> {
    Server::new(project)?.remove_pin(branch)?;
    println!("{branch} has no build any more");
    Ok(())
}

/// Downloads the images that aren't in `folder` yet. Returns how many there were.
pub fn save_images(server: &Server, folder: &Path, images: &BTreeSet<String>) -> Result<usize> {
    fs::create_dir_all(folder)?;
    let here: BTreeSet<String> = fs::read_dir(folder)?
        .filter_map(|entry| {
            Some(
                entry
                    .ok()?
                    .path()
                    .file_stem()?
                    .to_string_lossy()
                    .into_owned(),
            )
        })
        .collect();
    let mut count = 0;
    for hash in images.difference(&here) {
        let bytes = server.image(hash)?;
        fs::write(folder.join(image_name(hash, &bytes)), bytes)?;
        count += 1;
    }
    Ok(count)
}

fn lock(release: String, compiled: &Compiled, packs: &[Packed]) -> Lock {
    Lock {
        release,
        compiler: env!("CARGO_PKG_VERSION").to_string(),
        content_hash: compiled.content_hash.clone(),
        server_fingerprint: compiled.server_fingerprint.clone(),
        client_fingerprint: compiled.client_fingerprint.clone(),
        server_pack: packs[0].hash.clone(),
        client_pack: packs[1].hash.clone(),
    }
}

fn branch(project: &Project) -> String {
    Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .current_dir(&project.root)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|| "none".into())
}

fn code_path(project: &Project, name: &str) -> std::path::PathBuf {
    let folder = if name.ends_with(".h") {
        &project.config.headers
    } else {
        &project.config.sources
    };
    project.path(folder).join(name)
}

/// Writes the generated code, and removes generated files of types that are gone. Returns how many files changed.
fn write_code(project: &Project, release: &Release) -> Result<usize> {
    let files = cpp::generate(release)?;
    let mut changed = 0;
    for (name, text) in &files {
        changed += usize::from(write(&code_path(project, name), text)?);
    }
    for folder in [&project.config.headers, &project.config.sources] {
        for entry in fs::read_dir(project.path(folder))? {
            let path = entry?.path();
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if !files.contains_key(name.as_ref())
                && read(&path).is_ok_and(|t| t.starts_with("// Generated by gtc "))
            {
                fs::remove_file(&path)?;
                changed += 1;
            }
        }
    }
    Ok(changed)
}

/// The packs match the lock file, and the generated code matches the type files. The constants come from the records, which
/// aren't here, so for that file only the fingerprints are checked.
pub fn check(project: &Project) -> Result<()> {
    let types = moved(project.types()?);
    let folder = project.path(&project.config.packs);
    let lock = read_lock(project)?;
    for (kind, hash) in BAKED
        .into_iter()
        .zip([&lock.server_pack, &lock.client_pack])
    {
        let name = format!("{}.json", kind.name());
        if &canonical::sha256(read(&folder.join(&name))?.as_bytes()) != hash {
            bail!("{name} doesn't match content.lock; run gtc pull");
        }
    }
    let release = Release {
        types,
        ..Release::default()
    };
    for (name, text) in cpp::generate(&release)? {
        if name != "GTContentIds.h" && read(&code_path(project, &name)).ok() != Some(text) {
            bail!("{name} doesn't match the type files; run gtc types push, then gtc pull");
        }
    }
    let ids = read(&code_path(project, "GTContentIds.h"))?;
    if !ids.contains(&lock.server_fingerprint) || !ids.contains(&lock.client_fingerprint) {
        bail!("the generated code is for other content than content.lock; run gtc pull");
    }
    println!("content {} is fine", lock.release);
    Ok(())
}
