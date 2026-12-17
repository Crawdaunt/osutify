# osutify (`osu!wave` Rust + Tauri v2 Remake)

A native **Rust + Tauri v2** remake of [**tohrumeow/osu-wave**](https://github.com/tohrumeow/osu-wave) — a free, offline Windows music player for **osu!stable** and **osu!lazer** beatmaps.

Replaces Electron (~157 MB), Node.js, the native `realm` JS addon, and the external `.NET 4.8` C# wrapper/taskbar helper executables with a single, self-contained native Rust executable (~7.5 MB) backed by Windows WebView2.

## Highlights

- **Pure-Rust `osu!lazer` (`client.realm`) & `osu!stable` Scanner (`src-tauri/src/realm.rs`, `scan.rs`, `collections.rs`):**
  - Reads osu!lazer's `T-DB` Realm database directly in safe Rust (copying `client.realm` to a temp directory so running lazer sessions are never locked), resolving content-addressed `files/<a/ab/sha256>` audio, covers, `.osu` maps, storyboards, and `BeatmapCollection` lists.
  - Scans `osu!stable` `Songs/` directories and parses legacy binary `collection.db` files.
- **Allowlisted Async HTTP/1.1 Loopback Media Streaming (`media_protocol.rs`):**
  - Serves only indexed beatmap media and user-selected wallpapers over a native Tokio loopback HTTP/1.1 streaming server (plus magic-byte MIME sniffing for extensionless `osu!lazer` SHA-256 files) with full `206 Partial Content` (`Range`) & keep-alive support for instant track switching, seeking, waveform decoding, video storyboards, and Nightcore `.osu` timing synthesis.
- **Native Win32 + UI Automation Taskbar Capsule (`taskbar.rs`):**
  - Replaces `bar-metrics.cs` / `bar-metrics.exe` in pure Rust via the `windows` crate (`IUIAutomation` + Win32 taskbar geometry), docking a transparent capsule window next to the Windows system tray and auto-hiding when fullscreen apps cover the taskbar.
- **Native Discord Rich Presence (`discord.rs`):**
  - Speaks Discord's IPC framing protocol directly over `\\.\pipe\discord-ipc-0..9` named pipes with rate-limit coalescing and rejected-artwork fallback.
- **Tournament Browser & HTTP-Range `.osz` Downloader (`packs.rs`):**
  - Browses **osu! World Cup (OWC)** mappools and downloads individual `.osz` maps from multi-hundred-MB `packs.ppy.sh` ZIPs by fetching only the 128 KB ZIP Central Directory tail + the exact `.osz` byte range.
- **DPAPI-Protected osu! Profile & Sign-In (`identity.rs`, `oauth.rs`, `profile.rs`):**
  - Public player profile lookup, isolated ephemeral-WebView `osu.ppy.sh` sign-in, or personal PKCE OAuth loopback sign-in encrypted at rest via Windows `CryptProtectData` (DPAPI).

## Build & Run

Requires **Rust** (`cargo`) on Windows 10/11 (WebView2 is built into Windows; **no Node.js or npm required**).

```powershell
# Run unit & integration tests (stable scan, collection.db, pure-Rust T-DB Realm reader, .osz unpack, Discord RPC, taskbar layout)
cargo test

# Run in development mode
cargo run

# Build optimized standalone release executable
cargo build --release
```

The standalone release binary will be located at `target\release\osu-wave.exe`.

## License & Credits

- Original concept, UI design, and OWC catalogue data by [**tohrumeow**](https://github.com/tohrumeow/osu-wave) under the [MIT License](LICENSE) (osu! World Cup wiki data CC BY-NC 4.0).
