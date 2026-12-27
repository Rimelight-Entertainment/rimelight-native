# Rimelight Companion

## Overview

**Rimelight Companion** is the player's app for Grand Tale, built in Rust and Slint: the game's database, patch notes, decks, guides, hero builds and overlays over the game. It is free and has no ads.

Reading needs no account and works without a connection once the content has been downloaded. See [PROJECT.md](PROJECT.md) for what the app does and where it stands.

## Features

- **Database:** every public page of the game, with search and a command palette.
- **Patch notes:** each release, with buffs, nerfs and changes marked.
- **Decks (Tale C):** write, share, follow, vote and copy.
- **Guides (Grand Crusade and Tale C):** written as plain text with mentions of game content.
- **Hero builds (Grand Crusade):** level, abilities and modifiers, kept on this computer.
- **Quick lookup:** `Alt+Space` searches the database over the game.

## Local Development

Run all commands from the monorepo root (`rimelight-native/`).

### Repository Structure

```
apps/rimelight-companion/
├── apps/
│   └── desktop/                  # Windows entry point and updates (companion_desktop)
├── crates/
│   ├── companion_core/           # Content, search, patch notes, builds, storage. No Slint
│   ├── companion_ui/             # The window's pages and their glue
│   ├── companion_ui_slint/       # Compiles the main window, and holds its translations
│   └── companion_overlay_slint/  # Compiles the windows over the game
├── assets/logo/
├── PROJECT.md
└── README.md
```

The markup is in `crates/companion_ui/ui/`. The two `*_slint` crates only compile it, so a change to the Rust doesn't build a window again.

### Prerequisites

- **Rust:** the version in [`rust-toolchain.toml`](../../rust-toolchain.toml)

### Run

```powershell
cargo run -p companion_desktop
```

With live preview, where `.slint` edits reload in the running app:

```powershell
cargo xtask dev companion
```

| Argument | Meaning |
|---|---|
| `--route <path>` | The page shown at start, such as `/db/items` |
| `--theme <light\|dark\|system>` | The theme of this run |
| `rimelight-companion://<route>` | A copied link to a page |

| Environment variable | Meaning |
|---|---|
| `RIMELIGHT_COMPANION_SERVER` | Another server than `https://rimelight.com`. Its content is kept apart, and the copy runs beside the installed one |
| `RIMELIGHT_COMPANION_UPDATE_URL` | Another update feed, to try a release |

To use a local copy of the website, set this before running:

```powershell
$env:RIMELIGHT_COMPANION_SERVER = "http://localhost:4330"
```

### Files on the Computer

| Path | Contents |
|---|---|
| `%APPDATA%\rimelight-companion\` | Downloaded content, settings, decks, guides, hero builds, keyboard shortcuts |
| `%LOCALAPPDATA%\Rimelight Companion\desktop.log` | Log |

The sign-in token is kept in the system's password store.

### Verification

```powershell
cargo test -p companion_core
```

```powershell
cargo clippy -p companion_desktop -- -D warnings
```

```powershell
cargo xtask gate slint
```

The two window crates have no tests. Compiling the main window takes most of the time and memory of a build.

### Releases & Distribution

Windows only, packed with Velopack. To release:

1. Raise `version` in `platforms/desktop/Cargo.toml`.
2. Push the tag `companion-v<version>`.

`release-companion.yml` packs it (`cargo xtask pack companion`), uploads it to `companion/releases/win`, and attaches the installer to a GitHub release. Installed copies look for a new version at the start, every half hour, and from About.

## License

MIT License. See [LICENSE](../../LICENSE) for more details.
