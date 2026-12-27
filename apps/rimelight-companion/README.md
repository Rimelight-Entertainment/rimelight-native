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

## Development

### Repository Structure

```
apps/rimelight-companion/
├── apps/
│   ├── desktop/
│   └── web/
└── README.md
```

### Prerequisites

- **Rust:** the version in [`rust-toolchain.toml`](../../rust-toolchain.toml)

### Build

### Verification

### Releases & Distribution

## License

MIT License. See [LICENSE](../../LICENSE) for more details.
