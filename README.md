<div align="center">

<img src="assets/zcloud.png" width="104" alt="zodiac icon">

# zodiac

**A unique SoundCloud desktop client for Windows.**

[![Latest release](https://img.shields.io/github/v/release/zackaryvenom/soundcloud-rust-client?style=flat-square&color=82a5f0&label=release)](https://github.com/zackaryvenom/soundcloud-rust-client/releases/latest)
![Windows 10 and 11](https://img.shields.io/badge/Windows-10%20%7C%2011-2a2030?style=flat-square)
![Built with Rust](https://img.shields.io/badge/built%20with-Rust-c07a48?style=flat-square)

### [Download zodiac.exe](https://github.com/zackaryvenom/soundcloud-rust-client/releases/latest/download/zodiac.exe)

No installer. Download it and run it.

<img src="docs/screenshots/home.png" width="860" alt="zodiac home page with the side menu, pinned playlist and player bar">

<img src="docs/screenshots/player.png" width="860" alt="The full-window player with the Up next list">

</div>

## Highlights

| | |
|---|---|
| **Glass design** | Side menu, soft drifting lights and a waveform player that keeps every button in small windows. |
| **Full player** | Fills the window with a large cover and a clickable **Up next** list. |
| **Your colors** | Pick the accent and background colors, or let the lights follow the cover art. |
| **Real shuffle** | Shuffles the whole playlist, stays on, and applies to new playlists. |
| **Crossfade** | Blends local and SoundCloud songs into each other, up to 12 seconds. |
| **Library** | SoundCloud playlists and your own MP3s side by side, with search and pinning. |
| **Less noise** | Blocks many advertising requests before they reach the network. |
| **Discord** | Optional Rich Presence with the track, artist, cover and progress. |

## Getting started

1. Download **zodiac.exe** from the [latest release](https://github.com/zackaryvenom/soundcloud-rust-client/releases/latest).
2. Run it and sign in to SoundCloud inside the app.
3. Press **F1**, or choose **Settings**, to make it yours.

zodiac needs Windows 10 or 11 and the [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/), which most PCs already have.

## Using zodiac

**Player.** The button at the right of the player bar opens the full player; **Esc** closes it. Long playlists can take up to a minute to load before shuffling.

**Settings.** Accent color, background color, light intensity and motion, song colors, ad blocking, full-playlist shuffle, crossfade and Discord Rich Presence. Motion also follows the Windows reduced-motion setting.

**Library.** Add folders of MP3s; zodiac reads title, artist and cover art where available. Use **Rescan folders** after changing files. Pinned playlists and songs also appear in the side menu.

## Privacy

- Your files, folder access and local paths stay in the Library page.
- Titles of **pinned** local songs (not the files or paths) are sent to the SoundCloud page, because the side menu is drawn there.
- Settings and cached filter lists are stored in `%LOCALAPPDATA%\zCloud`.

## Build from source

You need stable Rust with the MSVC toolchain and, if the linker is missing, Visual Studio Build Tools with **Desktop development with C++**.

```powershell
cargo run                # debug build, with logs
cargo build --release    # target\release\zodiac.exe
```

Tests:

```powershell
cargo test
node --test tests\galaxy.test.cjs tests\page_transition.test.cjs tests\local_files_player.test.cjs tests\search.test.cjs
```

To check that blocking works, run `cargo run -- --block-test`; two requests should be logged as `BLOCKED`.

Pushing a tag such as `v0.2.0` builds `zodiac.exe` on GitHub and publishes it as a release.

## Good to know

- **Ad blocking is not complete.** zodiac uses EasyList, Peter Lowe and uBlock Origin lists (via [Ghostery's adblocker](https://github.com/ghostery/adblocker)) plus a few rules of its own. SoundCloud can change how ads are delivered, and page elements are not filtered. Lists are refreshed daily and have their own licensing terms.
- **Some features rely on SoundCloud's internals.** Shuffle, crossfade, Up next and the playlist list may need updates if SoundCloud changes its site.
- zodiac is an independent project and is not affiliated with SoundCloud.
