# Rimelight Space

## 1. Vision & Scope

**Rimelight Space** is a native Enterprise Resource Planning (ERP) and operational workstation for Rimelight Entertainment, built in Rust and Slint. It unifies company management, creative production, game development workflows, customer support and work productivity into a single high-performance native binary.

### 1.1 Key Pillars

1. **Native Multiplatform Performance:** Built in Rust and Slint, compiling to native desktop clients (Windows, macOS, Linux) and mobile (Android, iOS), alongside a WebAssembly target.
2. **Unified Operations:** Replaces fragmented third-party SaaS tools by unifying HR, finance, supply chain, asset tracking, project management, customer relationships and player support in one database and UI.
3. **Enterprise-Grade from the Start:** Built for 250+ users, with a relationship-based policy engine, audit trails and a documented public API.
4. **Shared Rimelight Design Tokens:** Maintains visual consistency with the Rimelight ecosystem.

### 1.2 Technical Architecture

- **Language:** Rust
- **GUI:** Slint
- **Decoder:** FFmpeg
- **Asset Storage:** Cloudflare R2
- **Database:** Neon PostgreSQL (futurely PlanetScale) + Cloudflare Hyperdrive
- **Authentication:** Auth0
- **API:** Hono
- **Installer & Updater:** Velopack

### 1.3 Target Platforms

- **Desktop:**
  - **Windows:**
  - **MacOS:**
  - **Linux:**
- **Mobile:**
  - **Android:**
  - **IOS:**

### 1.4 Target Languages

- English (`en`)
- Brazilian Portuguese (`pt-BR`)

### 1.5 Out of Scope

- Offline Support

## 2. Features

### 2.1 Features

#### Home sidebar
- **Personal:** Dashboard, Mail, Calendar, Tasks, Notebook, Canvas.
- **Performance:** Metrics, Feedbacks, Reviews.
- **Time & Pay:** Timesheet, Payslips.

#### 2.1.1 Personal Workplace & Communication
- **Personal Tasks & Todos:** Focus modes, task queues, daily schedules, and personal calendar.
- **Unified Chat:** Real-time team messaging, channels, direct messages, and contextual thread discussions.
- **Personal Notes & Scratchpads:** Quick-capture rich text notes with markdown rendering.

#### 2.1.2 Projects & Issue Tracking
- **Issue Tracking:** Kanban boards, sprint backlogs, task assignments, and priority triage.
- **Milestones & Slices:** Vertical slice tracking with verifiable criteria and gate validation.
- **Game Production Workflows:** Asset pipeline tracking linking Unreal Engine and game assets.

#### 2.1.3 Company, People & HR
- **Directory & Org Chart:** Team rosters, departmental structures, reporting lines, and access roles.
- **Time Off & Leave:** Vacation tracking, public holiday calendars, and approval workflows.
- **Recruitment & Onboarding:** Candidate tracking, onboarding checklists, and role provisioning.

#### 2.1.4 Finance & Operations
- **Corporate Accounting:** Expense tracking, invoice generation, balance ledgers, and transaction audit trails.
- **Hardware & Asset Inventory:** Machine allocation, licenses, devkit assignments, and office procurement.

#### 2.1.5 Player Support & Community Operations
- **Customer CRM:** Unified support ticket inbox, game account lookups, and player feedback.
- **Moderation Tools:** In-game audit log inspection and player dispute resolution.

#### 2.1.6 CMS Block Editor Studio
*Canonical authoring tool for wiki, docs, blog, and screenplay content.*
- **Co-Editing:** Multi-user character-level collaborative editing with cursors and presence via Loro CRDT.
- **Adaptive Layout:** Inline WYSIWYG editing with side inspector panel (or bottom sheet on mobile).
- **Block Catalogue:**
  - *Text Primitives:* Paragraph, Section (nesting 2–6 deep), Callout (with status variants), Quote, Code (with language highlighting and line numbers).
  - *Lists:* Unordered List, Ordered List, List Item (with tab-indent nesting).
  - *Media & Data:* Image (with caption, sizing, alt text), Table (cell editing, border toggle), Divider, File Tree (interactive directory hierarchy).
  - *Interactive Elements:* Tabs & Tab Item, Steps & Step Item, Cards & Card (with badges, icons, links).
  - *Screenplay Blocks:* Scene heading, action, character, dialogue, parenthetical, transition, and shot blocks for franchise narrative writing.

### 2.2 Keyboard Shortcuts

| Context | Shortcut | Action |
|---|---|---|
| **Global** | `F11` | Toggle fullscreen |
| **Global** | `F12` | Pin window on top / unpin |

## Grand Tale content platform

Status: **approved by the owner on 2026-12-23**. P0 is finished. P1 is built except the cutover, and P2 and P3 are built (section 14). P4 is built and rehearsed on the local copy; it reaches players with the P1 cutover.

Section numbers in this part, such as 6.4 or "section 10", mean the numbered headings inside this part, not the rest of this document.

Repositories: `GrandTale` (Unreal 5.9), `rimelight` (website, game API, Space API), `rimelight-native` (Space, shared Rust).

---

### 1. Goal

One source of truth for all Grand Tale content: numbers, names, codex text, lore, guides and design docs. It is edited in Rimelight Space and published as versioned releases, except internal docs, which save directly (5.7). Five things read it:

1. The public wiki on rimelight.com.
2. The game, as gameplay data and as Compendium entries.
3. The companion app: database, build planner and guides.
4. Space, for editing and internal docs.
5. The game API, for limits, costs and rewards.

#### Not in scope

- A visual scripting system for abilities.
- Moving blog, legal, or company wiki and docs to releases. They keep per-page publishing.
- Zone orchestration and matchmaking. Live loading connects to them when they exist (section 9.6).
- Per-player "discovery" of Compendium entries.

---

### 2. Decisions

#### 2.1 Made by the owner

| # | Decision |
|---|---|
| D1 | Space edits everything possible. No backward compatibility: old code and formats are replaced and deleted. |
| D2 | One release pins everything together. A typo fix is a patch release. |
| D3 | Types and fields are defined in files in the GrandTale repository, one readable file per type. C++ types and the Space forms are generated from them; Rust and TypeScript read the types as data (4.2). Space edits every value, but not the types. |
| D4 | For abilities, Space holds numbers and text. Behaviour is built in Unreal. |
| D5 | Game servers load a new release at their next restart or match, and clients receive it. A balance change needs no game patch. |
| D6 | The companion is a native app plus real web pages in Solid, never Slint compiled for the browser. Both have every feature. The website and Windows app launch together on one Rust core. Layouts suit phones from the start; Android and iOS follow. |
| D7 | Formulas are release data, run by small evaluators in C++ and Rust and checked against the same cases. |
| D8 | The wiki is staff only. Players send suggestions, which staff approve or reject. Community guides and builds live in the companion app. |
| D9 | Channels are dev, test and live. Checks plus one approval lead to test, or straight to live for a text fix (D23). A release manager promotes that exact release to live. Any earlier release can be restored in one step. |
| D10 | There is one shared draft. Each record or page has a live version and at most one draft. Drafts are marked "ready", and a release takes the ready ones. |
| D11 | Languages are English, Portuguese and Spanish, with more later. Each is simply on or off. |
| D12 | A release needs every text players can see, including lore and guides, in every language that is on, apart from the gaps in D20. An unfinished page stays out of the release. |
| D13 | A page starts internal and is published on purpose. Everything else, including the blocks inside a page, is public by default, so publishing a page shows all of it except what is marked internal. Staff can mark anything internal, down to one block, optionally limited to certain roles. |
| D14 | Grand Tale documentation, including design docs, lives in Space. Internal standalone pages save directly, with history and without a release (5.7). `PROJECT.md` stays in the repository as the instructions for coding agents, with architecture and coding rules. |
| D15 | The app's structure and UI suit every Tale from the start. Tale C has the first planner, because its cards and deck rules exist. |
| D16 | Gnosis, Piece of Eight and Silver Piece are real currencies. |
| D17 | The Grand Crusade hero level cap is 100. |
| D18 | Stay on Cloudflare's free plan and don't depend on GitHub Actions, for now. |
| D19 | The first release may be English only. Portuguese and Spanish are switched on later. |
| D20 | A restored version may show English where a translation is missing. Gaps that are already live only warn. A later release is blocked only by gaps in text it adds or changes, or in a language it switches on. |
| D21 | Build a thin slice first: Items and Currencies go through Space, releases, the game and the API. The other types follow. |
| D22 | When a release needs a new game build, everyone must update. Older builds can't join live and get no more balance changes. |
| D23 | Every release is a text fix, a data update or a game update. The compiler decides which, and each has its own path (6.4). |
| D24 | A value can't be both internal and needed by the game client. Content the client needs but players shouldn't read about is marked **not listed**: the client gets it, and the wiki, companion, search, patch notes and Compendium leave it out. Its name never becomes a chat link (5.4). |
| D25 | A role limit is a simple gate on showing content. Restricted content isn't stored separately. |
| D26 | From P1 on, new game content types wait for the platform. No new Unreal definition classes are made for them. Work on code, UI and existing types continues. The remaining existing types move first, in P4. The types of Grand Crusade, such as `Ability` and `Stat`, come in P7, after its design (D48). |
| D27 | The wiki is edited in Space and read on rimelight.com through a block renderer. The old `packages/cms` is gone (removed 2026-12-23). The `astro-dot-rimelight-dot-com` repository is unrelated. |
| D28 | Some parts are built only when needed, and their designs stay in this plan. Revoke, block and the maintenance switch come before the first public playtest. Automatic dev builds and the approver's second compile come when there is a use for them. |
| D29 | Small invited tests with people outside the team may run any time after P1. They use the content in the build and the test database, and servers are stopped by hand. Test progress may be wiped at any time. A public playtest is one on the live database. |
| D30 | Restoring a version brings it back exactly as it was, including its internal and not-listed marks and which pages were public. The one exception is an internal value that the game client needs today: it comes back as not listed, and the review shows it (6.6). |
| D31 | There are two test slots, `hotfix` and `next`. |
| D32 | Portuguese is `pt-BR` everywhere, including the website. Old `/pt` addresses don't redirect. |
| D33 | Everything Space stores in the public site bucket, except its installers, moves to a private bucket together with the cms removal, before P1: Drive, canvases, project pictures and avatars. There are only two buckets for this: the public site bucket, and one private bucket (`rimelight-private`), where each kind of file, mail included, has its own folder. It replaces the empty `rimelight-space-mail`. |
| D34 | The Compendium shows every public value, including those only the game server uses, such as drop chances. |
| D35 | This plan builds the platform, not the game's content. Formulas, curves and stats are built as general features and tested with invented cases, so nothing in it waits for a game design, Grand Crusade's included. |
| D36 | Agni is one of the 12 Grand Crusade heroes: the elementalist caster, listed as the Magician in GrandTale's `PROJECT.md`. |
| D37 | This plan lives in one place, Space's `PROJECT.md`. The other repositories have no copy. It is published in full, including the weaknesses it describes that aren't fixed yet. |
| D38 | Until a type moves to Space, its copy there is a read-only preview. It can't be edited or marked ready, and is never in a dev build or release. |
| D39 | The wiki, the public API and the public files open when P5 is built. Until then they are staff only. |
| D40 | The release system is rehearsed on a local copy with invented content, never on live. |
| D41 | There is no separate round of proofs in Unreal. What depends on the engine is checked as it is built, by running the game normally. Unreal is built from source when a dedicated server is first needed, at the latest in P6, because the launcher version can't build one. |
| D42 | Every currency's first cap is the one the game has now, not the lower one the API enforces. The API switches to it at the cutover, with the first release. |
| D43 | Construction mode covers the website, not the game's API. |
| D44 | Cards, proficiencies and the player character get new player codes when they move, because their numbers in Unreal are in the ranges of other types. |
| D45 | The role gate is built now, although one person uses it today. |
| D46 | There is no compile cache: 10,000 entities compile in under a second without one. |
| D47 | The production database steps in January are approved: the backup branch, the migrations and the import. |
| D48 | Equipment isn't an item. A hero has fixed equipment slots that are upgraded to +15, so no piece is owned, dropped or traded, and the inventory has nothing to do with it. Slots also get options besides the +level. What those are is game design, for later. |
| D49 | The companion is called Rimelight Companion. Its design is the canvas at https://claude.ai/artifact/CYpJ3JGCXoygwCrhx4xCae, agreed on 2026-12-25. Section 13 says what it does. |

#### 2.2 Made in this plan, accepted by the owner

| # | Decision | Reason |
|---|---|---|
| A1 | Releases are compiled by the Space app or the `gtc` command-line tool on a staff computer, never on the server. | Follows D18. Space is already native Rust. |
| A2 | Test and live have separate player databases. | A test server could otherwise grant items to real accounts. |
| A3 | Real-money prices stay in the store backend. Bundle contents, names and art are content. | Publishing content should never change what people are charged. |
| A4 | Surprises stay in a draft that isn't marked ready, and are published when the event starts. | Anything shipped in the game files can be found by dataminers. |
| A5 | The owner may approve their own work. Going live requires viewing the diff and typing the version number. | There may be no second person. |
| A6 | Content is never merged. | Follows from D10: there is only one draft of each record or page. |
| A7 | A value only the game server uses can be internal, but not limited to certain roles. | The server pack can be read by everyone with the game repository. The client pack can be read by every player, so D24 keeps internal values out of it. Not-listed content is in the client pack, so it can't be limited to roles either. |

#### 2.3 Consequences worth knowing

- **Not every change avoids a new build.** Section 6.4 defines which do. A new entity that uses existing behaviour doesn't need one, but shows its kind's icon in the game until the next build.
- **Editing English text means checking its translations** before the next release (5.6).
- **Restoring a version** creates a new version with the old contents, so history only moves forward. It can make something public again that was hidden since (6.6).
- **Not listed isn't secret.** Dataminers can find not-listed content in the game files. A real surprise stays in a draft (A4).

---

### 3. Current state

Checked in code unless marked otherwise.

| Area | Finding |
|---|---|
| Game entities | 62 entities and 29 kinds as binary data assets. Each has a permanent UUID, already used as the server key. |
| Other game data | Loot tables, a sample recipe, Sparks bundles, team relations, progression curves in `DefaultGame.ini`, and loading-screen tips. |
| Game API | Hand-copied item caps, currency caps, proficiency ids and XP curve. Hero ids are inserted by a migration. |
| Drift | The API is missing the three currencies in D16. |
| Compendium | `GTEntityPage::Build` has hand-written facts for items, nodes, proficiencies and currencies only. |
| Website wiki | Placeholder home page. Lore and article pages call routes that were not found in the repo. |
| Space | Block editor, co-editing, comments, reviews and drafts exist. The table handles 10,000 rows in its test, but edits only plain text cells. |
| Web block editor | Removed in commit `25d38fdf`. The web block renderers remain. |
| Hosting | The site's R2 bucket is public through the CDN. It holds only site media and the apps' installers. Space's files, Drive and mail are in the private bucket `rimelight-private` since 2026-12-23. |
| Entity ids in code | Inventory, loot and recipes identify items and currencies by gameplay tag. Each tag is written in C++, so an entity made only in Space would have none. |
| Block access | Blocks already have `visibility`, `allowedRoles` and `requiredPermission`. The last two only hide a block on output; its contents are inside the shared page document. |
| Direct client calls | Game clients read currencies, items, proficiencies, heroes, estate and mail, and save settings and presets, with the player's own login. |
| Existing bug | Spending is refused when a balance is above its cap (`title-ledger.ts`), so lowering a cap would lock players out of their own balance. |
| Existing risk | Unreal uses fast floating-point maths in shipped builds and precise maths in the editor, so formulas go through the evaluator, which gives the same results with both (9.5). |
| Database compute | A job that polled every 5 minutes used up a month of Neon compute (commit `c4e248d5`). It now runs once a day. |
| Repositories | `rimelight` and `rimelight-native` are public on GitHub. `Grand-Tale` is private. |
| Former `packages/cms` | Removed from the code on 2026-12-23. Its tables are in the website's schema (`src/db/schema/content.ts`), and its Markdown, docs and renderer code in the website's `src/content`. |
| Portuguese code | `pt-BR` in the code since 2026-12-23. Stored content changes with the `content_tables` migration. Personal's own language setting still stores `pt`. |
| Planned game systems | `PROJECT.md` still plans vendors, quests, achievements, reputation, talents and dialogue. |
| Equipment slots | Nothing stores slot enhancement or talents yet. Equipment is slots, not items (D48). |

---

### 4. Who owns what

| Information | Owner |
|---|---|
| Types, fields, limits and display layouts | Type files in the GrandTale repository, uploaded to Space |
| Values, names, text, curves, formulas, drop tables, recipes and gameplay settings | Space |
| Icons and card art | Space Drive, imported into Unreal as textures |
| Meshes, animation, effects, sound, maps, card table layouts, pawn and ability classes | Unreal, attached to an entity by UUID |
| Behaviour | Unreal code and Blueprints |
| Buttons, menus and other UI labels | Each app's own localization |
| Player state: balances, experience, equipment slot levels and options, talents, builds | Game API database |
| Real-money prices | Store backend |

#### 4.1 What moves

| Today | Becomes | Deleted after cutover |
|---|---|---|
| `UGTItemDefinition` assets | `Item` entities | Class, assets, `ITEM_CAPS` in the API |
| `UGTCurrencyDefinition` assets | `Currency` entities | Class, assets, `CURRENCY_CAPS` |
| `UGTHeroDefinition` | `Hero` entities, plus an Unreal binding for the pawn | Class, assets, the table `title_hero_catalogue` |
| `UGTMonsterDefinition` | `Monster` entities, plus a binding | Class, assets |
| `UGTProficiencyDefinition`, milestones | `Proficiency` entities | Class, assets, `PROFICIENCY_IDS` |
| `UGTResourceNodeDefinition` | `ResourceNode` entities | Class, assets |
| Facility, Research and Expedition definitions | Entities with per-tier tables | Classes, assets, tier limits, prices and gates in C++ and TypeScript. The limit of five parallel researches stays in code |
| `UGTZoneDefinition` | `Zone` entities, map in the binding | Class, assets |
| `UGTTaleDefinition` | `Tale` entities, map and banner in the binding | Class, assets |
| `UGTBattlePassDefinition` | `BattlePass` entities | Class, assets |
| `UGTTeamDefinition`, `DA_TeamRelations_Default` | `Team` entities and a relations settings record | Classes, assets, asset paths in ini |
| `UTaleCCardDefinition` | `Card` entities, effects as variants | Class, assets |
| `UGTEntityKind` | `kind` records | Class, assets |
| Gameplay tags that name an entity, kind or curve (`Entity.*`, `Progression.Curve.*`) | UUID references, plus generated constants where code needs them (9.1) | Tag declarations and `Tag` fields |
| Point entities, player character entry | `Point` and `Character` entities | Assets |
| `UGTLootTableDefinition`, pity rules | `LootTable` records | Class, assets |
| `UGTRecipeDefinition` | `Recipe` records | Class, assets |
| `DT_SparksBundles` | `SparksBundle` entities, without price | Table, `UGTSparksSettings` |
| Currency type tags (`Currency.Type.*`: Storytime, Premium, Expedition) | An enum field on `Currency` | Tag declarations |
| Tale C opening hand size and the gathering range, hard-coded in C++ | The settings types `GatheringSettings` and `TaleCSettings`, one record each | The constants |
| Curves in `DefaultGame.ini` | `curve` records | Ini entries, `RUNESCAPE_TABLE` in the API |
| Loading-screen tips in ini | `LoadingTip` entities | Ini entries |
| `IssuedRanges` in ini | Server-side code allocation | `UGTEntityIdSettings` |
| Design documentation in `PROJECT.md` | Internal pages and entities | Those sections; the file itself stays (D14) |

`DA_TaleC_Layout_*` and maps stay in Unreal. P0 checked this table against the asset registry on 2026-12-23:

- The project has 96 content assets, and every class is in the table. Their 94 UUIDs and 62 player codes have no duplicates. The team relations and the Sparks table have no UUID, so the import gives them one.
- The check added the rows for currency type tags and for the two hard-coded values. Other numbers in C++ are camera, input, chat, layout, save format or safety limits, and stay in code.
- Few placed references need converting: two travel points, one monster and the five cards used by `L_TaleC`. The two placed gathering nodes already use UUIDs.
- Loot tables and recipes name items by gameplay tag, so the import must turn those tags into UUID references.
- The five placeholder zones (60003 to 60007) are imported as they are.
- The export is in `Saved/ContentExport/export.json` in the game project, which Git ignores.

Items and Currencies move in P1; the rest move in P4.

#### 4.2 What stays out of the public repositories

`rimelight` and `rimelight-native` are public. Exported game data, type files, formula cases with real values, design text and packs never go into them. Their tests use made-up content. Real data and cases live in GrandTale or the private bucket. Types generated for Rust and TypeScript would reveal unreleased fields, and the website deploys from its repository, so none are generated: these two repositories only get generic code that reads types as data. This plan may be public, and lives in Space's `PROJECT.md` (D37). It never contains real game values.

---

### 5. Content model

Everything versioned is a **record** with a permanent UUID. One mechanism handles history, diffs, releases and restore for all of them.

| Class | Meaning | Example |
|---|---|---|
| `type` | Structure. Written as a file in GrandTale, uploaded to Space, generates code. | Monster |
| `kind` | Category within a type, with colour, icon and order. Data only. | Item > Ore |
| `entity` | One thing in the game | Copper Ore |
| `curve` | Level to value table | Hero experience |
| `formula` | Named calculation | Physical damage |
| `case` | Inputs with an expected result | Level 10 Aeneas, attack = 42 |
| `settings` | One-off gameplay values | Estate limits |
| `page` | Block document, attached to an entity or standalone. Internal standalone pages stay outside releases (5.7) | Lore, guide, design doc |

#### 5.1 Identity

- **UUID:** permanent, never reused. Existing UUIDs are kept.
- **Key:** readable name such as `item.ore.copper`, unique in Grand Tale. Editable until first live, then permanent.
- **Player code:** `#101`. Allocated by the server from the existing per-type ranges, never reused.
- **Wiki address:** the plural of the type and the key without its first part, such as `items/ore-copper`. A page can have another one in its `address` field. When an address changes, the release that changes it redirects the old one.
- **Lifecycle:** active or retired. A record that has been live is never deleted. A retired one stays visible in a player's inventory, never drops, and its wiki page says it is no longer available. Checks refuse active drop tables, recipes or gates that use it.

#### 5.2 Fields

| Group | Field kinds |
|---|---|
| Text | text, rich text, translated text, translated rich text |
| Numbers | integer, decimal (declared number of places), percent, duration, date and time (UTC) |
| Simple | boolean, enum, colour, image |
| Links | reference with allowed types (or to a kind, meaning everything in it and its sub-kinds), curve, formula, local reference (to another list item in the same record, for quest steps and dialogue), part reference (to a list item in another record, such as one step of a quest) |
| Structure | list, struct, variant (one of several shapes, for gates and card effects), per-level table |
| Unreal | binding slot: declared here, filled in Unreal |

Writing a quest, a dialogue, a vendor and an achievement on paper in P0 added these rules:

- **Shared shapes:** a struct or variant used by several types, such as a gate, a cost or a reward, has its own file. A variant may contain itself, so gates can say "all of" and "any of". Checks limit how deep values nest.
- **Kept list items:** a list can be marked as kept, when players' progress stores its item ids: quest steps, achievement tiers, vendor stock. Once live, such an item can be retired but not deleted, like a record.
- **Bindings in lists:** a binding slot can sit inside a list item, such as the voice of one dialogue line, and can have one value per language.
- **Runtime tokens and plurals:** a translated text can declare tokens filled in while playing, such as `{count}` or `{player_name}`, and has plural forms for each language. Rust and Unreal use the same syntax. Where only live data is known, such as the wiki, a declared example value is shown.

- **Shares:** a whole number in a list's parts can be marked as a share: how often the item is picked, compared with the others, such as a drop's weight. The `public` pack shows the sum of the hidden items' shares as "other", so the chances people work out from it are right.

Each field has a label, help text, unit, limits, group, whether it is required or translated, and **where the game needs it**: server, client, or neither.

Fields, enum options, variant cases and struct members each have a permanent UUID, which `gtc` writes into the type file when they are added. Two names sit on top:

- **Label:** free to change.
- **Code name:** used in packs and C++. Changing it needs a new build.

Stored bodies and diffs use UUIDs, so renaming never looks like delete-and-add. List items have ids, so lists are compared item by item. Packs and committed JSON use code names, so they are readable.

Integers are limited to ±(2^53 − 1). Decimals are stored as scaled integers.

#### 5.3 Changing a type

A type is changed in its file, with Git as the history. `gtc types push` checks the files and uploads them. Pushed types are a draft like any other: Space shows the new fields, marked "next build", and a release uses them only once they are marked ready. Until then releases compile with the live types, and a value in a new field is left out with a warning. The draft keeps that value and stays open (6.1).

Because fields have permanent UUIDs, most changes need no migration:

- **Rename:** nothing to do; stored values use UUIDs.
- **Add:** records without a value use the field's default. A required field without a default is refused.
- **Remove:** the stored value is ignored.
- **Convert, or move into a struct:** the file gets a new field and states where its value comes from. `gtc types push` converts the affected records into drafts for review. A change without a safe conversion is refused until a converter is chosen.

Each release pins the exact type files it was built with.

#### 5.4 Internal and not-listed marks

A **page** starts internal, whether it stands alone or belongs to an entity. Publishing it is a deliberate change that goes through a release. Its blocks are public by default, so the whole page appears except for blocks marked internal. An entity whose page is internal still has a wiki page with its facts and codex text, without the longer blocks.

Everything else is public by default. "Internal" can be set on a record, field value, list item or page block, with an optional list of roles. The release page lists every record and page that becomes public for the first time.

- Internal content never reaches the wiki, companion app, Compendium, search or patch notes.
- If the game server needs the value, the server pack contains it. For example, a hidden drop chance is only in the server pack.
- A value the game client needs can't be internal (D24). Staff make it server-only, mark it not listed, make it public, or keep it in a draft that isn't ready.
- **Not listed (D24)** can be set on a record, field value or list item. The client pack contains it with its mark, and the game uses and shows it normally, for example a hidden boss's name when a player meets it. It never reaches the wiki, companion app, Compendium, their search or patch notes. In chat its name stays plain text, exactly like a name that doesn't exist, and looking up its `#code` finds nothing. Public text that would reveal it is adjusted as for internal content. Players can still see its text in the game, so it needs translating. Removing the mark lists it among what becomes public for the first time.
- A formula that uses a not-listed value still runs in the game client. For public output it follows the same rule as an internal one: the result is left out, or published as a fixed value if staff mark it as public.
- A formula that uses an internal value runs only on the server. If staff mark its result as public, the result is published as a fixed value, and the companion can't recalculate it.
- Public text that would reveal it is adjusted. A hidden drop appears as "Other", so the visible chances still add up.
- **Role limits are a gate on showing content (D25).** The server leaves out any block, field, list item or record whose roles the reader doesn't have, as `filterBlocks` already does for blocks. Space and MCP tools use the same gate.
- Opening a page for editing sends its whole live document. So editing a page with role-limited blocks needs those roles; others read it without those blocks.
- Entity forms show that a hidden field exists, without its value. Saves are per field, so saving never overwrites something the editor can't see. Where-used, search, comments and history leave out anything the reader can't see.
- Role limits are refused on values the game server needs (A7).
- Patch notes and "changed in" history compare public output only, so removing an internal or not-listed mark never reveals older values.
- Marking something internal or not listed affects later releases, until a version from before the mark is restored (D30). Space offers to remove the older public files too, and warns that copies may exist elsewhere. Older client packs stop being served once no server uses them (8.4), but game builds that contain them can't be recalled.
- Internal text doesn't need translating.

#### 5.5 Display and text

- **Layout:** each type defines its sections and facts once, in its type file. The compiler turns it into a **view**, and the wiki, Compendium, planner and Space preview all draw that view. Built as "pages" in the packs: for each record, its type, its texts and its facts, with links to other records. `reads` in a type file says how a part is written as a sentence, and `unshown` leaves a field out.
- **Live values:** a fact is either a fixed value or a formula with inputs. The default view uses level 1 with no gear and says so. The planner and in-game tooltips use the player's real values.
- **Tokens:** descriptions write `{damage}` or `{cooldown}`. Pages use an inline value node. Nobody types a game number into prose.
- **Codex:** each entity has a short `description` and a limited rich-text `codex` field, shown in the game and at the top of its wiki page. Longer blocks appear only on the web and in Space.

#### 5.6 Languages

1. The language codes are `en`, `pt-BR` and `es`, the same in Space, the website, the API and the game (D32). English is the source text. Translations sit beside it in the same record.
2. Each language is **on** or **off**. Players can choose only languages that are on. Staff can translate into any language at any time.
3. A release can go live only when every public or not-listed text is translated in every language that is on. Gaps that are already live, which only a restore can cause, just warn (D20). They block a release that adds or changes that text, or switches that language on.
4. When English text changes, its translations are marked "check". A translator edits or confirms each one; confirming takes one click.
5. If a text is ever missing, players see English. This can happen only after restoring an old version.

To add a language: add it as off, translate, then switch it on in a draft of the language settings. The on/off list is part of the release, so work on a new language never holds up a fix. A language that needs new fonts also needs a game build.

#### 5.7 Internal docs

An internal standalone page, such as a design doc, is a record with a UUID, history, comments and co-editing, but it isn't release content.

- Edits save directly. There is no ready mark, candidate, approval or version number, and staff always read the latest text.
- It is in no pack, and release checks ignore it.
- Its links and value nodes show the live release's values. One that no longer resolves is shown as broken in the page.
- Role limits work as in 5.4, and Space search and where-used include it.
- Publishing it turns its current text into a draft that goes through a release. From then on it is release content, even if it is made internal again.
- An internal page attached to an entity belongs to that entity's content and does go through releases.

---

### 6. Drafts and releases

#### 6.1 Drafts

1. Every edit goes into the draft of its record or page, except in internal docs (5.7). A draft starts from the live version, and there is at most one per record.
2. A draft is marked **ready** when it may be released. Unfinished work stays unmarked, and its live version stays as it is. This is how an unfinished page stays out of a release.
3. A ready draft can't depend on a record that is neither live nor ready. Space lists what is missing.
4. Entity edits are saved per field with a revision check, so two people can't silently overwrite each other.
5. Pages use the existing live co-editing, with one document per page draft.
6. A candidate takes every ready draft. The release manager can leave some out, which stay ready. This is how a fix goes out while a bigger version is in test.
7. Building a candidate freezes the contents as immutable revisions. Later edits need a new candidate. When the release goes live, a draft with no later edits is closed; one with later edits stays open on top of the new live version. A draft also stays open if the release left out some of its values because their fields aren't live yet (5.3). It then holds only those values, and is no longer marked ready.
8. Discarding the draft of a record that was never live frees its key, but not its UUID or code.
9. If a restore changes a record that has a draft, Space marks the draft, and someone chooses to keep it or start again from live.

The known limit: one record can't have two different drafts, such as a small fix now and a rework for 0.5. The fix then goes out with the rework, or the rework waits.

#### 6.2 Updating an open page

Block ids must be unique in a page, and every write path checks this.

Updating an open page, for example from an MCP tool, never replaces the whole document, because that would drop text someone is typing. Space computes the smallest set of block changes and sends it to the room with the document version it read and the base revision. The room applies both together, or refuses if either changed, and Space recalculates. Freezing locks the room, saves its contents, then records the revision.

#### 6.3 Channels

| Channel | Contents | Who sees it |
|---|---|---|
| **dev** | Live plus every draft that passes the checks, built with a button in Space or `gtc build dev` (automatic later, 7.3) | Staff builds |
| **test** | One candidate per slot. There are two, `hotfix` and `next` (D31). A candidate that needs a new build goes to `next`, any other to `hotfix` | Staff and testers |
| **live** | The current release | Everyone |

- Two slots let a 0.4.4 data update be tested while 0.5 is also in test. Once 0.4.4 is live, 0.5 is rebuilt on top of it and tested again (6.4). Both slots use the test database.
- In dev, a draft that fails a check is left out with a reason, so dev always builds. Dev builds are kept for 7 days, or longer while pinned by `gtc pull` (7.3).

#### 6.4 Release classes and steps

The compiler compares a release with live and gives it one class. A mixed release takes the heaviest class in it. Nobody can lower a class by hand.

| | Text fix | Data update | Game update |
|---|---|---|---|
| **What changed** | Only display text, labels, translations, pages, web images, internal and not-listed marks that leave the game data unchanged, and switching a language on or off | Numbers, curves, formulas, drop tables, recipes, settings, display layouts, a kind's colour, icon or order, an internal or not-listed mark that changes the game data, new or retired entities that use existing behaviour, a new compiler version that writes the same format | Fields, enum options, variants, code names, "used by code" marks, a new pack format, a language that needs new fonts, or anything that needs new code, art, maps or sound |
| **Path** | Approve, live | Approve, test, live | Approve, test with the new build, maintenance, live |
| **Wiki and companion** | At once | At once | When maintenance ends |
| **Game** | Next match, zone change or restart | Next match, zone change or restart | New build |
| **New build** | No | No | Yes, everyone must update |
| **Version** | Patch, 0.4.2 to 0.4.3 | Patch, 0.4.3 to 0.4.4 | Minor, 0.4.4 to 0.5.0 |

Any change not listed counts as a data update. For a text fix, the compiler also confirms that the `server`, `client` and `rules` packs differ from live only in display text, marks and the Compendium view. Any other difference makes it a data update. For example, marking a formula's input internal moves that formula to the server (5.4), so it must be tested. A changed structure is found from the fingerprint (9.6). The compiler can't see new Unreal behaviour or art, so a draft also has a "needs a new build" switch, which can only raise the class. The owner may choose a **major** version for any release. A text fix or a data update reaches the game without a build (9.6).

Steps:

1. **Candidate:** start from the ready drafts (6.1). When the uploaded types differ from the live ones, the candidate either takes them or keeps the live types. Keeping them lets a fix go out while new fields wait for their build. A draft that uses a new field waits too, and is listed. Space checks and compiles `0.5.0-rc.1`, and shows its class.
2. **Approve:** a reviewer sees the diff, generated patch notes, warnings, the class, and what becomes public for the first time.
3. **Test:** the candidate goes to a slot. A text fix skips this step.
4. **Live:** a release manager types the version number. The same stored bytes go live as `0.5.0`; nothing is recompiled. A game update follows 6.5.
5. **If live moved since the candidate was built**, a new rc is needed, and the full compile is always repeated for it.
   - The **review** carries over only if the releases in between touched none of the candidate's records, and the only difference is content already released.
   - The **test result** carries over only if, in addition, everything released since was a text fix. After a data or game update the new rc goes through its slot again.
   - The **game build** carries over if its fingerprint still matches the new rc. A fix released during testing doesn't force a new Unreal build.

Labels are stored outside the packs, so rc.1 and 0.5.0 are the same bytes.

#### 6.5 Putting a game update live

Built. A new server can't start until its release is live, and an old server can't use that release. So the switch happens in a short maintenance, which only the live environment has. Space's Releases page takes each step, on the release itself:

1. **Prepare:** the candidate has passed its test slot, and its build is registered and ready for players to download. Space copies the public files (8.3).
2. **Close the game:** the release manager chooses how many minutes the running servers have. New servers and new players are refused from that moment, and the running servers save and finish by the deadline. Nothing else goes live meanwhile.
3. **Start its servers:** possible once the old servers are gone or the deadline has passed, with the version number typed. From then on a new server gets the new release, and an old build is refused. Only staff can get its pack, so only staff can join.
4. **Check:** staff run a short checklist on the new servers.
5. **Open the game:** the release goes live for everyone in one transaction, wiki included. Players can join once they have updated.

If the check fails, the release manager cancels. The live pointer only moves when the game opens, so nothing has to go back: the release is dropped, its servers are told to stop, and the old build's servers can start again. Cancelling before step 3 keeps the candidate. What staff did on the new servers during the check stays in their accounts. After opening, problems are fixed with a new release or a restore.

The first release of a game needs no maintenance. "Close the game" on the Releases page also closes it without a release, for an emergency; staff can still play on servers that start after the deadline.

#### 6.6 Restore, revoke and block

All three are built. Space calls a revoke "Withdraw".

- **Restore:** never needs a new build, because it keeps the current types. The release manager picks a version, reviews the diff and types the new version number. It is always the next patch number: restoring 0.5.2 while 0.5.6 is live makes 0.5.7. Space builds it from old values under the current types and languages, repeats the full compile, and puts it live. No separate reviewer or test slot is needed. Entities added since are kept as retired, and any value that can't be carried over is listed before confirming. The translation check is skipped (D20). Texts left without a translation are listed in Space until someone fills them. Internal marks, not-listed marks and page visibility come back exactly as they were (D30). If an old internal mark is on a value the game client needs under the current types, that value comes back as not listed, without any role limit, so the restore passes the check for D24. The review lists each one and warns that dataminers can find it. The review lists everything that would become public again, for information; it blocks nothing. Internal docs (5.7) aren't affected.
- **Revoke:** no new server or match may use the release. Running servers are told to finish by a chosen deadline. Rewards they send are still accepted, so players don't lose anything. Servers and players then get the newest release before it that fits their build. If there is none, they are told that the version was withdrawn. It can't be undone; a restore brings the contents back under a new number. The release stays the one that the next candidate is made from.
- **Block:** a separate emergency action for exploits, covering a whole release or one record such as a drop table. Blocked writes are refused permanently. Space shows how many servers are active, warns that their unsaved rewards will be lost, and asks for a reason. A blocked release is also revoked, its servers stop at once, and the block can't be lifted. A blocked record is refused wherever a write names it: as the thing given, or as the source in the reason, such as a drop table. It is also taken out of the rules, so mail and the estate can't give it. The block ends by itself for a release that changes the record, and can be lifted. It doesn't cover dev builds.

#### 6.7 Checks

A release cannot be approved if any of these fail:

- Every value fits its type and limits, and every reference resolves.
- Keys, codes, slugs and block ids are unique.
- Progression curves always rise, and other curves state whether they rise, fall or may do either. Drop tables and recipes are valid, and no active record depends on a retired one.
- Formulas compile, state their rounding, and pass their cases.
- Every token in text resolves.
- Every language that is on is complete, with nothing left to check, apart from gaps that are already live (5.6).
- Nothing internal or not listed affects public output. The compiler builds the public output twice, the second time with every internal and not-listed value replaced by a different valid one. The `public` and `web` files, the Compendium view and its index, search entries and generated patch notes must be identical. Two things are handled apart: a result staff marked as public keeps its value from the first build, and a drop table's visible shares and "Other" total may differ.
- No public fact, token or formula result uses an internal or not-listed value, unless staff mark its **result** as public.
- The client pack contains nothing internal. Values only the server uses appear in it only as public facts in the Compendium view (D34), never as game data. An internal value that the client needs is an error (D24). Not-listed content in it carries its mark.
- No record that has been live is missing.
- Gates the API enforces use only conditions it can check.

Separately, the release page shows the release's **class** (6.4) with the reasons, and everything that becomes public for the first time.

#### 6.8 Roles

| Role | Can do |
|---|---|
| Viewer | Read content, except role-limited parts |
| Editor | Edit drafts and mark them ready, and edit internal docs |
| Schema editor | Also upload types, and change formulas and gameplay settings |
| Reviewer | Approve candidates |
| Release manager | Promote, restore, revoke and block |
| See everything | Read all role-limited content. Needed to build dev or a candidate, but not for `gtc pull`. |

Approving a candidate that changes types, formulas or settings also needs the schema role. AI agents connected through MCP act with the rights of the person who signed in. They can edit, mark ready, approve, test and release (owner, 2026-12-26), and are told to ask that person first. Withdrawing a release, blocking, maintenance and opening the wiki stay with people. All actions go to the existing audit log.

In the code the roles are `game_editor`, `game_schema_editor`, `game_reviewer`, `release_manager` and `game_see_all`. Admins have every right, and give the others on Space's Roles page. Every staff member can read.

How the gate works:

- Something internal can be limited to any of these roles, and whoever has one of them sees it. A limit in the draft or in the live version counts for both, and for older versions.
- Making and restoring releases, backups and downloading packs of a release need "See everything" too. An approver who can't see everything can approve only a release that changes nothing hidden from them.
- A save by someone who can't see a part keeps that part. The server refuses to remove or discard something with a hidden part in it, and refuses a limit that would shut out the person saving it.

---

### 7. Compiling releases without a server

#### 7.1 How it works

The Rust core compiles on the computer of the person making the release, inside Space or through `gtc`. The server only stores, checks permissions, and moves channel pointers. Three stages:

1. **Record:** apply the current type (5.3), normalise, and list outgoing links.
2. **Link:** add names of linked records and back-links, remove internal content, build views and search entries.
3. **Assemble:** write packs, one web object per page and language, and indexes.

Every build is a full compile. There is no cache (D46).

Downloads are incremental: Space already has unchanged revisions and fetches only new ones. Uploads are too, because files are named by hash.

#### 7.2 Trust

- Only a reviewer or release manager who also has "See everything" may upload a candidate, because the `staff` pack includes role-limited content. `gtc pull` doesn't need it: it builds only game packs, which never contain any (A7, D24).
- **When there is a second reviewer (D28)**, the approver's app also does a full compile before approval. Its hashes must match the upload. With one person, the same computer would do both, which isn't an independent check.
- A mismatch blocks approval. There is no override; build the candidate again.
- A candidate records its compiler version. If the approver's app has another version, it says which one to install, or runs the matching `gtc`. Each `gtc` version is kept in the private bucket until no open candidate uses it.

**The server checks, without opening a pack:**

1. The uploader's permissions.
2. When a revision is saved, its SHA-256 matches the submitted bytes. Bodies have a size limit, set in P1.
3. The live record list with the candidate's frozen drafts applied gives the candidate's content hash. This is done in SQL.
4. Each file is stored with its SHA-256 as the integrity check. P1 confirms that storage refuses a mismatch.
5. Every file named in the manifest exists. This runs in batches and saves its progress.
6. Once the second compile is in use, the approver's hashes equal the candidate's, from the same compiler version.

The server can't confirm that pack contents are right. That depends on trusted staff and the full compile.

#### 7.3 Dev builds

- The editor sees their own changes in Space's preview immediately, without a build.
- **At first**, dev is built on request: a "Build dev" button in Space, or `gtc build dev`. The build list, sequence number and 7-day storage below apply from the start.
- **Automatic builds come later (D28)**, when several people edit and waiting for the button gets in the way. The lease below is for them. It lives in a Durable Object, not in Postgres (7.5).
- After 10 seconds without edits, one open Space desktop app with "See everything" asks for the build lease. The lease lasts 60 seconds, is renewed while building, and carries a number that rises each time.
- The build starts from a server-made list with a sequence number: the live release id, plus the exact revision or saved contents of each changed item. It never lists unchanged records. Dev moves only if the lease number is current and the sequence is higher than the one dev has now. Otherwise the result is discarded.
- The list and the changed contents are kept for 7 days as one file in the private bucket, with a single database row per build. An edit made during a build starts another one.
- **Pulled builds.** `gtc pull` from the current drafts registers its result as a dev build, so the API knows it, without moving the dev channel. It uploads only the `server`, `client` and `rules` packs. The build is pinned to the Git branch it was pulled on and kept beyond 7 days, because a `content.lock` uses it. The next pull on that branch moves the pin, and `gtc pins` lists and removes old ones. A build that is no longer the newest of its branch or of dev is forgotten after 7 days. Its files stay in the bucket for now, because they are small (P1).
- **Pulling without "See everything".** The server leaves out what the person can't see and marks those records as filtered. Their revision hash can't match the shortened contents, so the server also sends a hash of what it sent, and `gtc` checks the download against that. The content hash still uses the original revision hashes. The game packs come out the same, because they never contain role-limited values (A7, D24).
- If nobody eligible has Space open, automatic builds wait. The button and `gtc build dev` still work.
- Edits from phones, the Space web app or MCP are picked up the same way.

#### 7.4 Moving to a server later

The compiler is a plain library with a command-line tool. If the plan changes, a Cloudflare Container or GitHub Action can run the same tool without changing any format.

Space's release workflow currently runs in GitHub Actions. Space and `gtc` must also be buildable and publishable from a local command, so a compiler fix never waits for Actions minutes.

#### 7.5 Free plan rules for the server

- No request parses or validates a whole release. Large files are streamed from storage.
- Lists are paged. Saves touch only the records edited.
- The wiki reads one prebuilt object per page.
- The API's `rules` data is split into small files by record id. A request loads only the ones it needs and keeps recent ones in memory. P1 measures a cold request.
- **Nothing polls Postgres.** Neon bills compute while the database is awake, and a 5-minute poll already used up a month's allowance. Server heartbeats, the build lease and "is there a newer release" checks are answered from a Durable Object or cache. Postgres is touched only when something changes.
- P1 measures CPU time, request counts, database size, database compute hours (live and test databases together) and storage operations against current free limits. Limits change, so they are checked then and not assumed here.
- **Free limits, read from the official pages on 2026-12-23:**

| Service | Free limit | What it means here |
|---|---|---|
| Neon | 100 compute hours a month, 1 GB of data, 5 GB of outgoing traffic, all per project | The smallest database uses 0.25 an hour, so it can be awake 400 hours a month, about 13 hours a day. Awake all day needs about 180. When the allowance runs out, the database stops until the next month. It sleeps after 5 minutes without use. That is enough for development; how often to save player progress is decided when there are players. |
| Workers | 100,000 requests a day, 10 ms of CPU per request, 50 outside and 1,000 internal calls per request | Batches must be small, as 8.3 says |
| Request body | 100 MB | Larger packs need an upload in parts |
| Hyperdrive | 100,000 database queries a day | Shared by the whole site |
| Durable Objects | 100,000 requests and 13,000 GB-seconds a day, 1 GB per object, 5 GB in total | One object awake all day uses about 10,800 GB-seconds |
| R2 | 10 GB, 1 million writes and 10 million reads a month | The files moved to the private bucket already take about 4.9 GB |


---

### 8. Storage, packs and API

#### 8.1 Tables

They live in the existing Postgres and are created by the website's normal migrations. Use standard Postgres only, because a move from Neon to PlanetScale is planned.

| Table | Purpose |
|---|---|
| `gc_records` | Identity: UUID, class, type, key, player code, first live release |
| `gc_revisions` | Immutable contents, hash, type revision, author, time |
| `gc_drafts` | One per record: action, base revision, working contents, ready mark, "needs a new build" switch, last editor |
| `gc_page_rooms` | Live co-editing state per page draft and internal doc |
| `gc_releases` | Label, class, parent, status, hashes, compiler version, approver, notes |
| `gc_release_items` | Only the records that differ from the parent release, with their revisions. The full list is one file in the private bucket. |
| `gc_live_items` | The full record and revision list of the live release, updated when a release goes live |
| `gc_public_changes` | What readers notice of each record in each release, written by the compiler from public output only. Patch notes and "changed in" come from it |
| `gc_public` | The release the wiki was opened with, by whom and when. No row means it is closed |
| `gc_type_sets` | The type files a release was made with |
| `gc_backups` | When each full export was made |
| `gc_dev_builds` | One row per dev build: sequence, hashes, list file, time, and the branch it is pinned to, if any |
| `gc_channels`, `gc_channel_history` | Current release per channel, and per test slot |
| `gc_refs` | Where each record is used |
| `gc_blocks` | Blocked releases and records, each with its reason, and when it was lifted |
| `gc_maintenance` | Each time the live game was closed: its release, the deadline, the steps, and how it ended |
| `gc_game_builds` | The release and the server and client fingerprints of each build that may play on live |
| `gc_suggestions` | Player suggestions |
| `gc_redirects` | Old page addresses, each with the record it leads to |
| `gc_public_files` | The public files that were copied, by hash, with the text the website searches and whether the live release has them |

#### 8.2 Hashes

- **Revision hash:** SHA-256 of canonical JSON, computed by the Rust core before saving. The database never re-creates the bytes.
- **Content hash:** SHA-256 over the sorted list of record ids and revision hashes.
- **Pack hash:** SHA-256 of the exact stored file.

Readers get the pack hash from the authenticated API and check the download against it. No separate signature is needed.

#### 8.3 Packs

| Pack | Contains | Stored |
|---|---|---|
| `server` | Everything the game server needs, all languages | Private |
| `client` | What the game client needs, plus the Compendium view with its public facts, all languages, nothing internal; not-listed content is marked | Private, served to signed-in players |
| `public` | Everything public, for the companion | Public after going live |
| `web` | One object per page and language, plus indexes | Public after going live |
| `rules` | Ids, caps, costs, rewards and gates for the API | Private |
| `staff` | Everything in the release, including internal content | Private |

- The private bucket (D33) holds all packs, under `game-content/`. Only `public` and `web` files and their images are ever copied to the public bucket, and none before P5 (D39).
- Images are uploaded straight into a record and stored by their hash, so no later edit can change a release.
- **Going live has two steps**, because it can't fit in one request on the free plan. The release manager's app first asks the server to copy missing public files, up to 40 at a time, until none are left. It can be stopped and started again. When all are present, the server moves the live pointer in one transaction. While the wiki is closed there is nothing to copy, so only the second step runs.
- **Public files:** the `web` pack is a list plus parts of 200 pages each, all private. The server copies the pages out of the parts to `game-content/<title>/files/<hash>.json` in the public bucket, and images next to them. `live.json` names the live version, its indexes, its pack and the redirects; `releases.json` and `releases/<version>.json` hold the patch notes. A page view reads two or three of these small files and never the database. Without `live.json` everything answers "not found", which is how the wiki is closed.
- **Leak check:** the core compiles each release a second time with every hidden value changed. If the `public` pack differs, apart from the "other" shares, the release can't be made.
- Files are named by hash and contain no version number; pages read the version from the live release. Only changed files are written. P1 measures storage writes for a normal release and for a type-wide change.
- Drive, canvases, project pictures and avatars used to share the public site bucket. They moved to the private bucket on 2026-12-23 (D33).

#### 8.4 API

**Space** (staff): `/v1/game-content/…` for records, drafts, types, uploads, approval, channels, blocks, suggestions and game builds. Agents use the same rules (8.6).

**Game server:** the release for its channel, pack download, a report every minute, and signing off when it stops. The running servers are listed in a Durable Object, one per game, so a report never touches Postgres. Staff see the list and register builds through Space's API.

**Game client:** client packs. Any signed-in player can get the live release, and an older one only while a running server still uses it, so a player can rejoin a match. Other old releases are available only to staff. Test packs need a tester or staff role and dev packs a staff role, checked on every download. They return "not found" to anyone else. Server packs are available only to game server credentials and staff.

**Public:** current live version, `public` pack, lists and pages, release history, "changed in" history per record, patch notes and search, at `/v1/game/<title>/…` on the website. Signed-in players send and follow their suggestions there. Everything answers "not found" until the wiki is opened (D39).

#### 8.5 Search

Space searches the drafts and live content it already holds, and the MCP search reads the same records. The role gate has removed what the person can't see from both, so neither finds it. The website uses Postgres full-text search on `gc_public_files`, where only the public pages of the live release count. The game and companion use an index prebuilt in their pack, without not-listed content.

#### 8.6 Agents (MCP)

Two servers on the website give AI agents everything a person can do in the apps:

| Server | Address | For |
|---|---|---|
| Space | `rimelight.com/v1/mcp` | Staff: projects, people, mail, drive, canvases, todos and notes, pages, game content, players' posts and suggestions |
| Companion | `rimelight.com/v1/player/mcp` | Players: the database, patch notes, deck codes, decks and guides, authors and corrections. Reading needs no account |

- A tool calls the route the app itself calls, as the person who signed in, so rights, checks and the audit log are the same. The log names the agent's program with "(MCP)".
- To connect, add the address to the agent's app. It opens the browser for the normal sign-in, once. The session can be ended like any other.
- `mcp-tools.ts` in the website's `src/space` lists the tools as data. A new route needs a tool there, or a reason in `LEFT_OUT`; `test/mcp.test.ts` fails otherwise.
- **Releasing:** `mark_content_ready`, then `gtc release` in the game's folder compiles the candidate (the server can't), then `approve_release`, `test_release` and `release_live`. `gtc restore` brings an older version back.
- **Left to people:** withdrawing a release, blocking, maintenance, which a release with a new build needs, opening the wiki, approving versions of company pages, and changing or purging the audit log. Left to the apps: compiling, live connections, small pictures, and files over 10 MB.
- What an agent saves for a player is private until the player asks to share it. Companion tools take cards and pages by name.
- A canvas is changed through its live room, so whoever has it open sees it at once.

---

### 9. Unreal

#### 9.1 New module: `GrandTaleContent`

- Generated C++: a data struct and a reference struct per type (`FGTMonsterData`, `FGTMonsterRef`), enums and variants.
- Reference structs are plain structs holding a UUID, so they work in Blueprints, levels and details panels. Each gets a picker filtered to its type.
- **Entities are identified by UUID everywhere in the game**: inventory entries, loot, recipes, gates, commands, replicated data, notices and saves. The gameplay tags that name entities, kinds and curves are deleted. Tags stay for UI, logs, input, commands and GAS.
- Constants are generated only for records marked "used by code", so unreleased names don't end up in the game files.
- Pack loader, snapshot, formula evaluator and text source.

#### 9.2 Snapshot

`FGTContentSnapshot` is an immutable view of one release. It replaces every definition asset. `FGTEntityIndex` stays as the display index of a snapshot: names, colours, icons, player codes and what links where, built only from the pack and the bindings. It belongs to the **GameInstance**, because the editor runs several at once, and changes only between worlds. A match keeps its snapshot to the end, and a reconnecting player loads that same one.

#### 9.3 Bindings

`UGTEntityBinding` assets attach Unreal things to an entity: pawn, mesh, ability class, map, icon texture. They are the cooker's starting point, because Unreal can't see references inside a JSON file. An editor command, `GTImportContentArt`, downloads Space images and creates the textures. Until the next build, a new entity shows its kind's icon in the game.

A shipping build cooks only bindings whose entity is in its locked release. To ship art early for a later event, mark the binding "Ship early" and give its assets neutral names. The build lists every such binding.

#### 9.4 Text

- Content text registers with Unreal's localization as its own text source, keyed by record and field. This lets each player see their own language even when the server sends the message.
- Messages such as notices send record ids and amounts, not finished sentences. `Client_Log` and `FGTNotice` are rewritten this way.
- P1 checks it as it is built: English server, Portuguese client, and changing language while playing.

#### 9.5 Abilities, stats and formulas

- An `Ability` type holds cost, cooldown, ranges, scaling, unlock level, text and the formulas it uses. The ability class comes from the binding.
- A shared base ability reads its record and passes damage, cost and cooldown into GAS using SetByCaller, as the hero attack already does.
- **One stat order**, stored as data: base, flat, additive percent, multiplicative percent, limits, rounding. The game calculates every stat with the shared evaluator, temporary effects included, and gives GAS the rounded result. GAS keeps track of which effects are active and for how long, but doesn't do the stat maths: P0 found that its 32-bit maths rounds differently.
- **Formula language:** `+ - * /`, min, max, clamp, floor, ceil, round, comparisons, choose, curve lookup and whole-number powers. No logarithms or fractional powers; use curves. Rust parses it, and C++ only runs the compiled form.
- Division by zero and overflow are errors when provable. Otherwise the result is 0 and a log entry.
- **Numbers:** formulas calculate in 64-bit floating point in both languages. Every formula and stat declares its decimal places, and rounding happens once, at the end, by the same rule. Unreal's ability system stores attributes as 32-bit floats, so a stat in GAS must stay below 8,388,608 after multiplying by 10 for each decimal place: 8,388,607 for whole numbers, 838,860.7 with one place, 83,886.07 with two. Larger stats stay outside GAS. Values are compared after rounding, including those with temporary effects.
- The module forces precise maths in every build type. The formula cases also run in the game's automated tests.
- **P0 results (2026-12-23), outside Unreal:** 200,000 random cases gave the same results in Rust, WebAssembly (run in Node) and C++ built with precise and with fast maths. Formulas written directly in C++ did change with fast maths, so shared rules must go through the evaluator. A result that falls exactly on a half can round differently from hand arithmetic, in about 1 of 8,000 random stat cases, but every language gives the same answer. Unreal's own stat order in 32-bit maths was off by one in 0.06% of whole-number stats up to 1,000 and 4.6% up to 1,000,000.

#### 9.6 Starting up and joining

**Built.**

**Server:** names its build (the release in its `content.lock` and its fingerprint) and asks for the newest release that has been live on its channel, isn't revoked and matches. It downloads the pack and checks the hash. It looks for a newer release before each match or world load, and otherwise at restart. A test credential names its slot in its `slot` column, `next` unless the script that makes it says `hotfix`. On live, a build made with a release older than the last game update is refused (D22), and so is one that isn't registered.

Hub and zone servers run for a long time, so they restart daily by default, after telling players (`-GTRestartHours=` changes it). A server that finishes lets nobody else in, and stops when it is empty or after 10 minutes. It then has to be started again by whatever runs it. The "Servers" button on Space's Releases page shows which release each server runs, how many players it has, whether it plays its own build's pack or has gone silent, and can tell one to restart. Until orchestration exists, someone restarts them by hand.

If the API can't be reached, the server uses the pack in its build and reports that. On live it does so only if that pack's release has been live; a build made from a candidate that never went live has no usable fallback until its next `gtc pull`. It keeps the last list of revoked and blocked releases it received (`Saved/GameContent/stopped.txt`) and refuses a pack on that list. When the API answers again it checks at once, and drains if its release was revoked or blocked. A server that has never reached the API can't know about a block; its rewards are still refused by the API. If the API answers but no release fits, or the only fit is revoked or blocked, the server refuses to start and says why.

**Client:** gets the newest release of its build behind the loading screen before each map it opens alone. To join a server it sends the hash of its pack. The server rejects a mismatch and names its release and pack, and the client downloads that pack and retries once. With matchmaking, the address, release and hash will arrive together, so the first try is right. A client whose build is too old is told to update instead. Before it joins it also asks for its release, so during maintenance it says that the game is closed. Changing zone repeats this behind the loading screen.

Matchmaking and zone orchestration don't exist yet, so the console command `gt.Join <address>` joins a server directly.

**Fingerprint:** a hash of the game-visible structure. Labels, help and layout don't count. The server and client each have their own, because some fields are server-only, and a build registers both. Fingerprints let two versions be developed and tested side by side. On live only one structure is in use at a time. The pack format version is part of the fingerprint.

#### 9.7 Tools and workflow

- `gtc pull` updates `content.lock`, the baked pack (readable JSON, committed) and generated code. It accepts a release, a candidate or the current drafts.
- `gtc types push` uploads the type files to Space (5.3). Code is generated from the files in the repository, so the two are always committed together.
- `gtc check` makes two separate checks: the generated code matches the type files in the repository, and the baked pack matches `content.lock`. While a type is being added, its files and code may be newer than the lock; the game then refuses the baked pack and asks for a new `gtc pull`. On a release branch, and when a build is registered, the type files must also match the locked release. It runs as a local commit hook, not in GitHub Actions. `gtc build register` repeats the check and refuses a build that doesn't match its own lock. A registered build stays valid for later candidates with the same fingerprint (6.4), and unregistered shipping builds can't join live. Run the editor's data validation before registering a build: every UUID held by an Unreal asset, level or binding must exist in the locked pack, and no loot table, recipe or gate still in Unreal may use a retired entity. The release checks in 6.7 can't see Unreal assets, so this is what catches an item retired in Space, or by a restore, that a loot table still drops. So far the validation covers bindings; the rest is added with the first loot table, recipe or gate that stays in Unreal. A release branch may lock to a release or an approved candidate, never to drafts. A game update needs this, because its build is made before the release goes live and the structure is the same.
- Play In Editor uses the baked pack. `-GTContent=dev` or `-GTContent=test` overrides it, except in shipping builds.
- The server pack is included only in server builds.
- The Entity Manager is a read-only browser with "Open in Space" and a binding editor. Space has no address for a single record yet, so the button copies the record's id and opens Space.

**Adding a type:** write its file, generate the code, upload it with `gtc types push`, fill in entities in Space, run `gtc pull`, write the behaviour, register the build, then release it as a game update (6.5).

---

### 10. Game API

- Load the `rules` pack and delete the hand-written caps, ids, curves and estate limits. **Built**, except that a caller without a release still gets the hand-written caps until the P1 cutover.
- Game servers send the release in an `X-Content-Release` header. It isn't part of the retry comparison, so a retry after a restart still works.
- Each ledger batch stores its release, and the reason of each entry names its source record, for scoped blocks and later investigation. **Built.**
- **The API follows the release the game names, not the newest one.** That is the release the game has loaded (9.6), so a changed cap reaches the game and the API together. Clients send the same header when they read values such as caps.
- **The API prices the estate itself, from that release.** The game server only says which facility, expedition or research and which tier. The API looks up cost, reward and limits, and checks every condition, levels included, against the state it stores. Conditions on gameplay tags no longer exist. **Built.**
- **Caps:** a change is over the cap only if it adds and the result exceeds the cap. Spending always works, and the game shows the real balance. Fix the same rule in `GTInventoryMath`.
- **Hero equipment slots and talents:** new tables store each slot's enhancement level and options and, later, talents. Only game servers write them, and enhancement costs go through the ledger. Slots are built with the Crusade combat work, and talents in P7.
- **Expeditions and research** store cost, currencies, reward and release at the start. Claims and refunds use those stored values. **Built.**
- **Environments:** the live database holds accounts, content and live player state. A second database holds test player state and a minimal `users` row with only the id and no personal data, created when a tester first joins with their normal account. Each database has its own server credentials, and dev servers use the test one. Servers and clients both name the environment in an `X-Game-Environment` header, set by the build or launch option. The API requires the header, checks that the player has a tester or staff role before using the test database, and never falls back to the other one. A server refuses a client from a different environment. This covers every player route, including settings and presets. A credential accepts any release that is or was current on its channel, and refuses all others. On the test database, dev servers and staff clients may also use a pinned pulled build (7.3). Nothing is copied from test to live.
- **Local copy (D40):** the website, Space and `gtc` can also run against a local Postgres and local storage, filled with invented content. The whole release path, including live and restore, is rehearsed there. Release history, keys and codes on the live database are permanent, so no trial release is made there. `pnpm run local` in `apps/rimelight.com` starts it at `http://localhost:4330` and writes its session to `.cache/local-copy/session`. `gtc` uses it with `GTC_SERVER` and `GTC_TOKEN`, and Space with `RIMELIGHT_API_URL` and `RIMELIGHT_SESSION`, which leaves the normal sign-in alone.

---

### 11. Space

A **Game content** area in the Grand Tale project.

| Screen | Purpose | State today |
|---|---|---|
| Database | Entities by type, with filters, sorting and saved views | Table exists |
| Bulk editing | Typed cells, ranges, paste from spreadsheets, "multiply by 1.1" | Built: "Edit as a grid" on the list of a type, with a new `DataGrid` component |
| Entity | Form with nested lists and variants, page, history, where used | Mostly new |
| Preview | Wiki and Compendium view while editing | Built, as a choice in the form. Both use the layout of the type file |
| Types | Read-only view of the uploaded types, their fields and layout, and what differs from live. Edited as files (D3) | Small start exists |
| Curves and formulas | Draggable chart, test inputs, cases | Chart display exists |
| Drafts | Everything in draft, by person and type, with ready marks and what is missing | New |
| Releases | Diff, checks, approval, channels, restore, patch notes, opening the wiki, running servers, withdraw, block, and closing the game | Built |
| Pages | Lore and guides as drafts; internal docs saved directly (5.7) | Editor exists |
| Translations | Texts to translate or check, by language | New |
| Suggestions | Queue by status: take into review, accept with the draft that has the fix, or decline with a reason | Built |

Shared format changes:

- Pages gain an `entity` link and a `value` node with no stored names.
- `allowedRoles` and `requiredPermission` stay and become the role gate for blocks (5.4), with the added rule that editing such a page needs those roles.
- The existing `visibility` field stays and is the internal mark for blocks. Blocks have no not-listed mark, because the game client never receives them.

These must be added together to `MAPPING.md`, both registries, both mappings, fixtures, the editor and the web renderer. The diff logic is written in Rust; the current TypeScript version compares only top-level blocks.

---

### 12. Website wiki

- Content is edited only in Space. rimelight.com shows it through a block renderer (D27). The renderer lives in the website, in `src/content`.
- Pages for entities, type lists, lore and guides, with search, all from the live release.
- Each page shows its version and a "changed in" history. Both come from the API, because page files contain no version numbers. Patch notes are generated from the diff. Until a candidate is approved, an introduction can be written in each language and changes can be left out. A change that is left out stays in the history of its own page.
- A page that isn't translated is shown in English and says so.
- Retired entities keep their page, with a notice.
- The old placeholder pages of the wiki and the guides are deleted. The menu links to Guides, Series, Books and Comics stay on purpose, for pages that come later; until then they have no page.
- **Suggest a fix:** signed in, at most 10 a day. It stores the version, record and field or block seen. States: new, in review, accepted (linked to a draft), released, declined with a reason. The player can follow the status. If the account is deleted, the suggestion is made anonymous.

---

### 13. Companion app

**Rimelight Companion** is for players: the game's database, builds, guides, patch notes and overlays. It is free, has no ads, and everything in it stays free. The design, with every screen, is the canvas "Rimelight Companion" (D49). Names and numbers there are invented.

#### 13.1 Structure

| Part | Purpose |
|---|---|
| `apps/rimelight-companion/crates/companion_core` | The public pack, its cache on disk, search, patch notes, and later builds, share codes and planner logic. No Slint, FFmpeg or app crate |
| `apps/rimelight-companion/crates/companion_ui` | The pages of the window and their glue |
| `apps/rimelight-companion/crates/companion_ui_slint` | Compiles that window, apart from the rest, so that a change in the glue doesn't build it again. Its translations are here |
| `apps/rimelight-companion/platforms/desktop` | The Windows app, a thin entry |

- The website's pages are Solid (D6). The formulas of the game (stats, needed by the Crusade planner) come from the same core as WebAssembly, in an npm package `@rimelight/game-core`, built and published from a local command. The few rules of decks and guides (counting, share codes, taking over changes, text to blocks) are written again in TypeScript in the website's `src/content/decks.ts` and `guides.ts`, since they are small and need no exact maths. One share code is fixed in the tests of both, so the two can't drift apart.
- **The public pack is all the app needs to show the game.** Besides the values, it has every public page as the wiki shows it, in each language. The app downloads it once per release (`GET /v1/game/<title>/pack`, with its ETag), keeps it on disk, and searches it itself. It works without a connection from then on, except for pictures it hasn't shown before.

#### 13.2 Frame

- The same frame as Space: rail, side bar, tabs, status bar. The rail has Home and the five Tales, and the side bar follows the chosen one. The same look, with colour from the game's art.
- The status bar shows the game version and whether the content is up to date, the connection to the running game, and the next timer. It doesn't show server status.
- Reading needs no account. Following, making, sending to the game and "what changed for me" need the player's Rimelight account.

| Area | Side bar |
|---|---|
| Home | Home, Following, My builds, Gathering and estate, Patch notes, Overlays, My profile |
| Grand Crusade | Builds, Guides, Database, Maps, My heroes, Patch notes, My builds, Overlays |
| Heartbringer | Builds, Guides, Champions, Boons, Patch notes, My builds, Overlays |
| Tale C | Decks, Guides, Cards, Patch notes, My decks, Overlays |
| Tale R | Build orders, Guides, Units and buildings, Patch notes, My build orders, Overlays |
| AutoBattler | Teams, Guides, Units and synergies, Patch notes, My teams, Overlays |

- A row is there once its page works. A Tale that isn't designed yet has one page that says so.
- **Home** is a personal hub: the builds and authors the player follows and "what changed for me" come first, then heroes, timers and the next step of a build.
- **Gathering and estate** is under Home, because it belongs to the world all Tales share.

#### 13.3 Builds

- A planner is assembled from shared section types. Which ones a Tale uses is release data, and the sections are code.

| Tale | Sections |
|---|---|
| Grand Crusade | Hero, level, abilities, equipment slots with enhancement to +15, talents, stats |
| Heartbringer | Champion, ability order, Boon path, stats |
| Tale C | Hero, counted card list, mana curve, rules check |
| Tale R | Faction, build-order timeline, army list |
| AutoBattler | Board, team list, synergies |

- **Tale C comes first**, because its cards and deck rules exist. Crusade follows when its abilities and talents are designed (P7). The other three wait for their Tales.
- A build stores its Tale, release and choices, and has its notes in it: text with live mentions of game content, stages, videos that load after a click, and maps with markers. A mention always shows the current name and numbers.
- A card shows votes, followers, tags, and whether the build is up to date. It is out of date when a newer release changed something it uses; the app lists what changed.
- Players follow a build or an author. A copy belongs to the player and knows its original: when that changes, the player sees each change and takes it over or keeps their own.
- Visibility: everyone, anyone with the link, or only me. Short web links, plus codes that work offline.
- **Sending a build to the game** turns it into goals there. It never spends or changes anything.

#### 13.4 Guides, authors and moderation

- A general guide is a separate, simpler page than a build. It uses a limited set of blocks: text, headings, lists, images, mentions, maps, videos and embedded builds. The server enforces the list. The web editor starts from the deleted one in Git history, without co-editing. In the Windows app a guide is written as plain text: buttons put in headings, lists, bold, italic, mentions, pictures, videos and decks, and the player can look at it as others see it. `rimelight_editor` isn't used there: with it the window can't be compiled within the memory limit of the development PC. Both editors save the same blocks, so a guide can be opened in either. Maps come once there are map pictures (13.7).
- A picture in a guide is made smaller and written again before it is sent, so it doesn't say where a photo was taken. It is served only while a guide that isn't removed has it.
- Anyone can publish. Staff feature builds, guides and authors.
- A profile shows the published work. Heroes are shown only if the player turns that on.
- Paid support for authors comes later. It is a thank-you: it unlocks a badge and nothing else.
- There are no comments, tier lists, version comparisons or email summaries.
- Reporting and blocking from day one, with a moderation queue in Space.
- Deleting an account deletes its guides and builds, unless the player chooses to leave them credited to "Former player".

#### 13.5 Patch notes and notifications

- Patch notes are the staff's introduction and the generated changes, each marked as a buff, a nerf or a change. A type file says for which numbers more is better; a number without that is a change.
- Notifications appear in the app, from Windows, and over the game. The player chooses per kind and place.

#### 13.6 Overlays

Separate windows over the game, which has to run in borderless mode. In this order:

1. Quick lookup of anything in the database. Alt+Space opens it on the screen the pointer is on; the player can change the shortcut or turn it off under Home, Overlays. It reads what the app already downloaded, so it works without a connection. Escape, the shortcut or a click in the game closes it.
2. Build tracker: the next step of the build that was sent to the game.
3. Price checker: vendor and crafting prices, and market prices once there is a market.
4. Match overlay: only the player's own numbers, never anything about others. In Tale C it counts only the player's own deck.

#### 13.7 What each part waits for

| Part | Waits for |
|---|---|
| Frame, database, search, patch notes, guides, decks, following, quick lookup | Nothing. Built and tested on the local copy (D40) |
| Crusade builds | Abilities, talents and slot options (P7) |
| Vendor prices | Vendors in the game |
| Maps | Map pictures and marker positions |
| My heroes, timers, "game running", sending a build, build tracker, match overlay | A connection between the game and the app |
| Heartbringer, Tale R and AutoBattler builds | The design of those Tales |
| Market prices, author support | Player trade, and a payment decision |

---

### 14. Phases

The work is built as a thin slice first, then widened (D21).

**One source per type.** Each type in 4.1 has exactly one source at any time. Until its own freeze, that is Unreal, and its copy in Space is a read-only preview that each import overwrites (D38). After its freeze, it is Space. Type files are real from the day they are committed, and so are formulas, pages and design docs created in Space. No import touches them. A page for an entity that hasn't moved can be written, but is released only once that entity moves. Translations are part of the entity's record, so they start when its type moves.

**New game content types wait (D26).** From P1 on, vendors, quests, achievements, reputation, dialogue and any other new type get no Unreal definition class. One that can't wait is written as a type file once P2 supports the fields it needs. This keeps the list in 4.1 from growing.

**While both sources exist:**

- A type moves only together with, or after, every type it refers to.
- Assets that haven't moved refer to moved records by UUID, never by tag or asset pointer. The editor check in 9.7 confirms that each one exists and isn't retired.
- The snapshot serves moved types and `FGTEntityIndex` serves the rest. Features that need all entities, such as the Compendium and chat links, use one lookup that asks both. P4 ended this: the index now reads only the pack and the bindings.

#### P0. Proofs

- Export every asset, table and ini value to JSON, and confirm the list in 4.1. **Done 2026-12-23.**
- Prove that a set of formula cases gives the same results in Rust and C++. **Done 2026-12-23** (9.5).
- Look up the current free plan limits. **Done 2026-12-23** (7.5).
- Write type files on paper for a quest, a dialogue, a vendor and an achievement, to confirm that the field kinds in 5.2 can hold them. **Done 2026-12-23:** they couldn't at first, and 5.2 now has what was missing.
- Test stat rounding through GAS (9.5). **Done 2026-12-23:** GAS maths failed, using Unreal's calculation outside the engine, so 9.5 now calculates stats in the shared evaluator.

**Finished 2026-12-23.** What depends on the engine or on the real compiler is checked in P1 (D41).

#### Before P1: cms removal, `pt-BR` and private files

It touches the live website: pushing `rimelight` deploys it at once, and database migrations are applied by hand after a backup.

**Code deployed 2026-12-23, database steps still to do.** The production database is over its monthly compute quota until 2027-01-01, so what needs it is still to do:

1. Compare production's content tables with `src/db/schema/content.ts`, and correct the schema and the migration if they differ.
2. List existing Grand Tale pages, and check for open drafts and live documents that hold `pt` text or old media links. The migration stops if a page it would change has one, because editing rooms keep their own copy that SQL can't reach.
3. Make a backup branch and apply `20261223120000_content_tables`, then the two that add the tables of P1: `20261224001920_game_content` and `20261224021215_game_releases`. The first also changes stored `pt` to `pt-BR` and points old media links to the CDN.
4. Index the published pages for search again. Pages published in Space were never indexed, because only the old package did that. Publishing does it now.
5. Check blog, legal, docs, search and Space content editing on the live site.

What the step covers:

- List existing Grand Tale pages in production.
- Move what is still used out of `packages/cms` into the website: the content tables, Markdown and docs code, middleware, and the block renderer with its blocks.
- Replace the package's two build-time parts. Its migrator creates and alters the content tables and keeps its own bookkeeping table, so those tables move to the website's normal Drizzle migrations, starting from the tables as they are in production, without recreating them or losing data. Its Vite plugin, which runs that migrator, is removed, and anything else it provides moves into the website.
- Then delete the package. Blog, legal, docs and company wiki pages are edited in Space. Also remove the unused `@rimelight/cms` entry from Personal's worker in `rimelight-native`, and the mentions of the package in `rimelight_content` and Space. `idantity.me` still imports a published version. It is outside this plan and keeps that version.
- Change `pt` to `pt-BR` in the website's locale and addresses, the shared `i18n`, `design` and `ui` packages, the gallery app, the block registry, stored content, Space's editor list and the fixtures. Old `/pt` addresses get no redirect (D32).
- Move Space's files to the private bucket (D33, 8.3). **Done 2026-12-23.**

**Done when** nothing in `rimelight` or `rimelight-native` refers to `@rimelight/cms`, a schema change to a content table goes through the website's normal migrations, no code or stored text uses `pt`, blog, legal, docs and Space content editing work as before, and a Drive file, a canvas image, a project picture and an avatar each open in Space but not through the CDN.

#### P1. First slice: Items and Currencies

Both types and their kinds go through every layer, each built only as far as these types need. They move together because an item's value names a currency.

Build it in this order, so the whole path is proven early. The scope doesn't change:

1. One item from its type file, through Space and `gtc`, into a running game and the API, on the local copy.
2. Drafts, approval, the test slot, live, restore and backup, still on the local copy.
3. The rest of both types, then the cutover.

**Step 1 finished 2026-12-23.** A cap changed in Space went through `gtc pull` into the running game and the API, on the local copy. The form got translations and images in step 3, and the game now sends its release and environment to the API.

**Step 2 built 2026-12-23**, and rehearsed on the local copy with invented content: first draft, candidate, approval, test slot, live, a data update, a text fix, a restore of the first version, and a full backup put back into an emptied database, which gave an identical backup. What it settled:

- The **Game releases** page in Space and `gtc` do the same steps with the same core. `gtc` has `release`, `approve`, `test`, `live`, `restore`, `drop`, `releases`, `backup`, and `pull` with a release name.
- Ready drafts can be left out of a candidate.
- A candidate that is no longer on top of live can only be dropped. While a candidate is open, the keys of its records can't change.
- The API accepts a release that is or was live. It accepts candidates and dev builds only in the test environment.

**Step 3 started 2026-12-23.** Done so far:

- **Import rehearsed on the local copy:** all 23 real kinds, items and currencies went from the Unreal export through `gtc import`, a candidate and `gtc pull`. Every field came back the same. Icons aren't part of it: they are Unreal textures and stay with the bindings. The converter is `Saved/P0/items_and_currencies.py` in the game project, which Git ignores.
- **Form in Space:** translations, with a mark when the English changed, who a record is shown to, retired, and used by code. Marks on single values come in P3a.
- **Compile time:** a full release with 10,000 entities and 3 languages took 0.75 seconds on the owner's PC, against a target of 2 minutes.

- **Images:** chosen in the desktop app, stored by hash, and fetched by `gtc pull` and `gtc backup`. A backup with an image was restored into an emptied database and gave an identical backup.
- **Test environment:** built, with the header on every player route. Its database is a second Neon project with its own free allowance (`rimelight.com test`, created 2026-12-24), with the tables of the website. A schema change is applied to it too, or it is rebuilt, because test progress may be wiped. Still to do: a credential for the test server, made with `scripts/create-game-server-credential.ts` when one is first run. Players sign in against the live database, so it can't be used before that is back.
- **Game:** inventory, loot, recipes, mail, estate and the Compendium read the pulled records. The build is clean and its automated tests pass.
- **Free plan:** today a dev build stores three packs, together under 50 KB. A week at 20 a day is 140 builds: 420 writes and under 7 MB of storage, against 1 million writes a month and 10 GB. Compute hours of the database can only be measured on Neon.

Still to do: the cutover, once the production database works again on 2027-01-01.

- **Rust core:** model, canonical JSON, hashing, checks, compiler, release classes, C++ generation, `gtc`. Types are files, uploaded with `gtc types push`.
- **Backend:** tables, drafts, approval, the test slots, live, restore, private bucket, build registration, `server`, `client` and `rules` packs, separate test environment for server and client calls (section 10), pulled builds (7.3), and the two P1 roles (6.8). Also the local copy for rehearsals (section 10).
- **Space:** list and form for both types, drafts with ready marks, diff, approve, promote, restore.
- **Game:** the `GrandTaleContent` module, snapshot, bindings, text source, UUIDs in inventory, loot, recipes and every other place that names an item or currency, and the Compendium view for both types.
- **API:** caps from the `rules` pack, the release header, and the cap rule fix.
- **Measure:** free plan use (7.5) and compile time with a synthetic title of 10,000 entities and 3 languages, including a week of dev builds made by button at 20 a day. Player saves are left out: there are no players yet. Target: full compile under 2 minutes on the owner's PC.
- **Backup:** each saved draft, type set and release is also written to `game-content/backup/` in the private bucket as it is saved, because there are only two buckets. Pages join in P2. `gtc backup <folder>` makes a full export and saves it outside the Cloudflare account, at least on a staff computer, so losing the account doesn't lose the content. Space warns when the last full export is more than 7 days old or missing. `scripts/restore-game-content.ts` in the website's repository puts an export into an empty database.

Then cut over:

1. Announce the freeze for both types and run the final import. Confirm import equals export.
2. Make and approve the candidate `0.1.0-rc.1`, with only English on (D19), and lock the game to it on a release branch with `gtc pull`.
3. Convert every asset, Blueprint and level that refers to them with an editor command, and switch the code to the new records.
4. Build, register the build, and test it with the candidate in the test slot, on the test database.
5. Put `0.1.0` live as a game update (6.5), with that build.
6. Delete their classes, assets, gameplay tags, `ITEM_CAPS` and `CURRENCY_CAPS`.

**Done when**

- a cap changed in Space reaches the game and the API together, after one release, `gtc pull` and a new build;
- an item created only in Space drops from a loot table, stacks in the inventory and arrives by mail, with no C++ written for it;
- content pulled from drafts works in a signed-in editor session against the test database;
- a restore works and a backup has been restored successfully;
- gathering, inventory, mail and estate work as before, and no item or currency asset, tag or constant remains.

Before P2 starts, this plan is updated with what the slice taught. The full scope is already agreed, so P2 needs no separate go-ahead.

From here on, small invited tests may run (D29). Testers are told that their progress may be wiped, because P2 to P4 keep changing the data.

#### P2. Full core and backend

- **Rust core:** type changes and conversions, formulas (tested with invented cases, D35), variants, per-level tables, shared test files.
- **Backend:** checks between drafts, page rooms, the role gate, all roles, dev builds on request, `public`, `web` and `staff` packs, search, MCP tools, re-runnable import of read-only previews for the remaining types (D38). Public packs and API routes are staff only until P5 (D39).

**Done when**, on the local copy, the whole P0 export compiles into packs, compiling twice gives identical bytes, and a change made through MCP or `gtc` reaches dev, test and live with invented content (D40).

**Progress 2026-12-24.** Built and rehearsed on the local copy:

- Search over all content in Space.
- Structs, variants, lists, kept lists and per-level tables, in the core, the C++ and Space's form. The remaining 86 records are imported as read-only previews. All 35 type files exist.
- `public` and `staff` packs with the leak check, all roles and the role gate for records, fields and list items, dev builds, record history, and MCP tools to list types, search, read, create and update. Marking ready and the release steps came later (8.6).

- Page rooms: several people write in a page at once, each room saves the text as the draft of the page's record, and takes in what the form, `gtc` or MCP saves meanwhile. When who may see a page changes, everyone in it is sent out and comes back with their rights checked again. The text a session ends with is kept in the page's history. A page of game content has no comments.
- The `web` pack: a file for each public record and language with its page, and an index for each language. 8.3 has how it is stored and copied.

Formulas and curves are built: the language, the shared evaluator in Rust and C++, their checks and their worked examples. Marking a draft ready checks it against what everyone has saved by then, and refuses one that would break content that is live or ready.

#### P3. Space editing

- **P3a:** entity list and form for every type, pages with co-editing, history, and basic editing of formulas, cases and curves: a text field for the formula, a table for a curve, and a button that runs the cases. *Every imported entity can be viewed. Items, Currencies and invented records of every other type can be edited, and the result compiles.*
- **P3b:** the full drafts screen, what blocks a draft, leaving ready drafts out, dev, and the second test slot. *A fix, including a balance change, is released while a bigger version is in test, all in Space.*
- **P3c:** types view, the full curve and formula screens (draggable chart, test inputs), translations, preview. *A new type goes from its file to compiled C++ and a working form in Space.*
- **P3d:** bulk editing. *Rebalance 40 items in one paste.* May run alongside P4.

**Progress 2026-12-24.** Built: the form for every kind of field, with nested lists; where a record is used; its history; lists of all drafts and of texts to translate; what blocks a draft; leaving ready drafts out; "Build dev"; both test slots; and the types view, without what differs from live, which the review of a release shows. The goal of P3b was reached with `gtc` on the local copy: a data update and a text fix went live while `0.2.0` was in test, and its approval and test carried over as 6.4 says. Pages open from their record's form at `/p/:key/content/pages/:page`, with co-editing, mentions of records, and values of records in the text. The form can show the record as the wiki or the Compendium would. A type can be edited as a grid, with ranges, paste from a spreadsheet, `*1.1`, `/2` and `+5`, and undo. Images can be chosen in the browser and on Android; iOS waits for its app. Formulas are written as text, with test inputs and worked examples, and curves as a table with a chart.

Design documentation moves here, once P3a works. The entity link, value node, internal blocks, internal docs (5.7) and the role gate are part of P3a.

#### P4. Remaining types

The types in 4.1 that haven't moved yet move in groups, each repeating the P1 cutover: freeze, import and compare, make a candidate, convert references by UUID and switch the code to it, build and test, release as a game update, then delete the old classes, assets, tags and constants.

Suggested groups, adjusted to the references P0 finds:

1. Characters, teams, points, curves and heroes
2. Proficiencies, loot tables, recipes and resource nodes
3. Facilities, research and expeditions, with the stored expedition values from section 10
4. Monsters
5. Zones, Tales, battle passes, Sparks bundles, tips and gameplay settings
6. Cards

Finish by checking that no old references remain, deleting the lookup of old assets and the hand-written facts in `GTEntityPage`, and applying the remaining ledger changes from section 10.

**Progress 2026-12-24.** All groups moved in one step on the local copy, because nothing is live yet: 43 type files and 111 records. The old classes, assets, tags and ini entries are gone from the game. The API takes its limits, prices and conditions from the release. All 195 game tests pass, and the estate calls were rehearsed against the API of the local copy. Not checked in play: nobody has played through the flows below since the change. The release that carries it goes live with the P1 cutover, after these extra steps:

- Remove expeditions that are still out in the live database, or claim them first: `20261224142113_estate_from_releases` needs their cost and currencies, which old rows don't have. It also drops `title_hero_catalogue`.
- Import all types, not only items and currencies.

At this stage the game uses the pack in its build, and the API validates against the release the game names.

**Done when** gathering, inventory, mail, estate, hero, monster and Tale C flows work as before, and a search finds none of the old classes, tags or constants.

#### P5. Wiki

Web pages, search, patch notes and suggestions. After P3c, Portuguese and Spanish can be translated for every type that has moved, and each is switched on when complete.

This phase opens the wiki, the public API and the public files (D39). Before that, a release manager reviews the list of everything that becomes public. Placeholders and anything players shouldn't see yet are marked internal or not listed in a release first. Retiring them isn't enough, because a retired entity keeps its page. The public release history, "changed in" and patch notes start at the opening release, so they never show what was hidden before it. Then the current release's public files are copied and the routes open.

**Progress 2026-12-24.** Built, and rehearsed on the local copy with the real content: `gtc open` listed what becomes public and opened the wiki, a page's number was changed after a player suggested it, and after one release it was right on the wiki, in the patch notes and in the page's history, and after `gtc pull` in the Compendium and the rules of the game's packs. The suggestion became released, a changed address redirected, and all 195 game tests pass with the pulled release. A full release with 10,000 records in 3 languages, public pages and search text included, compiles in 12 seconds on a busy PC. `gtc open`, `gtc live` and `gtc close` do what Space's buttons do; only `gtc` can close it.

Still to do: opening it for real, which needs the cutover of P1 and P4 first. On the way:

- Apply `20261224144500_game_wiki` to the live database.
- Read what `gtc open` lists. Today it holds placeholders, such as the test cards, the numbered zones, and settings such as `gathering.settings`. Mark what players shouldn't see before the release that opens it.

**Done when** the wiki opens to someone who isn't signed in, and one number changed in Space appears correctly on it after one release, and in the Compendium and gameplay after `gtc pull` and a new build. Since P6 no build is needed.

#### P6. Live loading

Server and client startup, joining and draining.

**Progress 2026-12-24.** Built (8.4, 9.6), and rehearsed on the local copy with a build made from 0.1.1:

- After a data update, a server that starts plays 0.1.2 without a new build. A player with the pack of 0.1.1 is refused, downloads the right pack and joins on the second try.
- A server told to restart from Space lets nobody else in, stops, and signs off. With the API down, a server starts with the pack in its build, and gets its release once the API is back.
- After a game update, the old build's server refuses to start and says why, and the API tells the old client to update.
- The packaged game does the same: made from 0.2.0, it downloaded 0.2.1 and joined, and it joined a server that was still on 0.2.1 when 0.2.2 was live. After the next game update it tells the player to update.

The game can be packaged again. That needed the build settings of Unreal 5.9, editor plugins kept out of the game, and the game's own folders listed in `DefaultGame.ini`, since it loads content by path that the cooker can't see. An entity's assets aren't listed there: its binding brings them in.

Two faults in the loading screen came up and are fixed: the faster the game ran, the longer the screen stayed, and it never left while the window wasn't drawn.

The editor program ran as the server, because the Unreal version from the launcher can't build a server program of its own. That needs Unreal built from source, and is only needed once a server runs on another computer.

Still to do, with the cutover of P1 and P4:

- Apply `20261224155359_game_builds_and_servers` to the live database. The test database has it.
- Run `gtc build register` for every build that should play on live, after its release is approved. Give a server for the hotfix slot a credential of its own.

**Done when** a data update reaches a packaged server and client without a new build, a client with the wrong pack is corrected, and a build older than the last game update is told to update.

#### Before the first public playtest

Revoke, block and the maintenance switch (6.5, 6.6). This isn't tied to a phase number, but needs P6 and must be finished before anyone outside the team plays on the live database. Small invited tests on the test database don't wait for it (D29).

**Progress 2026-12-24.** Built, and rehearsed on the local copy with the real content:

- A withdrawn release gave its server 60 seconds. The server told its player, stopped by itself, and the next one played the release before it.
- With one item blocked, every reward that named it was refused, also from older servers. A release that changed the item could give it again, and lifting the block worked. A blocked release's servers could save nothing.
- One game update was cancelled after its servers had started: they were told to stop, and the old build played on. The next one went through every step. An ordinary player was refused until the game opened, and staff could play before.
- The packaged game tells the player that the game is closed for maintenance.

Still to do, with the cutover of P1 and P4: apply `20261224172906_game_emergency` to the live database. The test database has it.

**Done when** a revoked release drains its servers, a blocked record's rewards are refused, and a game update has gone through maintenance once, including a cancelled one.

#### When needed

| Part | Build it when |
|---|---|
| Automatic dev builds (7.3) | Several people edit at once and the button gets in the way |
| Approver's second compile (7.2) | There is a second reviewer |

#### P7. Grand Crusade content

**This is game design and gameplay work as well as data, and needs a Crusade design first:** the hero roster (Agni is the Magician, D36), equipment slots and what their enhancement and options do (D48), stats, talents, stacking, and the full ability lists of two heroes. No other phase waits for it, except the planner in P8. Its worked examples become formula cases. They contain real values, so they stay in GrandTale (4.2). Today only a basic hero attack exists.

- Write the types `Ability`, `Stat`, `EquipmentSlot` and `Talent` as type files, released as a game update, following "Adding a type" (9.7).
- Extend the hero curve to level 100 (D17).
- Build the shared base ability, the stat order (9.5) and the abilities of the two designed heroes.
- Add the API tables for equipment slots and talents (section 10), and complete the slots' data, including enhancement to +15.

**Done when** slot enhancement is still there after a restart, every number comes from Space, the design's cases give the same results in Rust and in the game, and two heroes are playable with full ability, gear and talent data, and full-build cases give the same stats in Rust and in the game.

#### P8. Companion

| Step | What | State |
|---|---|---|
| 1 | Frame, Home, settings, database, search and patch notes, on Windows | Done, with the installer and updates (below) |
| 2 | Accounts, Tale C decks, publishing, following, copies, sharing, profiles, reports and the moderation queue | Built: accounts, decks kept offline and shared by code or link, voting, following, copies that show what their original changed, authors, blocking, reports, deleting an account, and notifications about what a player follows (the bell and Windows). Moderators work in Space under Content, Players' decks and guides (`/p/:key/content/shared`). Left: applying `20261225175952_player_builds` to the live database |
| 3 | Guides, with their editor | Built: guides of Grand Crusade and Tale C, written and kept on the computer, shared with everyone or by link, with topics, pictures, videos, decks and mentions that show the current name; voting, following, reports and the bell, as for decks; a note when a version changes something a guide mentions. Moderators see guides and their pictures in the same page as decks. Left: maps, and applying `20261225195024_player_pictures` after `20261225175952_player_builds` to the live database |
| 4 | Overlays, starting with quick lookup | Quick lookup built, in a window crate of its own (`companion_overlay_slint`). It works while the app is open or minimized. Left: messages over the game, and the price checker once items have prices to show; the build tracker and match overlay wait for the game connection (13.7) |
| 5 | The same features on the website | Built: `/franchises/grand-tale/decks`, `/guides`, `/authors/<name>` and `/mine`, the page of a shared link (`/b/<code>`), a deck builder and a guide writer that keep what is not shared yet in the browser, and the same navigation on the database and patch notes. What changed in something a player follows is marked on the Mine page; there are no browser notifications. Left: applying `20261226022216_player_build_seen` after `20261225195024_player_pictures` to the live database |
| 6 | Crusade builds, after P7 | |

The website and the Windows app launch together (D6), after step 5.

**Installer and updates (Windows).** Packed with Velopack and served from the site's bucket, like the other apps. To release one, raise `version` in `apps/rimelight-companion/platforms/desktop/Cargo.toml` and push the tag `companion-v<version>`: `release-companion.yml` packs it (`cargo xtask pack companion`), uploads it to `companion/releases/win`, and attaches the installer to a GitHub release. The installed app reads `rimelight.com/v1/apps/companion/releases/win`. It opens at once, because it has to work without a connection, and looks for a new version at the start, every half hour, and from About. A notice offers to restart; otherwise the version is installed when the app closes. `RIMELIGHT_COMPANION_UPDATE_URL` names another feed, to try a release.

Until the live database is back, the app has nothing public to read there. To run it against the local copy, set `RIMELIGHT_COMPANION_SERVER` to its address, then `cargo xtask dev companion`.

**Done when** a link made on one platform opens on the other, a reported guide can be handled in Space from start to finish, and the Crusade planner's stats match the running game for the same build.

#### P9. Later

The connection to the running game, the other Tales' planners as they are designed, market prices, author support, then Android and iOS.

#### Order

```
P0 → cms → P1 → P2 → P3a → P3b → P3c → P4 → P5 → P6
 (removal) (slice)                  └ P3d     └ P8 steps 1 to 5 ┐
                                       P7 (after P4) ───────────┴→ P8 step 6 → P9
```

The Grand Crusade design is needed before P7, and nothing before that waits for it (D35).

The work before the first public playtest follows P6, whenever that playtest is planned.

---

### 15. Testing

| What | How |
|---|---|
| Type changes, drafts, compiler | Rust tests with shared fixtures made of invented content (4.2) |
| C++ and Rust agree | The same formula, stat and number-format cases in both |
| Page format | Existing shared fixtures, extended for new nodes |
| Leaks | The two-build comparison in 6.7, for internal and not-listed content, plus a scan of public files for internal ids and image hashes. A not-listed name or `#code` typed in chat behaves like one that doesn't exist |
| Role gate | A reader without the role gets no trace of the content through pages, records, search, history or MCP, and can't open the page for editing |
| API | Caps, stored expeditions, retries across releases, blocks, environments for both server and client calls |
| Restore | Old values, marks and page visibility return, an old internal mark on a value the client now needs becomes not listed and is shown, the review lists what becomes public again, and internal docs don't change; translations it leaves missing warn, and don't block a later fix to other text |
| Release class | One example of each change in 6.4, plus mixed releases and a mark that moves a formula to the server, gets the expected class |
| Conversion | Compare imported data with exported data, field by field |
| Release path | Rehearsed from draft to restore on the local copy (D40) |
| Unreal references | An asset that uses a missing or retired entity stops the build from being registered |
| Previews | A type that hasn't moved can't be edited or marked ready, and is in no dev build or release |

Checks run locally and only for the parts touched. Heavy builds run once per milestone.

---

### 16. Risks

| Risk | Response |
|---|---|
| Space is the only source, so losing it loses the content | Every save is copied to a separate bucket, plus a full export outside Cloudflare at least weekly; each game build also contains its baked pack; restore rehearsed in P1 |
| Free plan limits are reached, including Neon compute | Measured in P1; nothing polls Postgres; heavy work stays on staff computers; the same tool can move to a server |
| Two content sources exist between P1 and P4 | Each type has one source at any time (section 14); previews are read-only (D38); the shared lookup was deleted in P4 |
| Dev is stale because nobody built it | Its age is shown clearly in Space; one button or `gtc build dev` |
| One person builds and approves | Diff, typed version number and a full compile; add a second reviewer, with their own compile, when there is one |
| Translations delay fixes | Confirming an unaffected translation takes one click; number-only changes don't touch text; unfinished pages stay out |
| Two companion interfaces drift apart | Shared core and design spec; launch needs both to pass the same scenarios |
| One draft per record gets in the way of a fix | Leave ready drafts out of a release (6.1) |
| A restore makes hidden content public again (D30) | The review lists it before the version number is typed |
| Parts put off by D28 are forgotten | They have their own milestone, and no public playtest starts without it |
| Game data ends up in a public repository | The rule in 4.2, and invented content in fixtures |
| Placeholder or early content is seen when the wiki opens in P5 (D39) | The release manager reviews everything that becomes public before opening it |
| Weaknesses in this plan are public before they are fixed (D37) | Accepted by the owner; private files have already moved |
| Crusade design isn't ready | Only P7 and the Crusade planner wait for it (D35) |

---

### 17. Open items

None blocks P1.

| Needed before | Question | Suggested answer |
|---|---|---|
| P7 | Equipment slots and their options, stats, talents and stacking values | Agreed in the Crusade design |
| P8 step 2 going live | The web address of shared builds and guides | Built as `rimelight.com/b/<code>`. Owner confirms |
| P9 | iOS builds need a Mac, because GitHub Actions is avoided (D18) | Owner decides then. `rimelight-native` is public, and Actions has been free for public repositories, so check the current terms first |
| Any time | Company pages use the same `allowedRoles` fields, so role-limited blocks there have the same weakness (section 3) | The same rule as 5.4: editing such a page needs those roles. Separate task, outside this plan |
| P8 step 2 going live | Who moderates, and the minimum age to post | Take legal advice on UK online safety duties first |

---

### 18. Review record

The plan was first debated over three rounds with a separate Opus reviewer that read the code. It was then reviewed six times on 2026-12-23.

1. **First review**, against the three repositories. The owner made decisions D21 to D24, changed D9 and D13, and accepted A1 to A7 as written above (they were numbered P1 to P7 during the review). It also corrected: entity tags in code (9.1), the leak check for results marked public (6.7), the environment of direct client calls (section 10), the game update switch (6.5), existing block access fields (section 11), the size of release and dev lists (7.3, 8.1), and the outdated reason for a separate Cargo workspace (13.1).
2. **Second review**, against the repositories again. The owner changed D3, D6 and D10, and added D25 to D28, to match the size of the game and team today. It also corrected: when a changed cap reaches the API (section 10, P1), database compute (7.5), public repositories (4.2), the Drive bucket (8.3), builds staying valid when a fix is released during testing (6.4), changes that had no release class (6.4), number types and rounding (9.5), local references for quests and dialogue (5.2), and backups outside Cloudflare (P1).
3. **Third review.** It led to D29 to D32 and changes to D14, D24, D27 and D28. It also corrected: when Drive moves (8.3), API access for content pulled from drafts and how long it is kept (7.3), what `gtc check` compares (9.7), and who can download dev packs (8.4).
4. **Fourth review.** It led to D33 to D35 and changes to D3, D24, D29 and D32. It also corrected: generated Rust and TypeScript types (4.2), public values in the client pack (6.7, 8.3), who can download old client packs (8.4), roles in P1 (6.8), where `pt` is used (section 3), and the dev build load measured in P1.
5. **Fifth review.** It led to D36 and D37 and changes to D26, D30 and D35. It also corrected: the order of the P1 cutover (section 14), marks that change the game data (6.4), drafts with values in fields that aren't live yet (6.1), pulling without "See everything" (7.3), the migrator and Vite plugin in the cms removal (section 14), and basic formula editing in P3a.
6. **Sixth review.** It led to D38 to D40 and changes to D12, D20, D33, D35 and D37. It also corrected: Unreal assets that use retired or missing entities (9.7), player data for gear and talents (section 10), public files before P5 (8.3, 8.4), where `@rimelight/cms` is still used (section 14), the version number of a restore (6.6), and when translations can start (section 14).

Defaults chosen while amending, which the owner can still change:

- Daily restarts for hub servers (9.6).
- Cancelling a game update before it opens (6.5).
- Layout changes count as data updates (6.4).
- A release manager can leave ready drafts out of a release (6.1).
- Type changes are uploaded as drafts (5.3).
- A hidden field shows that it exists (5.4).
- The two P1 roles (6.8).
- 20 dev builds a day as the P1 test load.
- The P4 groups.
- The hero curve is extended to level 100 in P7.
- A restore always takes the next patch number (6.6).
- Public history starts at the release that opens the wiki in P5.
- The build order inside P1.

Claims about Unreal localization, cooking, reference structs and floating-point maths come from engine knowledge. P0 tested the maths; the rest is checked as it is built (D41).

## 3. Status

### 3.1 Slices

| ID | Slice | Status | Summary |
|---|---|---|---|
| CMS | Content (wiki, docs, blog, franchise) moves from the rimelight.com CMS into Space | **next (main track)** | Per-scope content with a Slint block editor in `rimelight-rs`, CRDT co-editing and phone parity; rimelight.com renders published content at today's URLs. Owner review 1 done 2026-11-24. Steps CMS.0–CMS.8 in decision 0049 |
| GC | Grand Tale content platform | P0 to P6 built; the move of the live content waits for the database. P8 steps 1 to 5 built, except the overlays that wait for the game | Game content edited in Space and published as versioned releases to the game, wiki, companion app and API. Plan and phases P0 to P9 in "Grand Tale content platform" above |
| S0 | Shell baseline | done | Rail, sidebar, tabs, splits, status bar, quick action, palette, phone shell. Milestone gate passed 2026-11-12 |
| SA | Sign-in (Auth0) | in progress | Backend-brokered sign-in via the shared rimelight.com app (decision 0014). Desktop, web and Android built; online only with a full-window "Connection lost" overlay (decision 0035). Not yet run against Auth0 or on a device |
| SP | People: profiles, directory, org chart, user admin | in progress | Schema, 300-person fixture seed, People API, Employees, Profile, Teams / org chart, Departments and Admin pages (decisions 0019–0025). Owner review pending |
| SP.5 | Positions as seats | in progress | Seats backend, team budgets, org chart from seats, Seats and Budgets admin tabs (decisions 0036, 0042). Owner review pending |
| S1 | Projects > Issues | in progress | Schema and seed, projects API, YouTrack-style search, issue list, detail, board, backlog and sprints (decisions 0026–0032). Owner review pending |
| UI1 | Shell: profile menu, Give Feedback, Home > Performance | in progress | Built (decision 0040); owner review in the app pending |
| BT | Build time | in progress | .slint edit in the hook clippy cut from 9m16s to ~20–28 s (decisions 0037, 0043, 0044). BT.3 deferred |
| S1.5 | YouTrack-style issue page and New issue dialog | paused (0049) | Votes, stars, spent time, attachments, issue page and dialog built. Open: thumbnails, opening attachments, Markdown rendering |
| CV | Canvases (personal and project whiteboards) | paused (0049) | CV.0–CV.13 built, three owner review rounds (decision 0045) |
| CV-V | Video on canvases | paused (0049) | Upload, playback and controls verified by the owner; "Play for everyone" built but not deployed or tried with two people (decision 0046) |
| REL | Windows release pipeline and auto-update | paused (0049) | Update path proven with a spike; REL.1–REL.6 in decision 0047 |
| W1 | Rust Worker backend | superseded | Replaced by the TypeScript API on the website Worker (decision 0041) |
| S2 | Home > My Work | planned | Assigned issues, today's calendar, unread count, timer |
| S3 | Calendar | planned | Month and week views, day picker, project and leave overlays |
| S4 | Chat | planned | Channel, chat and room lists, thread view, unread badges |
| S5 | Projects > Overview, sprints, timeline | planned | Project overview, sprint list, timeline view |

Not yet scheduled:

- Company
- Finance
- Customers
- Operations
- Analytics
- Admin
- Mail
- Public API

### 3.2 Product decisions

| Topic | Decision |
|---|---|
| Scale target | 250+ users within two years. Enterprise-grade controls and audit from the start |
| Company context | Game studio. Company formally starts after the owner's move to the UK. Single country, single legal entity (UK) |
| Relation to rimelight.com | Separate database and backend, shared sign-in. rimelight.com renders the public pages (careers, support form, share links) by calling the Rimelight Space API. No access to rimelight.com's store or forum data. Space owns all CMS content and rimelight.com renders the published part |
| AI | None for now. Leave a seam |
| Accessibility | Keyboard navigation and WCAG AA contrast in both themes, reduced motion, scalable text. Screen readers where Slint supports them (decision 0007) |

### 3.3 Open questions

| # | Question | Notes |
|---|---|---|
| Q1 |  |  |


## TODO Features
- Board Rulers like MSTeams
- Lasso Select
- Notes: evaluate whether note colours should be per tag or stay per card
- Notes: evaluate whether a note allows multiple tags or only a single one
- Notes: add filters (title asc/desc, tag asc/desc, date, etc.)
- Notes: add markdown / rich text support so notes can hold more complex content
- Asset Drive: Add versioning. Upon upload of file with repeat name, offer renaming and also Save as new version. Add this same option to the details pane and right click menu, as Add New Version.
