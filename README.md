# osutify — `osu!wave` in Rust + Tauri v2

[![Version](https://img.shields.io/badge/version-v1.3.0-ff80ab?style=flat-square)](https://github.com/Crawdaunt/osutify/releases/tag/v1.3.0)
[![Built With](https://img.shields.io/badge/Rust-Tauri%20v2-orange?style=flat-square&logo=rust)](https://v2.tauri.app/)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-0078d4?style=flat-square&logo=windows)](https://github.com/Crawdaunt/osutify/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue?style=flat-square)](LICENSE)

An unofficial, offline-first desktop music player for **osu!stable** and **osu!lazer** beatmaps on Windows — re-engineered from the ground up in **Rust + Tauri v2** based on [**tohrumeow/osu-wave**](https://github.com/tohrumeow/osu-wave).

Instead of bundling Electron (~157 MB), Node.js, the native `realm` JS addon, and external `.NET 4.8` C# helper executables, **osutify** compiles into a single **~7.56 MB** native Windows executable (`osu-wave.exe`) backed by the system WebView2 runtime.

---

## Download & Quick Start

Pre-built Windows x64 binaries are available both in the [**v1.3.0 Release**](https://github.com/Crawdaunt/osutify/releases/tag/v1.3.0) and directly inside [`dist/`](dist/):

| File | Description | Link |
| :--- | :--- | :--- |
| `osutify-v1.3.0-windows-x64.zip` | Portable bundle (`osu-wave.exe` + `WebView2Loader.dll`) | [Download ZIP](https://github.com/Crawdaunt/osutify/releases/download/v1.3.0/osutify-v1.3.0-windows-x64.zip) |
| `osu-wave.exe` | Standalone compiled Rust binary (~7.56 MB) | [Download EXE](https://github.com/Crawdaunt/osutify/releases/download/v1.3.0/osu-wave.exe) |
| `WebView2Loader.dll` | Companion loader for systems needing explicit loader alongside EXE | [Download DLL](https://github.com/Crawdaunt/osutify/releases/download/v1.3.0/WebView2Loader.dll) |

1. Download and extract [`osutify-v1.3.0-windows-x64.zip`](https://github.com/Crawdaunt/osutify/releases/download/v1.3.0/osutify-v1.3.0-windows-x64.zip) (or run `dist\osu-wave.exe` from this repo).
2. On first launch, **osutify** automatically detects local **osu!stable** (`Songs/` + `collection.db`) and **osu!lazer** (`client.realm` + `files/`) installations — or lets you add custom folders manually.

> Requires Windows 10/11 with Microsoft Edge WebView2 (pre-installed on modern Windows).

---

## Features

### Beatmap Library & Collections
- **Zero-Lock `osu!lazer` Support (`realm.rs`)**: Pure-Rust `T-DB` Realm binary parser copies `client.realm` to a temp snapshot before reading, so osu!lazer can remain open while scanning. Resolves content-addressed `files/<a/ab/sha256>` audio, backgrounds, `.osu` beatmaps, storyboards, and `BeatmapCollection` playlists.
- **Full `osu!stable` Support (`scan.rs`, `collections.rs`)**: Recursively indexes beatmap folders, `.osu` metadata, background images/videos, and legacy binary `collection.db` files.
- **Instant Warm-Start & Live Watching (`library.rs`, `watch.rs`)**: Caches library state locally for sub-second startup and watches beatmap folders for additions or edits.

### Playback, Mods & Visuals
- **Low-Latency Loopback Media Streaming (`media_protocol.rs`)**: Native Tokio HTTP/1.1 streaming server with allowlisted paths, magic-byte MIME detection for extensionless lazer blobs, keep-alive connections, and full `206 Partial Content` (`Range`) seeking.
- **Playback Speed & Nightcore Engine (`music.js`, `nightcore.js`)**: Play tracks with **Half Time (HT)**, **Normal (NM)**, **Double Time (DT)**, or **Nightcore (NC)** synthesis synced to `.osu` timing points, plus live waveform scrubbing and beat-reactive visualizer (`visuals.js`).
- **Storyboards & Wallpapers (`story.rs`, `storyboard.js`)**: Renders `.osb` / `.osu` storyboards and beatmap video backgrounds in fullscreen or custom wallpaper mode.
- **Mini Player & 14 Built-In Themes (`themes.js`)**: Floating always-on-top mini player with customizable corner ornaments, opacity, and auto-hiding controls (`default`, `classic`, `winter`, `spring`, `summer`, `autumn`, `halloween`, `night`, `love`, `midnight`, `orbit`, `jazz`, `storm`, `cat`, plus custom PNG motif uploads).
- **Windows Taskbar Capsule (`taskbar.rs`)**: Pure-Rust `IUIAutomation` + Win32 taskbar geometry docks a compact `162×32` playback capsule next to the system tray (configurable alignment) and automatically hides when a fullscreen app covers the taskbar.

### Online Features, Discovery & Rich Presence
- **osu! Profile & Sign-In (`identity.rs`, `oauth.rs`, `profile.rs`)**:
  - Look up any public osu! profile by username or `osu.ppy.sh/users/...` URL to view avatars, banners, favorites, and most-played beatmaps.
  - Sign in directly via an isolated ephemeral **WebView2 incognito window** on `https://osu.ppy.sh/`, or link via personal **PKCE OAuth** loopback.
  - Account profile state is encrypted at rest using Windows **DPAPI** (`CryptProtectData` / `CryptUnprotectData`).
- **osu! World Cup (OWC) Mappools & Range Downloader (`packs.rs`, `owc.json`)**: Browse OWC tournament pools and download individual `.osz` maps from multi-hundred-MB `packs.ppy.sh` ZIP archives using HTTP Range requests (fetching only the ZIP Central Directory tail + target entry byte range), then unpack directly into your library.
- **Beatmap Preview & Artwork Export (`cover.rs`, `profile.rs`)**: Preview any beatmapset by URL/ID and export covers safely.
- **Native Discord Rich Presence (`discord.rs`)**: Direct IPC communication over `\\.\pipe\discord-ipc-0..9` named pipes with payload sanitization, rate-limit coalescing, and artwork fallback.
- **Localized Interface (`i18n.js`, `i18n_tr.rs`)**: Built-in **Russian**, **English**, and **Japanese** UI translations.

---

## Default Global Shortcuts

All hotkeys can be customized in **Settings** (`ui/shortcuts.js`) and work globally while playing osu! or other games:

| Action | Default Shortcut |
| :--- | :--- |
| Play / Pause | `Ctrl + Alt + Space` |
| Previous Track | `Ctrl + Alt + Left` |
| Next Track | `Ctrl + Alt + Right` |
| Half Time (`HT`) | `Ctrl + Alt + 1` |
| Normal (`NM`) | `Ctrl + Alt + 2` |
| Double Time (`DT`) | `Ctrl + Alt + 3` |
| Nightcore (`NC`) | `Ctrl + Alt + 4` |
| Toggle Mini Player | `Ctrl + Alt + M` |
| Toggle Taskbar Capsule | `Ctrl + Alt + B` |
| Toggle Fullscreen | `Ctrl + Alt + L` |

---

## Architecture

```text
osutify/
├── Cargo.toml                 # Workspace & LTO release profile (opt-level = "s", strip = true)
├── rust-toolchain.toml        # Pinned to stable-x86_64-pc-windows-gnu
├── build.ps1                  # Automated MinGW detection, test runner, release build & dist/ packager
├── dist/                      # Pre-built Windows x64 executables (osu-wave.exe, WebView2Loader.dll)
├── src-tauri/
│   ├── tauri.conf.json        # Tauri v2 window definitions (main frameless window + taskbar pill)
│   └── src/
│       ├── lib.rs             # App state, 18 Tauri IPC commands, tray menu, shortcuts & unit tests
│       ├── library.rs         # Unified osu!stable + osu!lazer indexing & warm-start cache
│       ├── realm.rs           # Safe pure-Rust T-DB Realm parser for osu!lazer client.realm
│       ├── scan.rs            # osu!stable folder & .osu beatmap parser
│       ├── collections.rs     # Binary collection.db parser
│       ├── media_protocol.rs  # Async Tokio loopback HTTP/1.1 Range media server & allowlist
│       ├── story.rs           # Storyboard (.osb/.osu) & video asset resolver
│       ├── taskbar.rs         # Win32 + IUIAutomation taskbar geometry & capsule docking
│       ├── discord.rs         # Native Discord named-pipe IPC client
│       ├── packs.rs           # OWC catalogue & HTTP-Range partial ZIP .osz downloader/unpacker
│       ├── identity.rs        # Incognito osu.ppy.sh WebView login & DPAPI profile encryption
│       ├── oauth.rs           # PKCE OAuth loopback flow
│       ├── profile.rs         # Public osu! profile, favorites, most-played & beatmapset preview
│       ├── cover.rs           # Beatmap artwork export helper
│       ├── updates.rs         # GitHub release update checker
│       ├── watch.rs           # Filesystem watcher for live beatmap updates
│       └── i18n_tr.rs         # Tray & native dialog translations (RU / EN / JA)
└── ui/                        # Vanilla HTML/CSS/JS frontend (no bundler or Node.js required)
```

---

## Security & Privacy Model

- **Strict Loopback Allowlist**: The internal HTTP streaming server (`127.0.0.1`) serves only explicitly indexed beatmap media and user-chosen wallpapers, rejecting path traversal (`..`) and arbitrary filesystem reads.
- **Official Origin Checks**: Profile parsing, artwork/pack downloads, and updates validate official hosts (`osu.ppy.sh`, `a.ppy.sh`, `assets.ppy.sh`, `b.ppy.sh`, `packs.ppy.sh`, `api.github.com`).
- **Ephemeral osu! Web Login**: Website sign-in runs in a non-persistent `incognito` WebView2 window with popups disabled and browsing data cleared upon completion or cancellation; only the verified `{ id, username }` profile is stored locally, encrypted with Windows DPAPI (`CryptProtectData`).

---

## Building from Source

### Prerequisites
- **Windows 10 / 11 (x64)**
- **Rust toolchain** matching [`rust-toolchain.toml`](rust-toolchain.toml) (`stable-x86_64-pc-windows-gnu`, Rust >= 1.80)
- **MinGW-w64 / w64devkit** (`dlltool.exe`, `windres.exe`, `gcc`) for the GNU target
- **No Node.js, npm, or .NET SDK required**

### Commands

```powershell
# Run the full unit & integration test suite (19 active tests + 1 ignored local-library test)
cargo test

# Run in development mode
cargo run

# Build optimized release binary -> target\release\osu-wave.exe
cargo build --release

# Or run tests + build + package dist\osu-wave.exe in one step
.\build.ps1
```

---

## License & Credits

- Remade in Rust + Tauri v2 in this repository: [**Crawdaunt/osutify**](https://github.com/Crawdaunt/osutify)
- Original concept, UI/UX design, mini-player themes, and OWC catalogue data by [**tohrumeow**](https://github.com/tohrumeow/osu-wave)
- Licensed under the [**MIT License**](LICENSE) (osu! World Cup wiki data CC BY-NC 4.0).
