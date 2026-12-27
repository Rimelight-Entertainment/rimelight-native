# Rimelight Media

## 1. Vision & Scope

### 1.1 Key Pillars

1. **Native Multiplatform Performance:** Built in Rust and Slint, compiling to high-performance native desktop clients (Windows, macOS, Linux).
2. **One App for Everyday Files:** Replaces the separate built-in photo viewer, media player, Paint, Notepad, Snipping Tool, Camera and Voice Recorder with one consistent app.
3. 
4. **Shared Rimelight Design Tokens:** Maintains visual consistency with the Rimelight ecosystem.

### 1.2 Technical Architecture

- **Language:** Rust 2024
- **GUI:** Slint
- **Decoder:** FFmpeg
- **Installer & Updater:** Velopack

### 1.3 Target Platforms

- **Desktop:**
  - **Windows:**
  - **MacOS:**
  - **Linux:**

### 1.4 Target Languages

- English (`en`)
- Brazilian Portuguese (`pt-BR`)

### 1.5 Out of Scope

- Mobile Releases
- Replacing the OS Shell & Task Bar
- Task Manager

## 2. Features

### 2.1 Features

Home - Empty

File Explorer

- Capture Screen
- Record Screen
- Record Audio
- Camera
- Canvas
- Text

#### 2.1.1 Picture Workspace
- **Format Support:** PNG, JPEG, WebP, SVG, GIF, BMP, ICO, HEIC/HEIF, AVIF, and Camera RAW (DNG, CR2/CR3, NEF, ARW, RAF, ORF, RW2).
- **Viewing Modes:** Dynamic zoom/pan, folder browsing, multi-file selection side-by-side comparison grid.
- **Animation Controls:** Frame stepping, playback speed, and pause for animated GIF and WebP.
- **Image Editing & Markup:**
  - Crop, rotate (90° steps and freeform), horizontal/vertical flip, aspect-ratio scaling.
  - Vector markup: Pen, highlighter, arrows, lines, rectangles, ellipses, filled polygons, text annotations, eyedropper, and paint bucket.
  - Image insertion: Paste clipboard images directly into the active frame.

#### 2.1.2 Canvas
- **Workspace:** Blank drawing canvas with presets (window match, 1080p, A4, custom size; opaque white or transparent).
- **Tools:** Rectangle select (cut, copy, crop, delete), freehand drawing, stamp tools, color pickers, and undo/redo history.
- **Storage:** Automatically exports to `Pictures\Canvas`.

#### 2.1.3 Video & Audio Workspace
- **Containers & Codecs:** MP4, MKV, WebM, MOV, AVI, MPEG; audio: MP3, FLAC, WAV, OGG, Opus, M4A.
- **Playback Capabilities:** Subtitle support (embedded text/bitmap subtitles, external SRT, VTT, ASS) with size and timing offset adjustment. Variable playback speeds (0.25x to 3.0x).
- **Waveform Seek Bar:** Visual audio waveform timeline with drag handles for in-app clip trimming.
- **Network Streaming:** DLNA casting support to smart TVs and networked speakers, from the Cast button in the title bar. With no picture, video or song open it shows the window itself.

#### 2.1.4 Text Workspace
- **Supported Formats:** TXT, Markdown (`.md`), JSON, TOML, YAML, INI, CSV, XML, and log files.
- **Specialized Modes:**
  - Markdown: Raw edit mode, live preview mode, and split view.
  - JSON: Tree view inspector, formatter, minifier, key sorter, and syntax validator with line/column pointers.
- **Encoding & Line Endings:** Retains file encoding (UTF-8, UTF-8 BOM, UTF-16) and line endings (CRLF vs LF).

#### 2.1.5 Screen Capture & Recording
- **Global Hotkeys:** `Print Screen` or `Win+Shift+S` to capture an area, active window, or full screen.
- **Screen Recording:** High-frame-rate screen recording to MP4 with system audio loopback and/or microphone input.

#### 2.1.6 Camera & Voice Recorder
- **Webcam Tool:** Capture stills and video from any connected webcam with mirror, grid, and timer modes (saved to `Pictures\Camera Roll`).
- **Voice Recorder:** Selectable microphone input, pause/resume recording, audio waveform markers, and direct export to M4A, WAV, or FLAC.

### 2.2 Keyboard Shortcuts

| Context | Shortcut | Action |
|---|---|---|
| **Global** | `F11` | Toggle fullscreen |
| **Global** | `F12` | Pin window on top / unpin |
| **Global** | `Print Screen` / `Win+Shift+S` | Screen snip tool |
| | `Alt + Print Screen` | Capture active window |
| | `Ctrl + Print Screen` | Capture entire screen |
| | `Shift + Print Screen` | Start screen recording |
| | `Ctrl + O` / `Ctrl + N` | Open file / New canvas |
| | `Ctrl + W` / `Ctrl + Shift + T` | Close the tab / Reopen the last closed tab |
| | `Tab` / `Shift + Tab` | Next / Previous tab |
| **Pictures** | `Left` / `Right` | Previous / Next picture |
| | `+` / `-` / `0` / `1` | Zoom in / out / fit / 100% |
| | `R` / `C` / `M` / `I` | Rotate / Crop / Markup / Details panel |
| | `Space` / `,` / `.` | Play animation / Previous frame / Next frame |
| **Player** | `Space` | Play / Pause |
| | `Left` / `Right` | Seek 5s (with Shift: 30s) |
| | `Up` / `Down` | Volume up / down |
| | `[` / `]` / `=` | Slow down / Speed up / Reset speed |
| | `G` / `H` | Subtitle delay adjustment |
| | `F` | Toggle Fullscreen (also a button on the video) |
| **Text** | `Ctrl + S` / `Ctrl + Shift + S` | Save / Save As |
| | `Ctrl + F` | Find and Replace |

## 3. Status

### 3.1 Open questions

| # | Question | Notes |
|---|---|---|
| Q1 |  |  |

### 3.2 TODO

1. Search
2. Disk Cleaner
3. Recycle Bin
