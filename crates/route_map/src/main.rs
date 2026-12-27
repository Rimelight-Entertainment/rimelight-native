//! `cargo xtask routes [app]`: draws an app's pages as a graph (app, rail area, side bar heading, page, the pages under it)
//! in `target/routes/`, and opens it. The apps are read from their page tables (`rimelight_shell::routes::SiteMap`). The
//! website is read from `src/pages.json` in the `rimelight` repository beside this one, and checked against its route files
//! and menu links.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

#[cfg(any(
    feature = "space",
    feature = "personal",
    feature = "companion",
    feature = "media"
))]
use rimelight_shell::routes::SiteMap;
use serde_json::{Value, json};

struct App {
    name: &'static str,
    /// Id and title, in rail order.
    areas: Vec<(String, String)>,
    pages: Vec<Entry>,
    /// What is wrong or missing, shown above the tree.
    notes: Vec<String>,
}

struct Entry {
    path: String,
    title: String,
    area: Option<String>,
    section: Option<String>,
    parent: Option<String>,
    flag: Option<&'static str>,
}

#[cfg(any(
    feature = "space",
    feature = "personal",
    feature = "companion",
    feature = "media"
))]
fn from_table<X: Copy + PartialEq>(name: &'static str, site: SiteMap<X>) -> App {
    let areas = site
        .areas
        .iter()
        .map(|area| (area.id.to_owned(), area.title.to_owned()))
        .collect();
    let pages = site
        .pages
        .iter()
        .map(|page| Entry {
            path: page.path.to_owned(),
            title: page.title.to_owned(),
            area: page.area.map(str::to_owned),
            section: page.section.map(str::to_owned),
            parent: page.parent.map(str::to_owned),
            // With no rail there is no side bar to be missing from.
            flag: (!site.areas.is_empty() && page.area.is_none() && page.parent.is_none())
                .then_some("Not listed in any side bar"),
        })
        .collect();
    App {
        name,
        areas,
        pages,
        notes: site.problems(),
    }
}

/// Every file under `dir` whose name ends in `.tsx`.
fn tsx_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            tsx_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "tsx") {
            out.push(path);
        }
    }
}

/// The address a route file answers, or `None` for a layout and the "not found" page.
fn route_of(routes: &Path, file: &Path) -> Option<String> {
    let stem = file.strip_prefix(routes).ok()?.with_extension("");
    // A file beside a folder with an index of its own is the layout round that folder.
    if routes.join(&stem).join("index.tsx").exists() {
        return None;
    }
    let mut parts = Vec::new();
    for part in stem.iter().filter_map(|part| part.to_str()) {
        if part == "[locale]" || (part.starts_with('(') && part.ends_with(')')) {
            continue;
        }
        if part.contains("404") {
            return None;
        }
        match part.strip_prefix('[').and_then(|p| p.strip_suffix(']')) {
            Some(name) => parts.push(format!(":{}", name.trim_start_matches("..."))),
            None => parts.push(part.to_owned()),
        }
    }
    let last = stem.file_name()?.to_str()?;
    if last.starts_with('(') {
        return None;
    }
    if last == "index" {
        parts.pop();
    }
    Some(format!("/{}", parts.join("/")))
}

/// The addresses the header and the footer link to.
fn menu_links(components: &Path) -> BTreeSet<String> {
    let mut files = Vec::new();
    tsx_files(components, &mut files);
    let mut links = BTreeSet::new();
    for file in files {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        for marker in ["getLocaleUrl(\"", "href: \"", "href=\""] {
            for after in text.split(marker).skip(1) {
                if let Some(link) = after.split('"').next()
                    && link.starts_with('/')
                {
                    links.insert(link.to_owned());
                }
            }
        }
    }
    links
}

/// True when `link` is an address of the pattern `path`.
fn answers(path: &str, link: &str) -> bool {
    let (wanted, got): (Vec<_>, Vec<_>) = (path.split('/').collect(), link.split('/').collect());
    wanted.len() == got.len()
        && wanted
            .iter()
            .zip(&got)
            .all(|(wanted, got)| wanted.starts_with(':') || wanted == got)
}

fn website(repo: &Path) -> App {
    let mut app = App {
        name: "rimelight.com",
        areas: Vec::new(),
        pages: Vec::new(),
        notes: Vec::new(),
    };
    let table = repo.join("src/pages.json");
    let json: Value = match std::fs::read_to_string(&table)
        .map_err(|error| error.to_string())
        .and_then(|text| serde_json::from_str(&text).map_err(|error| error.to_string()))
    {
        Ok(json) => json,
        Err(error) => {
            app.notes
                .push(format!("Could not read {}: {error}", table.display()));
            return app;
        }
    };
    let text = |value: &Value, key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    let list = |key: &str| {
        json.get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    app.areas = list("areas")
        .filter_map(|area| Some((text(area, "id")?, text(area, "title")?)))
        .collect();

    let routes = repo.join("src/routes");
    let mut files = Vec::new();
    tsx_files(&routes, &mut files);
    let built: BTreeSet<String> = files
        .iter()
        .filter_map(|file| route_of(&routes, file))
        .collect();
    let links = menu_links(&repo.join("src/components/app"));

    app.pages = list("pages")
        .filter_map(|page| {
            let path = text(page, "path")?;
            let planned = page.get("planned").is_some();
            let flag = if planned {
                Some("In the menu, not built yet")
            } else if !built.contains(&path) {
                Some("No route file on the site")
            } else if !links.iter().any(|link| answers(&path, link)) && !path.contains(':') {
                Some("Not in the header or footer")
            } else {
                None
            };
            Some(Entry {
                title: text(page, "title")?,
                area: text(page, "area"),
                section: text(page, "section"),
                parent: text(page, "parent"),
                path,
                flag,
            })
        })
        .collect();

    for path in &built {
        if !app.pages.iter().any(|page| &page.path == path) {
            app.notes.push(format!(
                "{path} exists on the site but is missing from pages.json."
            ));
        }
    }
    for link in links.iter().filter(|link| !link.starts_with("/api/")) {
        if !app.pages.iter().any(|page| answers(&page.path, link)) {
            app.notes.push(format!(
                "The header or footer links to {link}, which is missing from pages.json."
            ));
        }
    }
    app
}

/// A box of the graph and the boxes it leads to.
fn boxed(kind: &str, label: &str, children: Vec<Value>) -> Value {
    json!({ "kind": kind, "label": label, "children": children })
}

/// One page and the pages under it. `above` stops a table whose parents form a loop.
fn node(app: &App, page: &Entry, above: &mut Vec<String>) -> Value {
    above.push(page.path.clone());
    let mut below = Vec::new();
    for child in &app.pages {
        if child.parent.as_ref() == Some(&page.path) && !above.contains(&child.path) {
            below.push(node(app, child, above));
        }
    }
    above.pop();
    json!({ "kind": "page", "label": page.title, "path": page.path, "flag": page.flag, "children": below })
}

/// The top pages of one area (or of none), under their side bar headings.
fn branch(app: &App, area: Option<&str>) -> Vec<Value> {
    let mut out = Vec::new();
    let mut headings: Vec<(String, Vec<Value>)> = Vec::new();
    for page in &app.pages {
        if page.parent.is_some() || page.area.as_deref() != area {
            continue;
        }
        let built = node(app, page, &mut Vec::new());
        match &page.section {
            None => out.push(built),
            Some(heading) => match headings.iter_mut().find(|(name, _)| name == heading) {
                Some((_, pages)) => pages.push(built),
                None => headings.push((heading.clone(), vec![built])),
            },
        }
    }
    out.extend(
        headings
            .into_iter()
            .map(|(name, pages)| boxed("section", &name, pages)),
    );
    out
}

/// The app as a tree: the app, its rail, the side bar headings, the pages and the pages under them.
fn tree(app: &App) -> Value {
    let mut top = Vec::new();
    for (id, title) in &app.areas {
        let below = branch(app, Some(id));
        if !below.is_empty() {
            top.push(boxed("area", title, below));
        }
    }
    let rest = branch(app, None);
    if app.areas.is_empty() {
        top.extend(rest);
    } else if !rest.is_empty() {
        top.push(boxed("area", "Outside the rail", rest));
    }
    json!({
        "name": app.name,
        "pages": app.pages.len(),
        "notes": app.notes,
        "root": boxed("app", app.name, top),
    })
}

fn render(apps: &[App]) -> String {
    let data = Value::Array(apps.iter().map(tree).collect()).to_string();
    // `</` would end the script element early.
    include_str!("graph.html").replace("/*DATA*/[]", &data.replace("</", "<\\/"))
}

/// Opens `file` in the default browser.
fn open(file: &Path) {
    let (program, args): (&str, &[&str]) = if cfg!(windows) {
        ("cmd", &["/c", "start", ""])
    } else if cfg!(target_os = "macos") {
        ("open", &[])
    } else {
        ("xdg-open", &[])
    };
    if let Err(error) = Command::new(program).args(args).arg(file).status() {
        eprintln!("could not open {}: {error}", file.display());
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let show = !args.iter().any(|arg| arg == "--no-open");
    let wanted = args.iter().find(|arg| !arg.starts_with('-'));

    let Some(root) = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2) else {
        eprintln!("the workspace root was not found");
        return ExitCode::FAILURE;
    };
    // An app that was not built in (see the features) is left out.
    let apps: Vec<(&str, App)> = [
        #[cfg(feature = "space")]
        ("space", from_table("Rimelight Space", space_nav::SITE)),
        #[cfg(feature = "personal")]
        (
            "personal",
            from_table("Rimelight Personal", personal_nav::SITE),
        ),
        #[cfg(feature = "companion")]
        (
            "companion",
            from_table("Rimelight Companion", companion_nav::SITE),
        ),
        #[cfg(feature = "media")]
        ("media", from_table("Rimelight Media", media_nav::SITE)),
        (
            "website",
            website(&root.join("../rimelight/apps/rimelight.com")),
        ),
    ]
    .into_iter()
    .collect();
    let names: Vec<&str> = apps.iter().map(|(name, _)| *name).collect();
    if let Some(wanted) = wanted
        && !names.contains(&wanted.as_str())
    {
        eprintln!("unknown app {wanted:?}: one of {}", names.join(", "));
        return ExitCode::from(2);
    }
    let name = wanted.map_or("all", String::as_str);
    let apps: Vec<App> = apps
        .into_iter()
        .filter(|(key, _)| wanted.is_none_or(|wanted| wanted == key))
        .map(|(_, app)| app)
        .collect();

    let target = root.join("target").join("routes");
    let file = target.join(format!("{name}.html"));
    match std::fs::create_dir_all(&target).and_then(|()| std::fs::write(&file, render(&apps))) {
        Ok(()) => {
            println!("wrote {}", file.display());
            if show {
                open(&file);
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("could not write {}: {error}", file.display());
            ExitCode::FAILURE
        }
    }
}
