# zodiac

A small, Windows-first SoundCloud desktop client. zodiac opens SoundCloud in WebView2, blocks many advertising requests, and adds a playlist sidebar, optional full-playlist shuffle, a customizable accent color, and a native Windows title bar.

## Requirements

- Windows 10 or 11.
- The Microsoft Edge WebView2 Runtime (normally already installed; if the app reports it is missing or outdated, install the Evergreen Runtime from [Microsoft](https://developer.microsoft.com/microsoft-edge/webview2/)).
- To build from source: Rust stable with the MSVC toolchain. If Rust reports that the linker or Windows SDK is missing, install Visual Studio Build Tools and select **Desktop development with C++**.

## Build and install

To run from source, open PowerShell in the repository folder and run:

```powershell
cargo run
```

To build the optimized release app:

```powershell
cargo build --release
```

The standalone executable is `target\release\zodiac.exe`. It embeds the app and taskbar icon and opens without a command prompt. Download it from the [latest GitHub Release](https://github.com/zackaryvenom/soundcloud-rust-client/releases/latest), or copy the build output to another Windows 10/11 computer; Rust and the build tools are not needed there, but the Microsoft Edge WebView2 Runtime is required. There is no installer; run the executable directly. For compatibility with existing installations, zodiac keeps settings and cached filter lists under `%LOCALAPPDATA%\zCloud`, migrating existing data from `%LOCALAPPDATA%\RustCloud` on first launch. When run beside an existing `zcloud.exe`, it also reuses its WebView profile unless a zodiac profile already exists.

Debug runs via `cargo run` keep the PowerShell console available for logs. Release builds hide the console.

## Features

On startup, zodiac immediately uses cached Ghostery filter lists (or built-in rules if no cache exists), then refreshes stale lists in the background. Updated rules take effect without restarting. Lists are cached for 24 hours under `%LOCALAPPDATA%\zCloud`.

The sidebar lists your created and liked/saved playlists, with playlist artwork, search, and pinning. It reads the lists from SoundCloud in the existing signed-in WebView session; no separate login is needed. The playlist snapshot is cached locally; use the refresh button to look for changes. Click a playlist to open it. On narrow windows, the sidebar displays navigation icons.

Choose **Library** in the side menu to browse SoundCloud playlists and local songs together. Filter by source, search, pin items, and collapse the sidebar or its groups. The sidebar stays synchronized across views; pinned playlists and pinned local songs are also listed under Library in the side menu. Add folders of MP3s to include their songs and subfolders; zodiac reads basic title, artist, and embedded cover-art tags when available. Use **Rescan folders** after changing files, and **Reconnect** if Windows asks you to grant access again. Files, folder handles, and local paths stay in the local library view; SoundCloud playlist details and sidebar display state are sent to it. Because the side menu is drawn on the SoundCloud page, the titles of pinned local songs (not their files or paths) are sent there too. Local and SoundCloud playback pause each other, and the active player remains available on either page. The local player supports shuffle and repeat.

Press **F1** or use **Settings** in the side menu to choose an accent color and adjust playback and privacy options. The window has soft drifting lights behind frosted glass panels. Adjust **Light intensity**, turn off **Light motion**, or turn on **Song colors** so the lights follow the cover art; motion also respects Windows reduced-motion preferences. The Home page uses SoundCloud recommendations; its featured play button plays the first available recommendation.

Settings also include ad blocking, a cover-art glow that slowly drifts around and crossfades when the track changes, **Full-playlist shuffle** (off by default), and **Discord Rich Presence** (on by default). When Discord is running, Rich Presence shows the current track, artist, cover art, and playback progress. Toggle it under **F1 → Discord**. The artwork glow observes changes instead of polling while enabled. Full-playlist shuffle loads the remaining tracks in the active queue before shuffling; this may take a little while for large playlists. Preferences are saved to `%LOCALAPPDATA%\zCloud\settings.json`.

To prove the request hook works without waiting for SoundCloud to load an ad, run:

```powershell
cargo run -- --block-test
```

This opens a small test page that requests an image from `ads.soundcloud.com` and a synthetic MP3 from the observed SoundCloud ad-delivery path. The app should log both requests as `BLOCKED` in PowerShell and increment the counter in **F1 → Ad blocking**. WebView2 supplies a local empty `204 No Content` response for blocked requests instead of sending them to the host.

Run the filtering unit tests with:

```powershell
cargo test
```

For the galaxy, navigation, local player, and search regression tests, run `node --test tests\galaxy.test.cjs tests\page_transition.test.cjs tests\local_files_player.test.cjs tests\search.test.cjs` with Node.js installed.

## Scope

This prototype uses WebView2's `WebResourceRequested` event and the `ICoreWebView2_22` request-source filter, so it checks matching requests before they reach the network, including requests from frames. It uses the same filter-list sources as the other SoundCloud client—EasyList, Peter Lowe, and uBlock Origin lists—through the Rust `adblock` engine, plus a small set of app-specific rules. The list-based approach is much broader than a hand-maintained host list, but it does not guarantee every ad will be blocked: SoundCloud can change delivery, and this prototype does not implement cosmetic page filtering or every Ghostery/Electron integration feature. If list downloads fail and no cached lists are available, zodiac logs the error and falls back to its built-in rules. List sources are maintained by [Ghostery's adblocker project](https://github.com/ghostery/adblocker); individual lists may have their own licensing terms.

Full-playlist shuffle uses SoundCloud's in-page player queue and pagination. Because these are SoundCloud internals, the feature may need updating if SoundCloud changes its player; if loading stalls, zodiac reports that and shuffles the tracks currently available.

The playlist sidebar reads the signed-in SoundCloud playlist views in hidden same-origin frames and extracts playlist links and artwork. The sidebar can stop working if SoundCloud changes those pages or prevents the views from loading in a frame.
