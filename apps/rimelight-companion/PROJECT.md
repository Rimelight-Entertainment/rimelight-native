# Rimelight Companion

## 1. Vision & Scope

**Rimelight Companion** is the players' app for Grand Tale: the game's database, builds, guides, patch notes and overlays. It is free, has no ads, and everything in it stays free.

The agreed design is section 13 of [Space's PROJECT.md](../rimelight-space/PROJECT.md), with every screen on the canvas "Rimelight Companion" (names and numbers there are invented).

### 1.1 Key Pillars

1. **Works without a connection:** the app downloads the public content once per release and searches it itself.
2. **No account needed to read:** following, publishing and "what changed for me" need the player's Rimelight account.
3. **Plan before playing:** a build shows everything there is to pick and to calculate.
4. **Never acts for the player:** sending a build to the game sets goals there. It never spends or changes anything.
5. **Shared Rimelight Design:** the same frame as Space, with colour from the game's art.

### 1.2 Technical Architecture

- **Language:** Rust 2024
- **GUI:** Slint
- **Content:** the public pack (`GET /v1/game/grand-tale/pack`, with its ETag), its releases and pictures
- **Backend:** rimelight.com (Cloudflare)
- **Installer & Updater:** Velopack

| Crate | Purpose |
|---|---|
| `crates/companion_core` | The pack and its cache, search, patch notes, page addresses, decks, guides, hero builds, sharing. No Slint, FFmpeg or app crate |
| `crates/companion_ui` | The pages of the window and their glue |
| `crates/companion_ui_slint` | Compiles the main window, and holds its translations |
| `crates/companion_overlay_slint` | Compiles the windows over the game |
| `platforms/desktop` | The Windows app, a thin entry |

The website's pages for decks and guides are Solid. Their few rules (counting, share codes, taking over changes, text to blocks) are written again in TypeScript in the website's `src/content/`, and one share code is fixed in the tests of both, so the two can't drift apart. The Grand Crusade stat formulas will come from the shared core as WebAssembly.

### 1.3 Target Platforms

- **Desktop:** Windows

### 1.4 Target Languages

- English (`en`)
- Brazilian Portuguese (`pt-BR`)

A content text that isn't in the player's language is shown in English.

### 1.5 Out of Scope

- Comments, tier lists, version comparisons and email summaries
- Showing anything about other players in an overlay
- Server status
- Mobile releases

## 2. Features

### 2.1 Frame

Rail, side bar, tabs and status bar. The rail has Home and the five Tales, and the side bar follows the chosen one. A row is there once its page works, and a Tale that isn't designed yet has one page that says so. The pages are declared in `crates/companion_nav/src/pages.rs`.

| Area | Side bar |
|---|---|
| Home | Home, Following, My builds, Gathering and estate, Patch notes, Overlays, My profile |
| Grand Crusade | Builds, Guides, Database, Maps, My heroes, Patch notes, My builds, Overlays |
| Heartbringer | Builds, Guides, Champions, Boons, Patch notes, My builds, Overlays |
| Tale C | Decks, Guides, Cards, Patch notes, My decks, Overlays |
| Tale R | Build orders, Guides, Units and buildings, Patch notes, My build orders, Overlays |
| AutoBattler | Teams, Guides, Units and synergies, Patch notes, My teams, Overlays |

The table is the finished app. The status bar shows the game version and whether the content is up to date, the connection to the running game, and the next timer.

### 2.2 Home

A personal hub: the builds and authors the player follows and what changed for them come first, then heroes, timers and the next step of a build. Gathering and the estate are under Home, because they belong to the world all Tales share.

### 2.3 Database and Search

Every public page as the wiki shows it, in each language. Lists, pages and a command palette (`Ctrl+K`). Search ignores accents.

### 2.4 Builds

A planner is made of sections. Which ones a Tale uses is release data, and the sections are code.

| Tale | Sections |
|---|---|
| Grand Crusade | Hero, level, abilities, equipment slots with enhancement to +15, talents, stats |
| Heartbringer | Champion, ability order, Boon path, stats |
| Tale C | Hero, counted card list, mana curve, rules check |
| Tale R | Faction, build-order timeline, army list |
| AutoBattler | Board, team list, synergies |

A build stores its Tale, release and choices, and has its notes in it: text with live mentions, stages, videos that load after a click, and maps with markers. A card shows votes, followers, tags, and whether the build is up to date. It is out of date when a newer release changed something it uses, and the app lists what changed.

Players follow a build or an author. A copy belongs to the player and knows its original: when that changes, the player sees each change and takes it over or keeps their own. A build is visible to everyone, to anyone with the link, or only to its owner. It has a short web link and a code that works offline.

#### 2.4.1 Grand Crusade Hero Builds

- A hero has tiers 0 to 5, reached at levels 0, 20, 40, 60, 80 and 100. Each tier has a title and unlocks four abilities.
- A hero has three archetypes, and an ultimate from each.
- A build takes four basic abilities, one of the three ultimates, and one Taler ability.
- Each basic ability takes one Form, one Function and one Flavor modifier, out of three of each that are its own.
- Heroes, abilities, stats and equipment slots are release data. Names are placeholders until the design has them.

### 2.5 Guides, Authors and Moderation

- A guide is a separate, simpler page than a build: text, headings, lists, pictures, mentions, videos and embedded decks, later maps.
- In the app it is written as plain text with buttons for the marks. It saves the same blocks as the website's editor.
- A picture is made smaller and written again before it is sent, so it doesn't say where a photo was taken.
- Anyone can publish. Staff feature builds, guides and authors.
- A profile shows the published work. Heroes are shown only if the player turns that on.
- Reporting and blocking, with a moderation queue in Space.
- Deleting an account deletes its guides and builds, unless the player leaves them credited to "Former player".
- Paid support for authors comes later. It unlocks a badge and nothing else.

### 2.6 Patch Notes and Notifications

The staff's introduction and the generated changes, each marked as a buff, a nerf or a change. Notifications appear in the app, from Windows and over the game, and the player chooses per kind and place.

### 2.7 Overlays

Separate windows over the game, which has to run in borderless mode. In this order:

1. **Quick lookup:** anything in the database. It opens on the screen the pointer is on, works without a connection, and closes with `Escape`, the shortcut or a click in the game.
2. **Build tracker:** the next step of the build sent to the game.
3. **Price checker:** vendor and crafting prices, and market prices once there is a market.
4. **Match overlay:** only the player's own numbers. In Tale C it counts only the player's own deck.

### 2.8 Keyboard Shortcuts

The player can change them in Settings.

| Context | Shortcut | Action |
|---|---|---|
| Every program | `Alt+Space` | Quick lookup |
| Window | `Ctrl+K` | Command palette |
| Window | `?` | List of shortcuts |
| Window | `Ctrl+Alt+1` to `9` | Switch workspace |
| Window | `Ctrl+Alt+T` / `Ctrl+Alt+W` | New / close workspace |
| Window | `Alt+Left` / `Alt+Right` | Back / forward |
| Window | `Ctrl+=` / `Ctrl+-` | Zoom |
| Window | `F11` | Fullscreen |
| Window | `F12` | Pin on top |

## 3. Status

> As of 2026-12-26. The website and the Windows app launch together. No release exists yet; the first is the tag `companion-v0.1.0`.

### 3.1 Steps

| Step | What | State |
|---|---|---|
| 1 | Frame, Home, settings, database, search, patch notes | Done |
| 1a | Installer and updates (Windows) | Written, not tried with a real update |
| 2 | Accounts, Tale C decks, publishing, following, copies, sharing, profiles, reports, moderation | Built. Waits for the live database migration |
| 3 | Guides with their editor | Built, without maps. Waits for the live database migrations |
| 4 | Overlays | Quick lookup built. Left: messages over the game, price checker, build tracker, match overlay |
| 5 | The same features on the website | Built. Waits for a live database migration |
| 6 | Grand Crusade builds | Started |

### 3.2 Grand Crusade Builds

Built, on the local copy only: hero and level, the four basic abilities with their modifiers, the ultimate, the Taler ability and the hero's base stats. One hero with placeholder abilities.

Left:

- Equipment slot levels and talents in a build
- Stat calculations, which have to match the running game
- Portuguese for the text of the builds pages' markup
- Sharing and publishing a hero build
- Hero builds on the website
- Still to be designed: defensive formulas, what attributes do, calculated-stat formulas, what each equipment slot gives

### 3.3 What Waits

| Part | Waits for |
|---|---|
| Vendor prices | Vendors in the game |
| Maps | Map pictures and marker positions |
| My heroes, timers, "game running", sending a build, build tracker, match overlay | A connection between the game and the app |
| Heartbringer, Tale R and AutoBattler builds | The design of those Tales |
| Market prices, author support | Player trade, and a payment decision |
| Public content and sharing | The live database, from 2027-01-01 |

Live database migrations, in this order: `20261225175952_player_builds`, `20261225195024_player_pictures`, `20261226022216_player_build_seen`.

### 3.4 Open Questions

| # | Question |
|---|---|
| Q1 | Is `rimelight.com/b/<code>` the address of a shared build? |
| Q2 | Are the five tags of a build the right ones? |
| Q3 | Who moderates? Admins do now. |
| Q4 | Is there a minimum age to publish? |
