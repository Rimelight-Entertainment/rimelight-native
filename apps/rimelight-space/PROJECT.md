# Rimelight Space

## 1. Vision & Scope

### 1.1 Key Pillars

1. **Native Multiplatform Performance:** Built in Rust and Slint, compiling to high-performance native desktop clients (Windows, macOS, Linux) and mobile (Android, iOS), alongside a WebAssembly target.
2. **Unified Operations:** Replaces fragmented third-party SaaS tools by unifying HR, finance, supply chain, asset tracking, project management, customer relationships and player support in one database and UI.
3.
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

#### 2.1.1 Home

##### 2.1.1.1 Dashboard

##### 2.1.1.2 Mail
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

## 3. Status

### 3.1 Open questions

| # | Question | Notes |
|---|---|---|
| Q1 |  |  |

## 3.2 TODO
- Canvas: Board Rulers like MSTeams
- Canvas: Lasso Select
- Notes: evaluate whether note colours should be per tag or stay per card
- Notes: evaluate whether a note allows multiple tags or only a single one
- Notes: add filters (title asc/desc, tag asc/desc, date, etc.)
- Notes: add markdown / rich text support so notes can hold more complex content
- Asset Drive: Add versioning. Upon upload of file with repeat name, offer renaming and also Save as new version. Add this same option to the details pane and right click menu, as Add New Version.
