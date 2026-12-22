//! Plain-Rust command table of the PackageManagers component: the install command of each package manager for each command
//! type (`add`, `create`, `dlx`, `exec`, `install`, `run`, `remove`), with the package, dev flag, extra arguments, comment and
//! prefix applied the way the web helper applies them. An unknown manager or a command type a manager does not have gives
//! an empty string, which the Slint side hides as the web hides the tab.

/// The command words of one manager. `None` means the manager has no such command.
struct Table {
    add: &'static str,
    create: Option<&'static str>,
    dlx: Option<&'static str>,
    exec: Option<&'static str>,
    install: &'static str,
    run: &'static str,
    remove: &'static str,
    dev: &'static str,
}

fn table(manager: &str) -> Option<Table> {
    Some(match manager {
        "npm" => Table {
            add: "npm i",
            create: Some("npm create"),
            dlx: Some("npx"),
            exec: Some("npx"),
            install: "npm install",
            run: "npm run",
            remove: "npm uninstall",
            dev: "-D",
        },
        "yarn" => Table {
            add: "yarn add",
            create: Some("yarn create"),
            dlx: Some("yarn dlx"),
            exec: Some("yarn"),
            install: "yarn install",
            run: "yarn run",
            remove: "yarn remove",
            dev: "-D",
        },
        "pnpm" => Table {
            add: "pnpm add",
            create: Some("pnpm create"),
            dlx: Some("pnpx"),
            exec: Some("pnpm"),
            install: "pnpm install",
            run: "pnpm run",
            remove: "pnpm remove",
            dev: "-D",
        },
        "deno" => Table {
            add: "deno add",
            create: Some("deno run -A"),
            dlx: Some("deno run"),
            exec: Some("deno run"),
            install: "deno install",
            run: "deno task",
            remove: "deno remove",
            dev: "--dev",
        },
        "bun" => Table {
            add: "bun add",
            create: Some("bun create"),
            dlx: None,
            exec: None,
            install: "bun install",
            run: "bun run",
            remove: "bun remove",
            dev: "-d",
        },
        "vp" => Table {
            add: "vp add",
            create: Some("vp create"),
            dlx: Some("vp dlx"),
            exec: Some("vp exec"),
            install: "vp install",
            run: "vp run",
            remove: "vp remove",
            dev: "-D",
        },
        _ => return None,
    })
}

/// The package part of a `create` command for yarn: a trailing version (`@1.2.3`) is dropped, a scope (`@scope/`) is kept.
fn strip_version(pkg: &str) -> &str {
    match pkg.rfind('@') {
        Some(at) => {
            let rest = &pkg[at + 1..];
            if rest.contains('/') || rest.chars().any(char::is_whitespace) {
                pkg
            } else {
                &pkg[..at]
            }
        }
        None => pkg,
    }
}

/// The options of one command, as the Slint side passes them. An empty string is not set.
pub struct CommandOptions<'a> {
    pub pkg: &'a str,
    pub dev: bool,
    pub args: &'a str,
    pub comment: &'a str,
    pub prefix: &'a str,
}

/// The command line of a manager for a command type, or an empty string when the manager has no such command. A `comment`
/// goes on its own line above the command, with `{PKG}` replaced by the manager name.
pub fn command(manager: &str, cmd_type: &str, options: &CommandOptions) -> String {
    let Some(t) = table(manager) else {
        return String::new();
    };
    let base = match cmd_type {
        "add" => Some(t.add),
        "create" => t.create,
        "dlx" => t.dlx,
        "exec" => t.exec,
        "install" => Some(t.install),
        "run" => Some(t.run),
        "remove" => Some(t.remove),
        _ => None,
    };
    let Some(mut cmd) = base.map(str::to_string) else {
        return String::new();
    };

    if !options.prefix.is_empty() {
        cmd = format!("{} {cmd}", options.prefix);
    }
    if !options.comment.is_empty() {
        cmd = format!("# {}\n{cmd}", options.comment.replace("{PKG}", manager));
    }
    if options.dev && cmd_type == "add" {
        cmd.push(' ');
        cmd.push_str(t.dev);
    }
    if !options.pkg.is_empty() {
        let pkg = if cmd_type == "create" && manager == "yarn" {
            strip_version(options.pkg)
        } else {
            options.pkg
        };
        cmd.push(' ');
        cmd.push_str(pkg);
    }
    if !options.args.is_empty() {
        let needs_double_dash = manager == "npm" && !matches!(cmd_type, "dlx" | "exec" | "run");
        if needs_double_dash {
            cmd.push_str(" --");
        }
        cmd.push(' ');
        cmd.push_str(options.args);
    }
    cmd
}
