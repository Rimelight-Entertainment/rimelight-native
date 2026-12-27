# Rimelight Native

## Overview

**Rimelight Native** is the monorepository for native rust-based apps and packages by Rimelight Entertainment

## Local Development

### Repository Structure

```
apps/
  rimelight-media/      ← Media: pictures, video, music, screenshots, screen recording
  rimelight-space/      ← Space: company ERP workstation (people, projects, CMS, canvases)
  rimelight-personal/   ← Personal: todos, notes, notebooks, habits, finances, health… (focus is a floating widget)
  rimelight-companion/  ← Companion: the player's app for Grand Tale (database, search, patch notes)
crates/                 ← Rust shared between the products
  canvas_ui/            ← Canvas page, pop-out and lists (Slint markup + glue)
  canvas_model/         ← Canvas data model
  tasks_ui/             ← Todos page (shared by Space and Personal)
  notebook_ui/          ← Notebooks page
  rimelight_ui/         ← Slint component library (markup + fonts + icons)
  rimelight_ui_kit/     ← Slint glue: plain-Rust rules + macros
  rimelight_shell/      ← Shared shell markup
  rimelight_media/      ← FFmpeg + cpal media engine
  rimelight_picture/    ← Picture decoding, thumbnails, animation
  rimelight_sound/      ← Sound utilities
  rimelight_platform/   ← OS calls: Windows, Android
  rimelight_update/     ← Self-update (Velopack)
  rimelight_content/    ← Block content / Loro CRDT
  rimelight_editor/     ← Block editor controller + markup
  gallery/              ← Component story gallery runner
  ui_check/             ← Slint compile-check harness
packages/               ← TypeScript only: the audit, drive and mail backend modules
samples/                ← Media files the decoder tests read
vendor/
  ffmpeg-sys-next/      ← FFmpeg bindings (checked in; no clang/headers needed)
xtask/
```

### Prerequisites

- **Rust:** `v1.101.0`
- **cargo-nextest:** runs the tests (`cargo install cargo-nextest --locked`)

Turn on the repo's pre-commit hook once per clone. It runs `cargo fmt --check` and clippy (`-D warnings`) on staged Rust and Slint changes:

```powershell
git config core.hooksPath .githooks
```

## License

MIT License. See [LICENSE.md](LICENSE.md) for more details.