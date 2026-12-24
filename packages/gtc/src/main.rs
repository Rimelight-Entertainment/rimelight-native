//! `gtc`, the game content tool. Run it anywhere inside a game's repository; it reads `gtc.toml` there.

mod files;
mod import;
mod pull;
mod release;
mod server;

use anyhow::{Result, bail};
use files::Project;
use game_content::{Problem, Release, Severity, check};

const HELP: &str = "\
gtc: game content tool

  gtc types check         Check the type files, and give new types, fields and options their ids
  gtc types push          Check the type files, move values into the fields that replace theirs, and upload the types to
                          Space as a draft
  gtc import <file.json>  Create or change drafts from a file. It can run again; what didn't change stays as it is
  gtc pull [release]      Fetch a release, and write the packs, the lock file and the generated code. The release is
                          drafts (the default), live, hotfix, next, or a name such as 0.4.0-rc.1
  gtc build dev           Build the drafts for the dev channel, without changing anything here
  gtc build register      Let the build made from what is here play on live. Its release has to be approved first
  gtc pins                List the build that each Git branch uses
  gtc pins remove <branch>
                          Forget the builds of a branch that is gone
  gtc check               Check that the generated code and packs match the type files and the lock file

  gtc releases            List the releases and candidates
  gtc release [--major] [--live-types] [--leave-out <key>]...
                          Make a candidate from the ready drafts, and show what it changes. With --live-types, changed
                          type files wait for a later release
  gtc approve <release>   Approve a candidate
  gtc test <release>      Put an approved candidate in its test slot: next when it needs a new build, or hotfix
  gtc live <release> <version>
                          Put a release live. Type the version number to confirm. Game updates go live in Space
  gtc restore <version>   Make a release that brings back an older version
  gtc drop <release>      Give up a candidate
  gtc open [<version>]    List everything the wiki would make public. With the live version, open it
  gtc close               Close the wiki
  gtc backup <folder>     Save a full export in a new folder

The server and folders are set in gtc.toml. GTC_SERVER overrides the server, and GTC_TOKEN is your Space session.
";

fn main() {
    if let Err(error) = run() {
        eprintln!("error: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["types", "check"] => {
            let project = Project::find()?;
            let types = checked_types(&project)?;
            println!("{} types are fine", types.len());
        }
        ["types", "push"] => {
            let project = Project::find()?;
            let types = checked_types(&project)?;
            import::push_types(&server::Server::new(&project)?, &types)?;
        }
        ["import", file] => import::import(&Project::find()?, file)?,
        ["pull"] => pull::pull(&Project::find()?, "drafts")?,
        ["pull", from] => pull::pull(&Project::find()?, from)?,
        ["build", "dev"] => pull::build_dev(&Project::find()?)?,
        ["build", "register"] => pull::register(&Project::find()?)?,
        ["pins"] => pull::pins(&Project::find()?)?,
        ["pins", "remove", branch] => pull::remove_pin(&Project::find()?, branch)?,
        ["releases"] => release::list(&Project::find()?)?,
        ["release", options @ ..] => release::candidate(&Project::find()?, options)?,
        [step @ ("approve" | "test" | "drop"), name] => {
            release::step(&Project::find()?, step, name)?;
        }
        ["live", name, version] => release::live(&Project::find()?, name, version)?,
        ["restore", version] => release::restore(&Project::find()?, version)?,
        ["open"] => release::open(&Project::find()?, None)?,
        ["open", version] => release::open(&Project::find()?, Some(version))?,
        ["close"] => release::close(&Project::find()?)?,
        ["backup", folder] => release::backup(&Project::find()?, folder)?,
        ["check"] => pull::check(&Project::find()?)?,
        [] | ["help" | "--help" | "-h"] => print!("{HELP}"),
        _ => bail!("unknown command \"{}\"\n\n{HELP}", args.join(" ")),
    }
    Ok(())
}

fn checked_types(project: &Project) -> Result<Vec<game_content::TypeDef>> {
    project.write_missing_ids()?;
    let types = project.types()?;
    let release = Release {
        types: types.clone(),
        ..Release::default()
    };
    report(&check(&release, None))?;
    Ok(types)
}

/// Prints every problem, and fails when one of them is an error.
pub(crate) fn report(problems: &[Problem]) -> Result<()> {
    for problem in problems {
        let label = match problem.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        eprintln!("{label}: {}", problem.text);
    }
    let errors = problems
        .iter()
        .filter(|p| p.severity == Severity::Error)
        .count();
    match errors {
        0 => Ok(()),
        1 => bail!("1 problem must be fixed first"),
        n => bail!("{n} problems must be fixed first"),
    }
}
