#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod desktop {
    use std::{
        error::Error,
        fs,
        path::{Path, PathBuf},
        sync::{
            atomic::{AtomicBool, AtomicUsize, Ordering},
            mpsc::{self, Receiver, Sender},
            Arc, Mutex, RwLock,
        },
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };

    use adblock::Engine;
    use discord_rich_presence::{
        activity::{self, ActivityType, Assets, Timestamps},
        DiscordIpc, DiscordIpcClient,
    };
    use webview2_com::{
        AcceleratorKeyPressedEventHandler, CoTaskMemPWSTR,
        Microsoft::Web::WebView2::Win32::{
            ICoreWebView2, ICoreWebView2_22, COREWEBVIEW2_KEY_EVENT_KIND,
            COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN, COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN,
            COREWEBVIEW2_PHYSICAL_KEY_STATUS, COREWEBVIEW2_WEB_RESOURCE_CONTEXT,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST,
            COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
        },
        WebResourceRequestedEventHandler,
    };
    use windows::{
        core::{w, Interface, PWSTR},
        Win32::System::Com::IStream,
    };
    use winit::{
        application::ApplicationHandler,
        dpi::{LogicalPosition, LogicalSize},
        event::WindowEvent,
        event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
        window::{Icon, Window, WindowId},
    };
    use wry::{Rect, WebContext, WebView, WebViewBuilder, WebViewExtWindows};
    use zodiac::{build_filter_engine, should_block};

    const SOUNDCLOUD_URL: &str = "https://soundcloud.com/";
    const SOUNDCLOUD_HOME_URL: &str = "https://soundcloud.com/discover";
    const LOCAL_FILES_URL: &str = "zcloudfiles://localhost/";
    const LOCAL_FILES_ORIGIN: &str = "http://zcloudfiles.localhost/";
    const LOCAL_FILES_HTML: &str = include_str!("local_files.html");
    const GALAXY_SCRIPT: &str = include_str!("galaxy.js");
    const PAGE_TRANSITION_SCRIPT: &str = include_str!("page_transition.js");
    const DISCORD_APPLICATION_ID: &str = "1090770350251458592";
    const FILTER_LIST_CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
    const APP_ICON_PNG: &[u8] = include_bytes!("../assets/zcloud.png");
    const FILTER_LIST_URLS: &[&str] = &[
        "https://raw.githubusercontent.com/ghostery/adblocker/master/packages/adblocker/assets/easylist/easylist.txt",
        "https://raw.githubusercontent.com/ghostery/adblocker/master/packages/adblocker/assets/peter-lowe/serverlist.txt",
        "https://raw.githubusercontent.com/ghostery/adblocker/master/packages/adblocker/assets/ublock-origin/badware.txt",
        "https://raw.githubusercontent.com/ghostery/adblocker/master/packages/adblocker/assets/ublock-origin/filters-2020.txt",
        "https://raw.githubusercontent.com/ghostery/adblocker/master/packages/adblocker/assets/ublock-origin/filters-2021.txt",
        "https://raw.githubusercontent.com/ghostery/adblocker/master/packages/adblocker/assets/ublock-origin/filters-2022.txt",
        "https://raw.githubusercontent.com/ghostery/adblocker/master/packages/adblocker/assets/ublock-origin/filters-2023.txt",
        "https://raw.githubusercontent.com/ghostery/adblocker/master/packages/adblocker/assets/ublock-origin/filters-2024.txt",
        "https://raw.githubusercontent.com/ghostery/adblocker/master/packages/adblocker/assets/ublock-origin/filters.txt",
        "https://raw.githubusercontent.com/ghostery/adblocker/master/packages/adblocker/assets/ublock-origin/quick-fixes.txt",
        "https://raw.githubusercontent.com/ghostery/adblocker/master/packages/adblocker/assets/ublock-origin/resource-abuse.txt",
        "https://raw.githubusercontent.com/ghostery/adblocker/master/packages/adblocker/assets/ublock-origin/unbreak.txt",
        "https://raw.githubusercontent.com/ghostery/adblocker/master/packages/adblocker/assets/easylist/easyprivacy.txt",
        "https://raw.githubusercontent.com/ghostery/adblocker/master/packages/adblocker/assets/ublock-origin/privacy.txt",
        "https://raw.githubusercontent.com/ghostery/adblocker/master/packages/adblocker/assets/easylist/easylist-cookie.txt",
        "https://raw.githubusercontent.com/ghostery/adblocker/master/packages/adblocker/assets/ublock-origin/annoyances-others.txt",
        "https://raw.githubusercontent.com/ghostery/adblocker/master/packages/adblocker/assets/ublock-origin/annoyances-cookies.txt",
    ];

    #[derive(Clone, serde::Serialize, serde::Deserialize)]
    #[serde(default)]
    struct AppSettings {
        ad_block_enabled: bool,
        accent_color: String,
        theme: String,
        cover_glow_enabled: bool,
        galaxy_motion_enabled: bool,
        galaxy_intensity: u8,
        full_playlist_shuffle_enabled: bool,
        discord_rich_presence_enabled: bool,
    }

    impl Default for AppSettings {
        fn default() -> Self {
            Self {
                ad_block_enabled: true,
                accent_color: String::from("#ff5500"),
                theme: String::from("riot-static"),
                cover_glow_enabled: false,
                galaxy_motion_enabled: true,
                galaxy_intensity: 100,
                full_playlist_shuffle_enabled: false,
                discord_rich_presence_enabled: true,
            }
        }
    }

    #[derive(serde::Deserialize)]
    #[serde(tag = "type")]
    enum SettingsMessage {
        #[serde(rename = "adblock")]
        AdBlock { enabled: bool },
        #[serde(rename = "accent")]
        Accent { color: String },
        #[serde(rename = "theme")]
        Theme { name: String },
        #[serde(rename = "coverGlow")]
        CoverGlow { enabled: bool },
        #[serde(rename = "galaxyMotion")]
        GalaxyMotion { enabled: bool },
        #[serde(rename = "galaxyIntensity")]
        GalaxyIntensity { value: u8 },
        #[serde(rename = "fullPlaylistShuffle")]
        FullPlaylistShuffle { enabled: bool },
        #[serde(rename = "discordRichPresence")]
        DiscordRichPresence { enabled: bool },
        #[serde(rename = "trackUpdate")]
        TrackUpdate { track: PlaybackTrack },
        #[serde(rename = "openLocalFiles")]
        OpenLocalFiles,
        #[serde(rename = "soundCloudPlaying")]
        SoundCloudPlaying,
        #[serde(rename = "librarySnapshot")]
        LibrarySnapshot {
            items: Vec<LibraryPlaylist>,
            sidebar: SidebarState,
        },
    }

    #[derive(serde::Deserialize)]
    #[serde(tag = "type")]
    enum LocalFilesMessage {
        #[serde(rename = "show-soundcloud")]
        ShowSoundCloud,
        #[serde(rename = "local-playing")]
        Playing,
        #[serde(rename = "local-cleared")]
        Cleared,
        #[serde(rename = "local-ready")]
        Ready,
        #[serde(rename = "open-playlist")]
        OpenPlaylist { url: String },
        #[serde(rename = "pin-playlist")]
        PinPlaylist { url: String, pinned: bool },
        #[serde(rename = "open-route")]
        OpenRoute { route: String },
        #[serde(rename = "open-settings")]
        OpenSettings,
        #[serde(rename = "sidebar-action")]
        SidebarAction { action: String, value: String },
    }

    #[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
    struct LibraryPlaylist {
        title: String,
        url: String,
        artwork: String,
        pinned: bool,
        kind: String,
    }

    #[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize)]
    struct SidebarState {
        compact: bool,
        query: String,
        collapsed: Vec<String>,
        status: String,
        scrollbar: u32,
    }

    #[derive(Clone, Debug, PartialEq, serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct PlaybackTrack {
        title: String,
        author: String,
        artwork: String,
        elapsed: String,
        duration: String,
        is_playing: bool,
    }

    enum PresenceCommand {
        SetEnabled(bool),
        Track(PlaybackTrack),
    }

    impl PlaybackTrack {
        fn has_same_presence_as(&self, other: &Self) -> bool {
            self.title == other.title
                && self.author == other.author
                && self.artwork == other.artwork
                && self.duration == other.duration
                && self.is_playing == other.is_playing
        }
    }

    fn spawn_presence_worker(enabled: bool) -> std::io::Result<Sender<PresenceCommand>> {
        let (sender, receiver) = mpsc::channel();
        std::thread::Builder::new()
            .name(String::from("rustcloud-discord-presence"))
            .spawn(move || run_presence_worker(receiver, enabled))?;
        Ok(sender)
    }

    fn run_presence_worker(receiver: Receiver<PresenceCommand>, mut enabled: bool) {
        const RETRY_INTERVAL: Duration = Duration::from_secs(30);
        const ACTIVITY_REFRESH_INTERVAL: Duration = Duration::from_secs(15);

        let mut client: Option<DiscordIpcClient> = None;
        let mut latest_track: Option<PlaybackTrack> = None;
        let mut activity_set = false;
        let mut activity_dirty = true;
        let mut next_connect_attempt = Instant::now();
        let mut next_activity_refresh = Instant::now();

        loop {
            match receiver.recv_timeout(Duration::from_secs(1)) {
                Ok(PresenceCommand::SetEnabled(next_enabled)) => {
                    if enabled != next_enabled {
                        enabled = next_enabled;
                        if enabled {
                            activity_dirty = true;
                            next_connect_attempt = Instant::now();
                            next_activity_refresh = Instant::now();
                        } else {
                            clear_discord_activity(&mut client, &mut activity_set);
                            close_discord_client(&mut client);
                        }
                    }
                }
                Ok(PresenceCommand::Track(track)) => {
                    let metadata_changed = latest_track
                        .as_ref()
                        .is_none_or(|current| !current.has_same_presence_as(&track));
                    latest_track = Some(track);
                    if metadata_changed {
                        activity_dirty = true;
                        next_activity_refresh = Instant::now();
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }

            if !enabled {
                continue;
            }
            let Some(track) = latest_track.as_ref() else {
                continue;
            };
            if !track.is_playing || track.title.trim().is_empty() || track.author.trim().is_empty()
            {
                clear_discord_activity(&mut client, &mut activity_set);
                activity_dirty = false;
                continue;
            }

            let now = Instant::now();
            if client.is_none() && now >= next_connect_attempt {
                next_connect_attempt = now + RETRY_INTERVAL;
                let mut new_client = DiscordIpcClient::new(DISCORD_APPLICATION_ID);
                match new_client.connect() {
                    Ok(()) => {
                        client = Some(new_client);
                        activity_dirty = true;
                        next_activity_refresh = now;
                        println!("Connected to Discord Rich Presence.");
                    }
                    Err(error) => {
                        eprintln!("Could not initialize Discord Rich Presence: {error}");
                    }
                }
            }
            if !activity_dirty && now < next_activity_refresh {
                continue;
            }

            let result = client
                .as_mut()
                .map(|client| client.set_activity(discord_activity(track)));
            match result {
                Some(Ok(())) => {
                    activity_set = true;
                    activity_dirty = false;
                    next_activity_refresh = now + ACTIVITY_REFRESH_INTERVAL;
                }
                Some(Err(error)) => {
                    eprintln!("Could not update Discord Rich Presence: {error}");
                    client.take();
                    activity_set = false;
                    activity_dirty = true;
                    next_connect_attempt = now + RETRY_INTERVAL;
                }
                None => {}
            }
        }

        clear_discord_activity(&mut client, &mut activity_set);
        close_discord_client(&mut client);
    }

    fn clear_discord_activity(client: &mut Option<DiscordIpcClient>, activity_set: &mut bool) {
        if !*activity_set {
            return;
        }
        if let Some(Err(error)) = client.as_mut().map(DiscordIpc::clear_activity) {
            eprintln!("Could not clear Discord Rich Presence: {error}");
            client.take();
        }
        *activity_set = false;
    }

    fn close_discord_client(client: &mut Option<DiscordIpcClient>) {
        if let Some(mut client) = client.take() {
            if let Err(error) = client.close() {
                eprintln!("Could not close the Discord Rich Presence connection: {error}");
            }
        }
    }

    fn discord_activity(track: &PlaybackTrack) -> activity::Activity<'static> {
        let title = limit_discord_text(&track.title);
        let author = limit_discord_text(&track.author);
        let artwork = if is_https_url(&track.artwork) {
            track.artwork.replace("50x50.", "500x500.")
        } else {
            String::from("soundcloud-logo")
        };
        let mut activity = activity::Activity::new()
            .details(title)
            .state(author)
            .activity_type(ActivityType::Listening)
            .assets(
                Assets::new()
                    .large_image(artwork)
                    .large_text("SoundCloud")
                    .small_image("soundcloud-logo")
                    .small_text("SoundCloud"),
            );
        if let Some((start, end)) = presence_timestamps(track) {
            activity = activity.timestamps(Timestamps::new().start(start).end(end));
        }
        activity
    }

    fn limit_discord_text(value: &str) -> String {
        let value = value.trim();
        if value.chars().count() > 128 {
            format!("{}...", value.chars().take(125).collect::<String>())
        } else {
            value.to_string()
        }
    }

    fn is_https_url(value: &str) -> bool {
        value.starts_with("https://")
            && value.len() <= 2048
            && !value.chars().any(char::is_whitespace)
    }

    fn parse_time_millis(value: &str) -> Option<i64> {
        let value = value.trim();
        let (sign, value) = match value.strip_prefix('-') {
            Some(value) => (-1_i64, value),
            None => (1_i64, value),
        };
        if value.is_empty() {
            return None;
        }
        let seconds = value.split(':').try_fold(0_i64, |total, part| {
            let part = part.parse::<i64>().ok()?;
            if part < 0 {
                return None;
            }
            total.checked_mul(60)?.checked_add(part)
        })?;
        seconds.checked_mul(1000)?.checked_mul(sign)
    }

    fn presence_timestamps(track: &PlaybackTrack) -> Option<(i64, i64)> {
        presence_timestamps_at(track, unix_timestamp_millis())
    }

    fn presence_timestamps_at(track: &PlaybackTrack, now: i64) -> Option<(i64, i64)> {
        let elapsed = parse_time_millis(&track.elapsed)?.max(0);
        let parsed_duration = parse_time_millis(&track.duration)?;
        let duration = if parsed_duration < 0 {
            elapsed.saturating_add(parsed_duration.saturating_abs())
        } else {
            parsed_duration
        };
        if duration <= 0 {
            return None;
        }
        let start = now.saturating_sub(elapsed);
        Some((start, start.saturating_add(duration)))
    }

    fn unix_timestamp_millis() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .min(i64::MAX as u128) as i64
    }

    const SETTINGS_UI_SCRIPT: &str = r##"
(() => {
    if (window.top !== window || window.__rustcloudSettingsMounted) return;
    window.__rustcloudSettingsMounted = true;

    const settings = {
        ad_block_enabled: true,
        accent_color: '#ff5500',
        theme: 'riot-static',
        cover_glow_enabled: false,
        galaxy_motion_enabled: true,
        galaxy_intensity: 100,
        full_playlist_shuffle_enabled: false,
        discord_rich_presence_enabled: true,
        ...(window.__RUSTCLOUD_SETTINGS__ || {})
    };
    const uiPreferencesKey = 'rustcloud.ui-preferences.v2';
    try {
        const savedPreferences = JSON.parse(localStorage.getItem(uiPreferencesKey) || 'null');
        if (savedPreferences && typeof savedPreferences === 'object') {
            if (typeof savedPreferences.accent_color === 'string' &&
                /^#[0-9a-f]{6}$/i.test(savedPreferences.accent_color)) {
                settings.accent_color = savedPreferences.accent_color;
            }
        }
    } catch (error) {
        console.warn('[zodiac] Could not restore theme preferences:', error);
    }
    settings.theme = 'riot-static';
    const saveUiPreferences = () => {
        try {
            localStorage.setItem(uiPreferencesKey, JSON.stringify({
                theme: settings.theme,
                accent_color: settings.accent_color
            }));
        } catch (error) {
            console.warn('[zodiac] Could not save theme preferences:', error);
        }
    };

    let shufflePatchTimer = null;
    let shufflePatchAttempts = 0;
    let shuffleLoading = false;
    const shufflePageSize = 100;

    const showShuffleStatus = message => {
        if (typeof window.__RUSTCLOUD_SHUFFLE_NOTIFY__ === 'function') {
            window.__RUSTCLOUD_SHUFFLE_NOTIFY__(message);
        } else {
            console.info(`[zodiac] ${message}`);
        }
    };

    const findWebpackRequire = () => {
        for (const key of Object.keys(window)) {
            if (!key.startsWith('webpackChunk') || !Array.isArray(window[key])) continue;
            let runtime;
            try {
                window[key].push([[], {}, candidate => { runtime = candidate; }]);
            } catch (error) {
                console.warn('[zodiac] Could not inspect SoundCloud modules:', error);
            }
            if (runtime && runtime.c) return runtime;
        }

        const legacyChunks = window.webpackJsonp;
        if (Array.isArray(legacyChunks)) {
            let runtime;
            const moduleId = `rustcloud_runtime_${Date.now()}`;
            try {
                legacyChunks.push([[], {
                    [moduleId]: (_module, _exports, require) => { runtime = require; }
                }, [[moduleId]]]);
            } catch (error) {
                console.warn('[zodiac] Could not inspect SoundCloud modules:', error);
            }
            if (runtime && runtime.c) return runtime;
        }

        return null;
    };

    const findShuffleController = runtime => {
        for (const cachedModule of Object.values(runtime.c || {})) {
            const exported = cachedModule && cachedModule.exports;
            for (const candidate of [exported, exported && exported.default]) {
                if (
                    candidate &&
                    typeof candidate.toggleShuffle === 'function' &&
                    typeof candidate.getQueue === 'function' &&
                    typeof candidate.hasMoreAhead === 'function' &&
                    typeof candidate.pullNext === 'function'
                ) {
                    return candidate;
                }
            }
        }
        return null;
    };

    const isShuffleActive = () => {
        const control = document.querySelector(
            'button[aria-label*="shuffle" i], button[title*="shuffle" i], ' +
            'button[class*="shuffle"], [role="button"][aria-label*="shuffle" i]'
        );
        if (!control) return false;
        return control.getAttribute('aria-pressed') === 'true' ||
            [...control.classList].some(name => /(?:active|shuffling)/i.test(name));
    };

    const installShuffleEnhancement = () => {
        if (!settings.full_playlist_shuffle_enabled || window.__rustcloudShuffleController) return;
        const runtime = findWebpackRequire();
        const controller = runtime && findShuffleController(runtime);
        if (!controller) {
            if (!shufflePatchTimer) {
                shufflePatchAttempts = 0;
                shufflePatchTimer = window.setInterval(() => {
                    if (!settings.full_playlist_shuffle_enabled) {
                        clearInterval(shufflePatchTimer);
                        shufflePatchTimer = null;
                        return;
                    }
                    shufflePatchAttempts++;
                    const nextRuntime = findWebpackRequire();
                    const nextController = nextRuntime && findShuffleController(nextRuntime);
                    if (nextController) {
                        clearInterval(shufflePatchTimer);
                        shufflePatchTimer = null;
                        patchShuffleController(nextController);
                    } else if (shufflePatchAttempts >= 80) {
                        clearInterval(shufflePatchTimer);
                        shufflePatchTimer = null;
                        showShuffleStatus('Full-playlist shuffle is unavailable on this SoundCloud version.');
                    }
                }, 500);
            }
            return;
        }
        patchShuffleController(controller);
    };

    const patchShuffleController = controller => {
        if (window.__rustcloudShuffleController) return;
        const originalToggle = controller.toggleShuffle;
        controller.toggleShuffle = async function(...args) {
            if (!settings.full_playlist_shuffle_enabled || isShuffleActive()) {
                return originalToggle.apply(this, args);
            }
            if (shuffleLoading) return;

            const queue = controller.getQueue();
            if (!queue || !controller.hasMoreAhead()) {
                return originalToggle.apply(this, args);
            }

            shuffleLoading = true;
            const startedAt = Date.now();
            showShuffleStatus('Loading the rest of this playlist before shuffling…');
            try {
                while (controller.hasMoreAhead()) {
                    if (!settings.full_playlist_shuffle_enabled) {
                        throw new Error('Full-playlist shuffle was disabled.');
                    }
                    if (Date.now() - startedAt > 60000) {
                        throw new Error('Loading the playlist timed out.');
                    }

                    const currentQueue = controller.getQueue();
                    const previousLength = currentQueue ? currentQueue.length : 0;
                    let requestError = null;
                    Promise.resolve(controller.pullNext(shufflePageSize))
                        .catch(error => { requestError = error; });

                    const requestDeadline = Date.now() + 10000;
                    let advanced = false;
                    while (Date.now() < requestDeadline) {
                        await new Promise(resolve => setTimeout(resolve, 200));
                        if (requestError) throw requestError;
                        const updatedQueue = controller.getQueue();
                        const updatedLength = updatedQueue ? updatedQueue.length : 0;
                        if (updatedLength > previousLength || !controller.hasMoreAhead()) {
                            advanced = true;
                            break;
                        }
                    }
                    if (!advanced) throw new Error('SoundCloud did not load another playlist page.');
                }
                const loadedQueue = controller.getQueue();
                showShuffleStatus(`Loaded ${loadedQueue ? loadedQueue.length : 'all'} tracks. Shuffling now.`);
            } catch (error) {
                console.warn('[zodiac] Full-playlist shuffle could not load every track:', error);
                showShuffleStatus('Could not load every track; shuffling the tracks currently loaded.');
            } finally {
                shuffleLoading = false;
            }

            return originalToggle.apply(this, args);
        };
        window.__rustcloudShuffleController = controller;
    };

    const mount = () => {
        if (!document.documentElement || document.getElementById('rustcloud-settings-host')) return;

        const host = document.createElement('div');
        host.id = 'rustcloud-settings-host';
        host.style.cssText = 'position:fixed;z-index:2147483647;inset:0;pointer-events:none;';
        host.style.setProperty('--accent', settings.accent_color);

        const root = host.attachShadow({ mode: 'open' });
        root.innerHTML = `
            <style>
                * { box-sizing: border-box; }
                :host {
                    color-scheme: dark; font-family: "Segoe UI", system-ui, sans-serif;
                    --theme-surface:#17171b; --theme-card:#ffffff0d; --theme-border:#ffffff18;
                }
                :host([data-theme="riot-static"]) {
                    --theme-surface:#0c0c0e; --theme-card:#ffffff08; --theme-border:#ffffff32;
                }
                button, input { font: inherit; }
                *::-webkit-scrollbar { width:10px; height:10px; }
                *::-webkit-scrollbar-track { background:var(--theme-surface); }
                *::-webkit-scrollbar-thumb {
                    border:2px solid var(--theme-surface); border-radius:999px;
                    background:var(--theme-border);
                }
                *::-webkit-scrollbar-thumb:hover { background:var(--accent); }
                #cover-art-glow-a, #cover-art-glow-b {
                    position: fixed; inset: -14%; z-index: 0; opacity: 0;
                    background-position: center; background-size: cover;
                    filter: blur(78px) saturate(1.65); transform: scale(1.08);
                    mix-blend-mode: screen; pointer-events: none;
                    mask-image: radial-gradient(ellipse at center, #000 12%, transparent 78%);
                    -webkit-mask-image: radial-gradient(ellipse at center, #000 12%, transparent 78%);
                    transition: opacity 1400ms cubic-bezier(.22,.61,.36,1);
                }
                kbd {
                    padding: 2px 6px; border-radius: 5px; background: #ffffff16;
                    color: #c9c9ce; font-size: 11px;
                }
                #scrim {
                    position: fixed; inset: 0; z-index: 1; background: #0008;
                    opacity: 0; pointer-events: none; transition: opacity 180ms ease;
                }
                #scrim.open { opacity: 1; pointer-events: auto; }
                #panel {
                    position: fixed; inset: 0 0 0 auto; z-index: 2;
                    width: min(390px, calc(100vw - 24px)); padding: 28px;
                    color: #f5f5f7; background: var(--theme-surface);
                    border-left: 1px solid var(--theme-border); box-shadow: -20px 0 60px #0007;
                    transform: translateX(105%); transition: transform 220ms ease;
                    pointer-events: auto; overflow-y: auto;
                }
                #panel.open { transform: translateX(0); }
                .topline { display:flex; align-items:center; justify-content:space-between; }
                .eyebrow {
                    margin: 0 0 8px; color: var(--accent); font-size: 11px;
                    font-weight: 700; letter-spacing: .14em; text-transform: uppercase;
                }
                h1 { margin: 0; font-size: 24px; letter-spacing: -.03em; }
                #close {
                    width: 36px; height: 36px; border: 1px solid #ffffff1c;
                    border-radius: 50%; color: #eee; background: #ffffff0c;
                    cursor: pointer; font-size: 20px;
                }
                .intro { margin: 10px 0 26px; color: #a7a7b0; font-size: 13px; line-height: 1.5; }
                .section-label {
                    margin: 22px 0 10px; color: #85858e; font-size: 11px;
                    font-weight: 700; letter-spacing: .12em; text-transform: uppercase;
                }
                .card {
                    padding: 16px; border: 1px solid var(--theme-border); border-radius: 15px;
                    background: linear-gradient(145deg,var(--theme-card),#ffffff05);
                }
                .row { display:flex; align-items:center; justify-content:space-between; gap:16px; }
                .title { color:#f5f5f7; font-size:14px; font-weight:600; }
                .description { margin-top:5px; color:#96969f; font-size:12px; line-height:1.45; }
                .switch { position:relative; width:44px; height:26px; flex:none; }
                .switch input { position:absolute; opacity:0; width:1px; height:1px; }
                .track {
                    position:absolute; inset:0; border-radius:99px; background:#45454d;
                    cursor:pointer; transition:background 160ms ease;
                }
                .track::after {
                    content:""; position:absolute; top:3px; left:3px; width:20px; height:20px;
                    border-radius:50%; background:#fff; transition:transform 160ms ease;
                }
                .switch input:checked + .track { background:var(--accent); }
                .switch input:checked + .track::after { transform:translateX(18px); }
                .switch input:focus-visible + .track { outline:2px solid #fff; outline-offset:3px; }
                .palette { display:flex; flex-wrap:wrap; gap:11px; align-items:center; }
                .swatch {
                    width:27px; height:27px; padding:0; border:2px solid transparent;
                    border-radius:50%; cursor:pointer;
                }
                .swatch.active { outline:2px solid #fff; outline-offset:3px; }
                :host([data-theme="riot-static"]) #panel,
                :host([data-theme="riot-static"]) #library-panel {
                    border-color:#ffffff48;
                }
                :host([data-theme="riot-static"]) #panel { border-left-width:3px; }
                :host([data-theme="riot-static"]) .card {
                    border-radius:6px; background:linear-gradient(120deg,#ffffff0b,#ffffff03);
                    box-shadow:inset 3px 0 #ffffff60;
                }
                :host([data-theme="riot-static"]) .section-label {
                    color:#ededed; letter-spacing:.2em;
                }
                :host([data-theme="riot-static"]) h1 {
                    color:#f4f4f4; font-weight:900; letter-spacing:.025em;
                    text-transform:uppercase; text-shadow:2px 2px 0 #555;
                }
                #custom-color {
                    width:32px; height:32px; padding:0; overflow:hidden; border:0;
                    border-radius:50%; background:transparent; cursor:pointer;
                }
                #custom-color::-webkit-color-swatch-wrapper { padding:0; }
                #custom-color::-webkit-color-swatch { border:2px solid #ffffff65; border-radius:50%; }
                .footer { margin-top:28px; color:#777780; font-size:11px; }
                #shuffle-status {
                    position:fixed; right:22px; bottom:22px; z-index:4;
                    max-width:min(360px,calc(100vw - 32px)); padding:12px 16px;
                    border:1px solid #ffffff1c; border-radius:12px; color:#f5f5f7;
                    background:#17171bf2; box-shadow:0 10px 32px #0007;
                    font-size:13px; line-height:1.45; opacity:0;
                    transform:translateY(8px); transition:opacity 180ms ease,transform 180ms ease;
                    pointer-events:none;
                }
                #shuffle-status.visible { opacity:1; transform:translateY(0); }
                :host([data-theme="riot-static"]) {
                    --station-ink:#e8e5dc; --station-muted:#9c9b94;
                    --station-paper:#171816; --station-line:#454640;
                    --station-accent:var(--accent);
                    --station-font:"Bahnschrift","Arial Narrow",Impact,sans-serif;
                }
                #station-masthead {
                    display:none; position:fixed; inset:0 0 auto; z-index:0;
                    grid-template-columns:minmax(270px,1fr) auto minmax(200px,1fr);
                    align-items:center; gap:20px; height:82px; padding:0 24px;
                    color:var(--station-ink); background:#171816;
                    border-bottom:2px solid var(--station-ink); pointer-events:auto;
                }
                :host([data-theme="riot-static"]) #station-masthead { display:grid; }
                .station-brand { display:flex; align-items:baseline; gap:10px; min-width:0; }
                .station-brand-name {
                    color:var(--station-ink); font:900 29px/.9 var(--station-font);
                    letter-spacing:-.055em; text-transform:none; white-space:nowrap;
                }
                .station-brand-mark { color:var(--station-accent); }
                .station-brand-note {
                    color:var(--station-muted); font:700 9px/1.2 var(--station-font);
                    letter-spacing:.13em; text-transform:uppercase; white-space:nowrap;
                }
                .station-frequency {
                    color:var(--station-muted); font:800 10px/1.4 var(--station-font);
                    letter-spacing:.18em; text-align:center; text-transform:uppercase;
                }
                .station-frequency strong {
                    display:block; color:var(--station-accent); font-size:15px;
                    letter-spacing:.13em;
                }
                #station-search-form {
                    display:flex; align-items:center; justify-self:center;
                    width:min(100%,240px); height:36px;
                    border:1px solid #66675f; background:#0f100e;
                }
                :host([data-theme="riot-static"]) #station-search-form { display:flex; }
                #station-search {
                    width:100%; min-width:0; padding:0 10px; border:0; outline:0;
                    color:var(--station-ink); background:transparent;
                    font:12px var(--station-font); letter-spacing:.04em;
                }
                #station-search-form button {
                    height:100%; padding:0 12px; border:0; border-left:1px solid #66675f;
                    color:var(--station-ink); background:transparent;
                    font:800 10px var(--station-font); letter-spacing:.1em;
                    text-transform:uppercase; cursor:pointer;
                }
                #station-search-form button:hover { color:var(--station-accent); }
                .station-transmission {
                    display:flex; justify-content:flex-end; align-items:center; gap:9px;
                    color:var(--station-muted); font:700 10px/1.3 var(--station-font);
                    letter-spacing:.12em; text-transform:uppercase; white-space:nowrap;
                }
                #station-center-header {
                    display:none; position:fixed; top:82px; right:276px; left:220px;
                    z-index:0;
                    grid-template-columns:minmax(0,1fr) minmax(180px,240px) auto;
                    align-items:center; gap:18px; height:82px; padding:15px 28px;
                    color:var(--station-ink); background:#171816;
                    border-bottom:3px double var(--station-line); pointer-events:auto;
                }
                :host([data-theme="riot-static"]) #station-center-header { display:grid; }
                .station-center-heading {
                    display:flex; min-width:0; flex-direction:column; justify-content:center;
                }
                .station-center-heading .eyebrow {
                    margin:0 0 7px; color:var(--station-accent);
                    font:800 10px/1 var(--station-font); letter-spacing:.18em;
                }
                .station-center-title {
                    margin:0; color:var(--station-ink);
                    font:900 clamp(34px,3.2vw,40px)/.9 var(--station-font); letter-spacing:-.06em;
                    text-transform:uppercase; white-space:nowrap;
                }
                .station-center-title span { color:var(--station-accent); }
                .station-issue-stamp {
                    justify-self:end; align-self:center; margin:0; padding:7px 8px 6px;
                    border:1px solid var(--station-accent); color:var(--station-accent);
                    font:800 9px/1.2 var(--station-font); letter-spacing:.14em;
                    text-align:center; text-transform:uppercase; transform:rotate(-2deg);
                }
                .station-live-dot {
                    width:8px; height:8px; border-radius:50%;
                    background:var(--station-accent); box-shadow:0 0 11px var(--station-accent);
                }
                :host([data-theme="riot-static"]) #library-launcher { display:none!important; }
                :host([data-theme="riot-static"]) #library-panel,
                :host([data-theme="riot-static"]) #library-panel.open {
                    position:fixed; inset:82px auto var(--station-player-height,76px) 0; z-index:0;
                    width:220px; gap:16px; padding:22px 15px;
                    border-right:1px solid var(--station-line); box-shadow:none;
                    transform:none; transition:none;
                }
                :host([data-theme="riot-static"]) .library-header {
                    padding-bottom:10px; border-bottom:1px dashed #73736a;
                }
                :host([data-theme="riot-static"]) .library-header .eyebrow {
                    margin-bottom:8px; color:var(--station-accent);
                    font:800 10px/1 var(--station-font); letter-spacing:.2em;
                }
                :host([data-theme="riot-static"]) .library-header h2 {
                    color:var(--station-ink); font:900 20px/1 var(--station-font);
                    letter-spacing:-.025em; text-transform:uppercase;
                }
                :host([data-theme="riot-static"]) #library-close { display:none; }
                :host([data-theme="riot-static"]) .library-actions { gap:0; }
                :host([data-theme="riot-static"]) #library-refresh {
                    width:30px; height:30px; border-radius:0;
                    color:var(--station-ink); background:transparent;
                }
                #station-nav { display:none; }
                :host([data-theme="riot-static"]) #station-nav { display:grid; gap:3px; }
                .station-nav-link {
                    display:flex; align-items:center; justify-content:space-between;
                    padding:9px 8px; border-left:2px solid transparent;
                    color:#b7b6ae; font:700 12px/1.2 var(--station-font);
                    letter-spacing:.05em; text-decoration:none; text-transform:uppercase;
                }
                .station-nav-link:hover,
                .station-nav-link[aria-current="page"] {
                    border-left-color:var(--station-accent); color:var(--station-ink);
                    background:#ffffff0a;
                }
                .station-nav-count { color:#73746d; font-size:10px; }
                :host([data-theme="riot-static"]) #library-search {
                    padding:8px; border-radius:0; border-style:dashed;
                    background:#ffffff05; font:11px var(--station-font);
                }
                :host([data-theme="riot-static"]) #playlist-items { min-height:0; }
                :host([data-theme="riot-static"]) .library-group-title {
                    color:var(--station-accent); font:800 10px/1 var(--station-font);
                    letter-spacing:.16em;
                }
                :host([data-theme="riot-static"]) .library-item-row {
                    gap:4px; border:1px dotted #4a4b44; border-radius:0;
                    background:#ffffff03;
                }
                :host([data-theme="riot-static"]) .library-item {
                    gap:9px; padding:5px; border-radius:0; color:var(--station-ink);
                    font:750 11px/1.25 var(--station-font); text-transform:uppercase;
                }
                :host([data-theme="riot-static"]) .library-item:hover {
                    background:#ffffff0a;
                }
                :host([data-theme="riot-static"]) .library-item img,
                :host([data-theme="riot-static"]) .library-art-placeholder {
                    width:36px; height:36px; border-radius:0;
                    border:1px solid #77786f;
                }
                :host([data-theme="riot-static"]) .library-item-title {
                    font:750 11px/1.25 var(--station-font); text-transform:uppercase;
                }
                :host([data-theme="riot-static"]) .library-pin {
                    width:25px; height:25px; border-radius:0; font-size:12px;
                }
                :host([data-theme="riot-static"]) #library-status {
                    color:var(--station-muted); font:10px/1.3 var(--station-font);
                }
                #station-onair {
                    display:none; position:fixed;
                    inset:82px 0 var(--station-player-height,76px) auto; z-index:0;
                    flex-direction:column; gap:16px; width:276px; padding:22px 16px;
                    color:var(--station-ink); background:#131411;
                    border-left:1px solid var(--station-line); pointer-events:auto;
                    overflow-y:auto;
                }
                :host([data-theme="riot-static"]) #station-onair { display:flex; }
                .station-onair-heading {
                    display:flex; align-items:center; justify-content:space-between;
                    padding-bottom:10px; border-bottom:1px dashed #65665e;
                    font:900 17px/1 var(--station-font); text-transform:uppercase;
                }
                #station-play-state {
                    color:var(--station-accent); font:800 9px/1 var(--station-font);
                    letter-spacing:.14em;
                }
                #station-artwork {
                    width:100%; aspect-ratio:1; object-fit:cover;
                    border:2px dotted #c7c4b8; outline:1px solid #77786f;
                    outline-offset:4px; background:#22231f;
                    filter:grayscale(1) contrast(1.15);
                }
                #station-artwork[hidden],
                .station-art-placeholder[hidden] { display:none!important; }
                .station-art-placeholder {
                    display:grid; aspect-ratio:1; place-items:center;
                    border:2px dotted #c7c4b8; outline:1px solid #77786f;
                    outline-offset:4px;
                    background:
                        radial-gradient(circle at center,#171816 0 10%,transparent 11%),
                        repeating-radial-gradient(circle at center,#d8d5ca 0 1px,#22231f 1px 4px);
                }
                .station-art-placeholder span {
                    padding:4px 6px; color:#0c0d0b; background:var(--station-accent);
                    font:900 10px/1 var(--station-font); letter-spacing:.12em;
                    transform:rotate(-5deg);
                }
                .station-onair-label {
                    margin:0 0 7px; color:var(--station-accent);
                    font:800 10px/1 var(--station-font); letter-spacing:.18em;
                    text-transform:uppercase;
                }
                #station-track-title {
                    margin:0; color:var(--station-ink);
                    font:900 22px/.95 var(--station-font); letter-spacing:-.045em;
                    text-transform:uppercase;
                }
                #station-track-artist {
                    margin:0; color:#b1b0a7;
                    font:700 12px/1.3 var(--station-font); letter-spacing:.06em;
                    text-transform:uppercase;
                }
                .station-onair-footer {
                    margin-top:auto; padding-top:12px; border-top:1px dashed var(--station-line);
                }
                .station-onair-foot {
                    margin:0 0 10px;
                    color:#77786f; font:9px/1.5 var(--station-font);
                    letter-spacing:.12em; text-transform:uppercase;
                }
                .station-onair-actions {
                    display:grid; grid-template-columns:repeat(3,minmax(0,1fr)); gap:6px;
                }
                .station-action {
                    display:flex; flex-direction:column; align-items:center; gap:4px;
                    min-width:0; padding:8px 4px; border:1px solid #55564f;
                    border-radius:0; color:var(--station-ink); background:#ffffff05;
                    font:800 9px/1 var(--station-font); letter-spacing:.1em;
                    text-transform:uppercase; cursor:pointer;
                }
                .station-action:hover,
                .station-action[aria-pressed="true"] {
                    border-color:var(--station-accent); color:var(--station-accent);
                    background:#ffffff0b;
                }
                .station-action:disabled { opacity:.45; cursor:not-allowed; }
                .station-action-icon { font-size:17px; line-height:1; }
                @media (max-width:1100px) {
                    :host([data-theme="riot-static"]) #station-onair { width:220px; }
                    :host([data-theme="riot-static"]) #library-panel,
                    :host([data-theme="riot-static"]) #library-panel.open { width:195px; }
                    :host([data-theme="riot-static"]) #station-center-header {
                        right:220px; left:195px; padding-inline:18px;
                        grid-template-columns:minmax(0,1fr) minmax(170px,220px) auto;
                    }
                    :host([data-theme="riot-static"]) #station-masthead {
                        grid-template-columns:minmax(220px,1fr) auto minmax(170px,1fr);
                        gap:10px; padding:0 14px;
                    }
                }
                @media (max-width:900px) {
                    :host([data-theme="riot-static"]) #station-onair { display:none; }
                    :host([data-theme="riot-static"]) #station-center-header {
                        right:0; grid-template-columns:minmax(0,1fr) minmax(170px,220px) auto;
                    }
                    :host([data-theme="riot-static"]) .station-center-title { font-size:29px; }
                    :host([data-theme="riot-static"]) #station-masthead {
                        grid-template-columns:minmax(220px,1fr) auto minmax(170px,1fr);
                    }
                }
                @media (max-width:720px) {
                    :host([data-theme="riot-static"]) #station-center-header {
                        left:0; gap:10px; padding-inline:12px;
                        grid-template-columns:minmax(0,auto) minmax(0,1fr);
                    }
                    :host([data-theme="riot-static"]) .station-center-title { font-size:25px; }
                    :host([data-theme="riot-static"]) .station-issue-stamp { display:none; }
                    :host([data-theme="riot-static"]) #station-search-form { min-width:0; }
                    :host([data-theme="riot-static"]) #station-search-form button { padding-inline:8px; }
                    :host([data-theme="riot-static"]) .station-brand-note { display:none; }
                    :host([data-theme="riot-static"]) .station-frequency { display:none; }
                    :host([data-theme="riot-static"]) #library-launcher {
                        display:flex!important; top:88px; left:12px;
                    }
                    :host([data-theme="riot-static"]) #library-panel,
                    :host([data-theme="riot-static"]) #library-panel.open {
                        inset:82px auto var(--station-player-height,76px) 0;
                        width:min(320px,calc(100vw - 24px));
                        transform:translateX(-105%);
                    }
                    :host([data-theme="riot-static"]) #library-panel.open {
                        transform:translateX(0);
                    }
                }
                #library-launcher {
                    position:fixed; top:16px; left:20px; z-index:3;
                    display:flex; align-items:center; gap:9px; padding:10px 14px;
                    border:1px solid #ffffff20; border-radius:999px; color:#fff;
                    background:#17171be8; box-shadow:0 8px 26px #0005;
                    cursor:pointer; pointer-events:auto; backdrop-filter:blur(14px);
                    opacity:1; transform:translateY(0);
                    transition:opacity 180ms ease,transform 180ms ease;
                }
                #library-launcher:hover { border-color:var(--accent); }
                #library-launcher.hidden {
                    opacity:0; transform:translateY(-6px); pointer-events:none;
                }
                #library-mark { color:var(--accent); font-size:17px; line-height:1; }
                #library-panel {
                    position:fixed; inset:0 auto 0 0; z-index:2;
                    display:flex; flex-direction:column; gap:18px;
                    width:min(320px,calc(100vw - 24px)); padding:24px 16px;
                    color:#f5f5f7; background:var(--theme-surface);
                    border-right:1px solid #ffffff14; box-shadow:20px 0 60px #0006;
                    transform:translateX(-105%); transition:transform 220ms ease;
                    pointer-events:auto;
                }
                #library-panel.open { transform:translateX(0); }
                .library-header { display:flex; align-items:center; justify-content:space-between; }
                .library-header h2 { margin:0; font-size:21px; letter-spacing:-.03em; }
                .library-actions { display:flex; gap:7px; }
                .library-action {
                    width:34px; height:34px; border:1px solid #ffffff1c;
                    border-radius:50%; color:#ddd; background:#ffffff0c;
                    cursor:pointer; font-size:17px;
                }
                .library-action:hover { color:#fff; border-color:var(--accent); }
                .library-action:disabled { opacity:.55; cursor:default; }
                #library-refresh.refreshing { animation:library-spin 800ms linear infinite; }
                @keyframes library-spin { to { transform:rotate(360deg); } }
                #library-search {
                    width:100%; padding:10px 12px; border:1px solid #ffffff18;
                    border-radius:10px; outline:none; color:#f5f5f7;
                    background:#ffffff0b; font-size:13px;
                }
                #library-search:focus { border-color:var(--accent); }
                #library-status { min-height:16px; margin:-9px 2px -8px; color:#96969f; font-size:11px; }
                #playlist-items { overflow-y:auto; flex:1; min-height:0; }
                .library-group { margin:4px 0 16px; }
                .library-group-title {
                    margin:0 0 8px; color:#8d8d96; font-size:10px;
                    font-weight:700; letter-spacing:.13em; text-transform:uppercase;
                    padding:0; border:0; background:none; cursor:pointer; text-align:left;
                }
                .library-item {
                    display:flex; align-items:center; gap:11px; width:100%;
                    padding:8px; border:0; border-radius:9px; color:#e7e7ea;
                    background:transparent; text-align:left; cursor:pointer;
                }
                .library-item:hover { background:#ffffff10; color:#fff; }
                .library-item-row {
                    display:flex; align-items:center; gap:5px; border-radius:9px;
                }
                .library-item-row:hover { background:#ffffff08; }
                .library-item-row .library-item { flex:1; min-width:0; }
                .library-pin {
                    width:28px; height:28px; flex:none; padding:0;
                    border:0; border-radius:50%; color:#85858e;
                    background:transparent; cursor:pointer; font-size:14px;
                }
                .library-pin:hover { color:#fff; background:#ffffff10; }
                .library-pin.pinned { color:var(--accent); }
                .library-pin::before {
                    content:""; display:block; width:17px; height:17px; margin:auto; background:currentColor;
                    mask:url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='black' stroke-width='1.8' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='m14 4 6 6-3 1-3 3 1 3-2 2-4-4-5 5 5-5-4-4 2-2 3 1 3-3z'/%3E%3C/svg%3E") center/contain no-repeat;
                }
                .library-pin.pinned::before {
                    mask-image:url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'%3E%3Cpath d='m14 3 7 7-3.5 1.3-2.8 2.8 1.1 3.2-2.8 2.8-4-4-4.8 4.8-1.4-1.4L7.6 15l-4-4 2.8-2.8 3.2 1.1 2.8-2.8z'/%3E%3C/svg%3E");
                }
                .library-item img, .library-art-placeholder {
                    width:42px; height:42px; flex:none; border-radius:6px;
                    object-fit:cover; background:#ffffff12;
                }
                .library-art-placeholder { display:grid; place-items:center; color:#999; font-size:17px; }
                .library-item-title {
                    overflow:hidden; display:-webkit-box; -webkit-box-orient:vertical;
                    -webkit-line-clamp:2; font-size:12px; font-weight:600; line-height:1.35;
                }
                .library-empty { padding:18px 8px; color:#96969f; font-size:12px; line-height:1.55; }
                .station-sidebar-foot {
                    display:none; margin-top:auto; padding-top:12px;
                    border-top:1px dashed var(--station-line); color:#77786f;
                    font:9px/1.5 var(--station-font); letter-spacing:.1em;
                    text-transform:uppercase;
                }
                :host([data-theme="riot-static"]) .station-sidebar-foot { display:block; }
                :host([data-theme="riot-static"]) #library-panel,
                :host([data-theme="riot-static"]) #station-masthead,
                :host([data-theme="riot-static"]) #station-center-header,
                :host([data-theme="riot-static"]) #station-onair {
                    background-image:
                        linear-gradient(125deg,#dfd2ac20,transparent 38%,#ffffff0d 72%,#0000001c),
                        var(--rustcloud-paper-texture);
                    background-size:100% 100%,320px 320px;
                    background-blend-mode:soft-light,soft-light;
                }
                :host([data-theme="riot-static"]) {
                    --station-ink:#f0f0f2; --station-muted:#92939d;
                    --station-line:#292a30;
                    --station-font:"Segoe UI",system-ui,sans-serif;
                }
                :host([data-theme="riot-static"]) #station-masthead,
                :host([data-theme="riot-static"]) #station-onair { display:none; }
                :host([data-theme="riot-static"]) #library-panel,
                :host([data-theme="riot-static"]) #library-panel.open {
                    inset:0 auto var(--station-player-height,76px) 0;
                    width:215px; gap:12px; padding:24px 13px 15px;
                    border-right:1px solid #22232a; background:#111116;
                    background-image:none; box-shadow:none;
                }
                :host([data-theme="riot-static"]) .library-header {
                    padding:0 10px 15px; border:0;
                }
                :host([data-theme="riot-static"]) .library-header h2 {
                    font:700 17px/1 var(--station-font); letter-spacing:.25em;
                    text-transform:uppercase;
                }
                :host([data-theme="riot-static"]) .library-header .eyebrow { display:none; }
                :host([data-theme="riot-static"]) #library-refresh {
                    border:0; border-radius:6px; color:#a6a7af;
                }
                :host([data-theme="riot-static"]) #station-nav { gap:3px; }
                :host([data-theme="riot-static"]) .station-nav-link {
                    justify-content:flex-start; gap:11px; padding:10px 12px;
                    border:0; border-radius:6px; color:#a6a7af;
                    font:600 13px/1.2 var(--station-font); letter-spacing:0;
                    text-transform:none; background:transparent; width:100%; text-align:left;
                }
                :host([data-theme="riot-static"]) .station-nav-link:hover {
                    color:#fff; background:#202127;
                }
                :host([data-theme="riot-static"]) .station-nav-link[aria-current="page"] {
                    color:#f7f7f7;
                    background:linear-gradient(90deg,color-mix(in srgb,var(--accent) 14%,transparent),color-mix(in srgb,var(--accent) 4%,transparent));
                    box-shadow:inset 2px 0 var(--accent);
                }
                :host([data-theme="riot-static"]) .station-nav-link[aria-current="page"] .station-nav-count {
                    color:var(--accent);
                }
                :host([data-theme="riot-static"]) .station-nav-count {
                    order:-1; width:17px; color:inherit; font-size:16px; text-align:center;
                }
                .station-nav-count svg { display:block; width:17px; height:17px; fill:none; stroke:currentColor; stroke-width:1.6; stroke-linecap:round; stroke-linejoin:round; }
                :host([data-theme="riot-static"]) #library-search {
                    padding:9px 10px; border:1px solid #303138; border-radius:6px;
                    background:#191a20; font:12px var(--station-font);
                }
                :host([data-theme="riot-static"]) .library-group-title {
                    color:#92939d; font:700 10px/1 var(--station-font); letter-spacing:.1em;
                }
                :host([data-theme="riot-static"]) .library-item-row {
                    border:0; border-radius:6px; background:transparent;
                }
                :host([data-theme="riot-static"]) .library-item,
                :host([data-theme="riot-static"]) .library-item-title {
                    color:#d5d5da; font:600 12px/1.3 var(--station-font); text-transform:none;
                }
                :host([data-theme="riot-static"]) .library-item img,
                :host([data-theme="riot-static"]) .library-art-placeholder {
                    width:32px; height:32px; border:0; border-radius:4px;
                }
                :host([data-theme="riot-static"]) .library-pin { border-radius:50%; }
                :host([data-theme="riot-static"]) .station-sidebar-foot {
                    display:block; padding:10px 0 0; border-top:1px solid #292a30;
                }
                #station-settings {
                    width:100%; padding:10px 12px; border:0; border-radius:6px;
                    color:#a6a7af; background:transparent; text-align:left;
                    font:600 12px/1.2 var(--station-font); cursor:pointer;
                }
                #station-settings:hover { color:#fff; background:#202127; }
                :host([data-theme="riot-static"]) #station-center-header {
                    top:0; right:0; left:215px; height:65px; padding:0 32px;
                    grid-template-columns:1fr minmax(180px,340px) 1fr;
                    gap:20px; border-bottom:1px solid #1d1e24;
                    background:#0e0f14; background-image:none;
                }
                :host([data-theme="riot-static"]) .station-center-heading {
                    color:#85858f; font:12px var(--station-font);
                }
                :host([data-theme="riot-static"]) .station-center-heading .eyebrow,
                :host([data-theme="riot-static"]) .station-issue-stamp { display:none; }
                :host([data-theme="riot-static"]) .station-center-title {
                    font:400 12px/1.2 var(--station-font); color:#85858f;
                    letter-spacing:0; text-transform:none; white-space:nowrap;
                }
                :host([data-theme="riot-static"]) #station-search-form {
                    width:100%; min-width:0; height:36px;
                    border:1px solid #292a30; border-radius:7px; background:#191a20;
                }
                :host([data-theme="riot-static"]) #station-search-form:focus-within {
                    border-color:color-mix(in srgb,var(--accent) 75%,#292a30);
                    box-shadow:0 0 0 3px color-mix(in srgb,var(--accent) 11%,transparent);
                }
                :host([data-theme="riot-static"]) #station-search {
                    padding:0 12px; font:12px var(--station-font); letter-spacing:0;
                }
                :host([data-theme="riot-static"]) #station-search-form button {
                    padding:0 12px; border-left:1px solid #303138;
                    font:600 11px var(--station-font); letter-spacing:0; text-transform:none;
                }
                #library-compact { border:0; background:none; color:#a6a7af; font-size:18px; cursor:pointer; }
                @media (min-width:721px) {
                    :host([data-theme="riot-static"][data-library-compact="true"]) #library-panel,
                    :host([data-theme="riot-static"][data-library-compact="true"]) #library-panel.open {
                        width:68px; padding-inline:8px;
                    }
                    :host([data-theme="riot-static"][data-library-compact="true"]) .library-header {
                        justify-content:center; padding:0 0 15px;
                    }
                    :host([data-theme="riot-static"][data-library-compact="true"]) .library-header > div:first-child,
                    :host([data-theme="riot-static"][data-library-compact="true"]) #library-refresh,
                    :host([data-theme="riot-static"][data-library-compact="true"]) .station-nav-label,
                    :host([data-theme="riot-static"][data-library-compact="true"]) #library-search,
                    :host([data-theme="riot-static"][data-library-compact="true"]) #library-status,
                    :host([data-theme="riot-static"][data-library-compact="true"]) #playlist-items,
                    :host([data-theme="riot-static"][data-library-compact="true"]) #station-settings-label {
                        display:none;
                    }
                    :host([data-theme="riot-static"][data-library-compact="true"]) .station-nav-link,
                    :host([data-theme="riot-static"][data-library-compact="true"]) #station-settings {
                        justify-content:center; text-align:center; padding-inline:0;
                    }
                    :host([data-theme="riot-static"][data-library-compact="true"]) #station-center-header { left:68px; }
                }
                @media (max-width:720px) {
                    #library-compact { display:none; }
                    :host([data-theme="riot-static"]) #station-center-header {
                        left:0; padding:0 16px 0 100px; grid-template-columns:minmax(0,1fr);
                    }
                    :host([data-theme="riot-static"]) .station-center-heading { display:none; }
                    :host([data-theme="riot-static"]) #library-launcher {
                        display:flex!important; top:15px; left:12px; padding:8px 10px;
                        border-radius:6px; background:#191a20; box-shadow:none;
                    }
                    :host([data-theme="riot-static"]) #library-panel,
                    :host([data-theme="riot-static"]) #library-panel.open {
                        inset:0 auto var(--station-player-height,76px) 0;
                        width:min(320px,calc(100vw - 24px)); transform:translateX(-105%);
                        z-index:3; box-shadow:20px 0 60px #0006;
                    }
                    :host([data-theme="riot-static"]) #library-panel.open { transform:translateX(0); }
                    :host([data-theme="riot-static"]) #library-close { display:block; }
                }
                :host([data-theme="riot-static"]) #library-panel,
                :host([data-theme="riot-static"]) #library-panel.open {
                    background:linear-gradient(135deg,#211a2d9c,#0d0e18a8);
                    border-right-color:#ffffff20;
                    backdrop-filter:blur(8px) saturate(1.12);
                    box-shadow:inset -1px 0 #ffffff0a;
                }
                :host([data-theme="riot-static"]) #station-center-header {
                    background:#0e0e16b8; border-bottom-color:#ffffff0d;
                }
                :host([data-theme="riot-static"]) #panel {
                    background:#15131deF; border-left:1px solid #ffffff20;
                    backdrop-filter:blur(16px); z-index:5;
                }
                :host([data-theme="riot-static"]) .card {
                    border-radius:8px; box-shadow:none;
                }
                :host([data-theme="riot-static"]) #panel h1 {
                    font-weight:700; letter-spacing:-.03em; text-transform:none; text-shadow:none;
                }
                :host([data-theme="riot-static"]) #panel .section-label {
                    color:#aaa1b1; letter-spacing:.12em;
                }
                @media (max-width:720px) {
                    :host([data-theme="riot-static"]) #library-launcher { display:none!important; }
                    :host([data-theme="riot-static"]) #library-panel,
                    :host([data-theme="riot-static"]) #library-panel.open {
                        width:68px; padding:20px 6px; transform:none;
                        box-shadow:inset -1px 0 #ffffff0a;
                    }
                    :host([data-theme="riot-static"]) .library-header {
                        justify-content:center; padding:0 0 15px;
                    }
                    :host([data-theme="riot-static"]) .library-header > div:first-child {
                        font-size:0;
                    }
                    :host([data-theme="riot-static"]) .library-header h2 {
                        font-size:0;
                    }
                    :host([data-theme="riot-static"]) .library-header h2::before {
                        content:"☾"; font-size:20px; color:var(--accent);
                    }
                    :host([data-theme="riot-static"]) #library-refresh,
                    :host([data-theme="riot-static"]) #library-close,
                    :host([data-theme="riot-static"]) .station-nav-label,
                    :host([data-theme="riot-static"]) #library-search,
                    :host([data-theme="riot-static"]) #library-status,
                    :host([data-theme="riot-static"]) #playlist-items,
                    :host([data-theme="riot-static"]) #station-settings-label { display:none; }
                    :host([data-theme="riot-static"]) .station-nav-link,
                    :host([data-theme="riot-static"]) #station-settings {
                        justify-content:center; text-align:center; padding-inline:0;
                    }
                    :host([data-theme="riot-static"]) #station-center-header {
                        left:68px; padding:0 16px;
                    }
                }
                @media (prefers-reduced-motion:reduce) {
                    :host([data-theme="riot-static"]) #panel,
                    :host([data-theme="riot-static"]) #library-panel { transition:none; }
                }
            </style>
            <header id="station-masthead">
                <div class="station-brand">
                    <div class="station-brand-name">zodiac</div>
                    <div class="station-brand-note">Independent signal<br>Sound archive · 07</div>
                </div>
                <div class="station-frequency"><strong>Transmission 89.4</strong>Underground rotation · Vol. 07</div>
                <div class="station-transmission"><span class="station-live-dot"></span>Now transmitting <span>FM—07</span></div>
            </header>
            <header id="station-center-header">
                <div class="station-center-heading">
                    <p class="eyebrow">02 / Listening room</p>
                </div>
                <form id="station-search-form" action="https://soundcloud.com/search" method="get">
                    <input id="station-search" name="q" type="search" placeholder="Search SoundCloud" aria-label="Search SoundCloud">
                    <button type="submit">Search</button>
                </form>
                <div class="station-issue-stamp">Issue<br>07 · 2026</div>
            </header>
            <button id="library-launcher" aria-expanded="false" aria-controls="library-panel">
                <span id="library-mark" aria-hidden="true">♫</span><span>Library</span>
            </button>
            <aside id="library-panel" aria-label="Playlist library">
                <div class="library-header">
                    <div><p class="eyebrow">Collection</p><h2>zodiac</h2></div>
                    <div class="library-actions">
                        <button id="library-compact" type="button" aria-label="Collapse sidebar" aria-expanded="true">‹</button>
                        <button class="library-action" id="library-refresh" aria-label="Refresh playlists" title="Refresh">↻</button>
                        <button class="library-action" id="library-close" aria-label="Close library">×</button>
                    </div>
                </div>
                <nav id="station-nav" aria-label="Station navigation">
                    <a class="station-nav-link" data-station-route="/you/stream" href="https://soundcloud.com/you/stream" aria-label="Following">
                        <span class="station-nav-label">Following</span> <span class="station-nav-count" aria-hidden="true"><svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="9"/><path d="m15.5 8.5-2 5-5 2 2-5z"/></svg></span>
                    </a>
                    <a class="station-nav-link" data-station-route="/discover" href="https://soundcloud.com/discover" aria-label="Home">
                        <span class="station-nav-label">Home</span> <span class="station-nav-count" aria-hidden="true"><svg viewBox="0 0 24 24"><path d="M3 10.5 12 3l9 7.5v9h-6v-6H9v6H3z"/></svg></span>
                    </a>
                    <a class="station-nav-link" data-station-route="/you/likes" href="https://soundcloud.com/you/likes" aria-label="Liked tracks">
                        <span class="station-nav-label">Liked tracks</span> <span class="station-nav-count" aria-hidden="true"><svg viewBox="0 0 24 24"><path d="M20 5.5a5 5 0 0 0-7 0l-1 1-1-1a5 5 0 0 0-7 7L12 20l8-7.5a5 5 0 0 0 0-7z"/></svg></span>
                    </a>
                    <button class="station-nav-link" id="station-local-files" type="button" aria-label="Your library">
                        <span class="station-nav-label">Your library</span> <span class="station-nav-count" aria-hidden="true"><svg viewBox="0 0 24 24"><path d="M4 5v14M8 5v14M12 5l3 14M19 5v14"/></svg></span>
                    </button>
                </nav>
                <input id="library-search" type="search" maxlength="512" placeholder="Find a playlist" aria-label="Search playlists">
                <p id="library-status" role="status" aria-live="polite"></p>
                <div id="playlist-items"><div class="library-empty">Press refresh to load your playlists.</div></div>
                <div class="station-sidebar-foot"><button id="station-settings" type="button" aria-label="Settings">⚙ <span id="station-settings-label">&nbsp; Settings</span></button></div>
            </aside>
            <aside id="station-onair" aria-label="Currently playing">
                <div class="station-onair-heading">On air <span id="station-play-state">● standby</span></div>
                <div id="station-art-placeholder" class="station-art-placeholder" aria-hidden="true"><span>LIVE CUT</span></div>
                <img id="station-artwork" alt="Current track artwork" hidden>
                <div>
                    <p class="station-onair-label">03 / Current record</p>
                    <h2 id="station-track-title">Nothing on air yet</h2>
                </div>
                <p id="station-track-artist">Choose a record to start listening</p>
                <div class="station-onair-footer">
                    <p class="station-onair-foot">Live player stays active below</p>
                    <div class="station-onair-actions" aria-label="Track actions">
                        <button class="station-action" id="station-action-like" type="button" aria-label="Like track" title="Like track">
                            <span class="station-action-icon" aria-hidden="true">♡</span><span>Like</span>
                        </button>
                        <button class="station-action" id="station-action-follow" type="button" aria-label="Follow artist" title="Follow artist">
                            <span class="station-action-icon" aria-hidden="true">＋</span><span>Follow</span>
                        </button>
                        <button class="station-action" id="station-action-queue" type="button" aria-label="Open queue" title="Open queue">
                            <span class="station-action-icon" aria-hidden="true">☷</span><span>Queue</span>
                        </button>
                    </div>
                </div>
            </aside>
            <div id="scrim"></div>
            <aside id="panel" role="dialog" aria-modal="true" aria-label="zodiac settings">
                <div class="topline">
                    <div><p class="eyebrow">Personalize</p><h1>Settings</h1></div>
                    <button id="close" aria-label="Close settings">×</button>
                </div>
                <p class="intro">Make zodiac feel like yours. Your choices are saved on this device.</p>
                <p class="section-label">Protection</p>
                <div class="card row">
                    <div>
                        <div class="title">Ad blocking</div>
                        <div class="description">Blocks new requests matched by your filter lists.</div>
                        <div id="blocked-count" class="description" role="status" aria-live="polite">
                            0 ad requests blocked this session
                        </div>
                    </div>
                    <label class="switch" aria-label="Enable ad blocking">
                        <input id="adblock" type="checkbox">
                        <span class="track"></span>
                    </label>
                </div>
                <p class="section-label">Appearance</p>
                <div class="card">
                    <div class="title" style="margin-bottom:6px">Riot Static</div>
                    <div class="description" style="margin-bottom:16px">Default theme</div>
                    <div class="title" style="margin-bottom:14px">Accent color</div>
                    <div class="palette" role="group" aria-label="Accent color">
                        <button class="swatch" data-color="#ff3155" aria-label="Signal red"></button>
                        <button class="swatch" data-color="#f2f2f2" aria-label="Mono white"></button>
                        <button class="swatch" data-color="#ff5500" aria-label="SoundCloud orange"></button>
                        <button class="swatch" data-color="#a78bfa" aria-label="Violet"></button>
                        <button class="swatch" data-color="#38bdf8" aria-label="Sky blue"></button>
                        <button class="swatch" data-color="#34d399" aria-label="Mint green"></button>
                        <button class="swatch" data-color="#fb7185" aria-label="Rose"></button>
                        <input id="custom-color" type="color" aria-label="Choose a custom accent color">
                    </div>
                </div>
                <p class="section-label">Ambience</p>
                <div class="card">
                    <label class="title" for="galaxy-intensity">Galaxy intensity <output id="galaxy-intensity-value"></output></label>
                    <div class="description">Adjust the brightness of the galaxy background.</div>
                    <input id="galaxy-intensity" type="range" min="0" max="100" step="1" style="width:100%;margin-top:14px;accent-color:var(--accent)">
                </div>
                <div class="card row">
                    <div>
                        <div class="title">Galaxy motion</div>
                        <div class="description">Animate the galaxy background. Windows reduced-motion settings take priority.</div>
                    </div>
                    <label class="switch" aria-label="Enable galaxy motion">
                        <input id="galaxy-motion" type="checkbox">
                        <span class="track"></span>
                    </label>
                </div>
                <div class="card row">
                    <div>
                        <div class="title">Cover art glow</div>
                        <div class="description">Add a soft, color-shifting glow from the current track artwork.</div>
                    </div>
                    <label class="switch" aria-label="Enable cover art glow">
                        <input id="cover-glow" type="checkbox">
                        <span class="track"></span>
                    </label>
                </div>
                <p class="section-label">Playback</p>
                <div class="card row">
                    <div>
                        <div class="title">Full-playlist shuffle</div>
                        <div class="description">Load the rest of a playlist before shuffling. Large playlists may take a little while.</div>
                    </div>
                    <label class="switch" aria-label="Enable full-playlist shuffle">
                        <input id="full-playlist-shuffle" type="checkbox">
                        <span class="track"></span>
                    </label>
                </div>
                <p class="section-label">Discord</p>
                <div class="card row">
                    <div>
                        <div class="title">Rich Presence</div>
                        <div class="description">Show the current track, artist, cover art, and playback progress in Discord. Discord must be running.</div>
                    </div>
                    <label class="switch" aria-label="Enable Discord Rich Presence">
                        <input id="discord-rich-presence" type="checkbox">
                        <span class="track"></span>
                    </label>
                </div>
                <p class="footer">Press F1 to toggle settings · Esc to close</p>
            </aside>
            <div id="cover-art-glow-a" aria-hidden="true"></div>
            <div id="cover-art-glow-b" aria-hidden="true"></div>
            <div id="shuffle-status" role="status" aria-live="polite"></div>
        `;

        document.documentElement.appendChild(host);
        let lastSoundCloudRoute = window.location.href;
        let routeGeneration = 0;
        let pendingRouteObserver = null;
        let pendingRouteTimer = null;
        const clearPendingRouteTransition = () => {
            if (pendingRouteObserver) pendingRouteObserver.disconnect();
            if (pendingRouteTimer !== null) clearTimeout(pendingRouteTimer);
            pendingRouteObserver = null;
            pendingRouteTimer = null;
        };
        const transitionToRoute = route => {
            if (route === lastSoundCloudRoute) return;
            lastSoundCloudRoute = route;
            const generation = ++routeGeneration;
            updateStationNavigation();
            clearPendingRouteTransition();
            if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return;
            const container = document.querySelector('.l-container.l-content');
            const previousMain = container?.querySelector('.l-main');
            if (!container || !previousMain) return;
            const previousPage = previousMain.firstElementChild;
            pendingRouteObserver = new MutationObserver(() => {
                const main = container.querySelector('.l-main');
                if (!main?.firstElementChild ||
                    (main === previousMain && main.firstElementChild === previousPage)) return;
                clearPendingRouteTransition();
                requestAnimationFrame(() => {
                    if (generation === routeGeneration && main.isConnected) {
                        window.__zcloudAnimatePage(main);
                    }
                });
            });
            pendingRouteObserver.observe(container, { childList:true, subtree:true });
            pendingRouteTimer = setTimeout(clearPendingRouteTransition, 2000);
        };
        const originalPushState = window.history.pushState;
        const originalReplaceState = window.history.replaceState;
        window.history.pushState = function(...args) {
            const result = originalPushState.apply(this, args);
            transitionToRoute(window.location.href);
            return result;
        };
        window.history.replaceState = function(...args) {
            const result = originalReplaceState.apply(this, args);
            transitionToRoute(window.location.href);
            return result;
        };
        window.addEventListener('popstate', () => transitionToRoute(window.location.href));
        window.addEventListener('hashchange', () => transitionToRoute(window.location.href));
        window.__RUSTCLOUD_RENDER_BLOCKED_COUNT__ = () => {
            const display = root.getElementById('blocked-count');
            const count = Number(window.__RUSTCLOUD_BLOCKED_COUNT__) || 0;
            display.textContent = `${count} ad request${count === 1 ? '' : 's'} blocked this session`;
        };
        window.__RUSTCLOUD_RENDER_BLOCKED_COUNT__();
        const libraryLauncher = root.getElementById('library-launcher');
        const libraryPanel = root.getElementById('library-panel');
        const libraryClose = root.getElementById('library-close');
        const libraryRefresh = root.getElementById('library-refresh');
        const librarySearch = root.getElementById('library-search');
        const stationSearch = root.getElementById('station-search');
        for (const input of [stationSearch, librarySearch]) {
            for (const type of ['keydown', 'keypress', 'keyup']) {
                input.addEventListener(type, event => event.stopPropagation());
            }
        }
        const libraryStatus = root.getElementById('library-status');
        const playlistItemsElement = root.getElementById('playlist-items');
        const stationNavLinks = [...root.querySelectorAll('.station-nav-link[data-station-route]')];
        const stationPlayState = root.getElementById('station-play-state');
        const stationArtwork = root.getElementById('station-artwork');
        const stationArtPlaceholder = root.getElementById('station-art-placeholder');
        const stationTrackTitle = root.getElementById('station-track-title');
        const stationTrackArtist = root.getElementById('station-track-artist');
        const stationActionButtons = {
            like: root.getElementById('station-action-like'),
            follow: root.getElementById('station-action-follow'),
            queue: root.getElementById('station-action-queue')
        };
        const panel = root.getElementById('panel');
        const scrim = root.getElementById('scrim');
        const adblock = root.getElementById('adblock');
        const coverGlow = root.getElementById('cover-glow');
        const galaxyMotion = root.getElementById('galaxy-motion');
        const galaxyIntensity = root.getElementById('galaxy-intensity');
        const galaxyIntensityValue = root.getElementById('galaxy-intensity-value');
        const fullPlaylistShuffle = root.getElementById('full-playlist-shuffle');
        const discordRichPresence = root.getElementById('discord-rich-presence');
        const shuffleStatus = root.getElementById('shuffle-status');
        const artGlowLayers = [
            root.getElementById('cover-art-glow-a'),
            root.getElementById('cover-art-glow-b')
        ];
        const colorPicker = root.getElementById('custom-color');
        const swatches = [...root.querySelectorAll('.swatch')];
        const edgeFilters = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
        edgeFilters.setAttribute('aria-hidden', 'true');
        edgeFilters.style.cssText =
            'position:fixed;width:0;height:0;overflow:hidden;pointer-events:none;';
        edgeFilters.innerHTML = `
            <defs>
                <filter id="rustcloud-zine-edge-warp" x="-8%" y="-15%" width="116%" height="130%">
                    <feTurbulence type="fractalNoise" baseFrequency=".035 .24"
                        numOctaves="2" seed="7" result="edge-noise"/>
                    <feDisplacementMap in="SourceGraphic" in2="edge-noise"
                        scale="7" xChannelSelector="R" yChannelSelector="G"/>
                </filter>
            </defs>
        `;
        (document.body || document.documentElement).appendChild(edgeFilters);
        const themeStyle = document.createElement('style');
        themeStyle.id = 'rustcloud-theme-styles';
        themeStyle.textContent = `
            :root[data-rustcloud-theme="riot-static"] {
                --rustcloud-accent:var(--rustcloud-custom-accent,#ff5500);
                --rustcloud-accent-deep:color-mix(in srgb,var(--rustcloud-accent) 60%,#111111);
                --rustcloud-glow:color-mix(in srgb,var(--rustcloud-accent) 42%,transparent);
                --rustcloud-glow-soft:color-mix(in srgb,var(--rustcloud-accent) 16%,transparent);
                --rustcloud-glow-faint:color-mix(in srgb,var(--rustcloud-accent) 8%,transparent);
                --rustcloud-paper-texture:url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 320 320'%3E%3Cfilter id='grain'%3E%3CfeTurbulence type='fractalNoise' baseFrequency='.72' numOctaves='3' seed='11' stitchTiles='stitch' result='n'/%3E%3CfeColorMatrix in='n' type='saturate' values='0'/%3E%3C/filter%3E%3Crect width='100%25' height='100%25' filter='url(%23grain)' opacity='.14'/%3E%3Cdefs%3E%3CradialGradient id='stain'%3E%3Cstop stop-color='%23b5ad99' stop-opacity='.08'/%3E%3Cstop offset='1' stop-color='%23b5ad99' stop-opacity='0'/%3E%3C/radialGradient%3E%3C/defs%3E%3Cellipse cx='67' cy='88' rx='78' ry='35' fill='url(%23stain)'/%3E%3Cellipse cx='247' cy='224' rx='68' ry='30' fill='url(%23stain)'/%3E%3Cpath d='M10,35L57,29M149,46L186,40M22,126L75,117M195,131L239,122M16,212L61,203M175,196L215,205M62,8L65,36M294,143L289,181' fill='none' stroke='%238b8576' stroke-opacity='.1' stroke-width='1'/%3E%3Cpath d='M4,74L34,81M226,177L271,170M183,294L220,302' fill='none' stroke='%23000000' stroke-opacity='.16' stroke-width='1'/%3E%3Cg fill='%23c0b9a7' opacity='.08'%3E%3Ccircle cx='29' cy='175' r='1'/%3E%3Ccircle cx='91' cy='54' r='1.3'/%3E%3Ccircle cx='172' cy='157' r='1'/%3E%3Ccircle cx='281' cy='59' r='1.4'/%3E%3Ccircle cx='230' cy='277' r='1'/%3E%3C/g%3E%3C/svg%3E");
                --rustcloud-player:#101010f2; --rustcloud-page:#050505;
                --rustcloud-surface:#111111; --rustcloud-text:#f2f2f2;
                --rustcloud-muted:#a3a3a3; --rustcloud-edge:#363636;
                --rustcloud-font:"Bahnschrift SemiCondensed","Arial Narrow","Segoe UI",sans-serif;
            }
            html[data-rustcloud-theme], body {
                background-color:var(--rustcloud-page)!important;
                color:var(--rustcloud-text)!important;
            }
            html[data-rustcloud-theme] {
                scrollbar-width:none;
            }
            html[data-rustcloud-theme]::-webkit-scrollbar { display:none; }
            html[data-rustcloud-theme] *::-webkit-scrollbar {
                width:12px; height:12px;
            }
            html[data-rustcloud-theme] *::-webkit-scrollbar-track {
                background:var(--rustcloud-page);
            }
            html[data-rustcloud-theme] *::-webkit-scrollbar-thumb {
                border:3px solid var(--rustcloud-page); border-radius:999px;
                background:var(--rustcloud-edge);
            }
            html[data-rustcloud-theme] *::-webkit-scrollbar-thumb:hover {
                background:var(--rustcloud-accent);
            }
            body {
                background-image:
                    radial-gradient(ellipse at 12% 8%,var(--rustcloud-glow-soft),transparent 43%),
                    radial-gradient(ellipse at 88% 48%,var(--rustcloud-glow-faint),transparent 39%)!important;
                background-attachment:fixed!important;
                font-family:var(--rustcloud-font)!important;
            }
            :root[data-rustcloud-theme="riot-static"] body {
                box-sizing:border-box!important;
                padding:164px 292px var(--station-player-height,76px) 236px!important;
            }
            @media (min-width:721px) {
                :root[data-rustcloud-theme="riot-static"][data-sidebar-compact="true"] body {
                    padding-left:68px!important;
                }
            }
            :root[data-rustcloud-theme="riot-static"] body .header,
            :root[data-rustcloud-theme="riot-static"] body .header__inner,
            :root[data-rustcloud-theme="riot-static"] body .l-header {
                display:none!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .l-container,
            :root[data-rustcloud-theme="riot-static"] body #content {
                width:100%!important;
                max-width:none!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls {
                position:fixed!important;
                right:0!important;
                bottom:0!important;
                left:0!important;
                z-index:2147483000!important;
                border-top:2px solid #e8e5dc!important;
                box-shadow:0 -8px 26px #0008!important;
            }
            @media (max-width:1100px) {
                :root[data-rustcloud-theme="riot-static"] body {
                    padding-right:236px!important;
                    padding-left:211px!important;
                }
            }
            @media (max-width:900px) {
                :root[data-rustcloud-theme="riot-static"] body {
                    padding-right:0!important;
                }
            }
            @media (max-width:720px) {
                :root[data-rustcloud-theme="riot-static"] body {
                    padding-left:0!important;
                }
            }
            @keyframes rustcloud-static-glitch {
                0%,91%,93%,100% { text-shadow:none; transform:translateX(0); }
                91.4% { text-shadow:-2px 0 #fff,2px 0 #777; transform:translateX(1px); }
                92% { text-shadow:1px 0 #fff,-1px 0 #555; transform:translateX(-1px); }
            }
            :root[data-rustcloud-theme="riot-static"] body {
                background-image:
                    url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 128 128'%3E%3Cfilter id='n'%3E%3CfeTurbulence type='fractalNoise' baseFrequency='.82' numOctaves='3' stitchTiles='stitch'/%3E%3C/filter%3E%3Crect width='100%25' height='100%25' filter='url(%23n)' opacity='.13'/%3E%3C/svg%3E"),
                    radial-gradient(ellipse at 10% 12%,#ffffff12,transparent 38%),
                    radial-gradient(ellipse at 90% 62%,#a0a0a018,transparent 42%)!important;
                background-size:128px 128px,190% 190%,190% 190%!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__avatar {
                position:relative!important; isolation:isolate;
            }
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__avatar img,
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__avatar .image__lightOutline span {
                filter:grayscale(1) contrast(1.25) brightness(.8)!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__avatar::after {
                content:""; position:absolute; inset:0; z-index:2; pointer-events:none;
                background-image:radial-gradient(circle,#fff 0 .45px,transparent .75px);
                background-size:4px 4px; opacity:.34; mix-blend-mode:screen;
            }
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__title {
                animation:rustcloud-static-glitch 11s steps(1,end) infinite;
            }
            body button, body input, body textarea,
            body .sc-type, body .sc-font,
            body [class*="soundTitle"], body [class*="playlistHeader"] {
                font-family:var(--rustcloud-font)!important;
            }
            :root[data-rustcloud-theme] body
            :not(svg):not(svg *):not([class*="icon"]):not([class*="Icon"])
            :not([class*="symbol"]):not([class*="Symbol"]) {
                font-family:var(--rustcloud-font)!important;
            }
            body .header, body .header__inner, body .l-header,
            body .playControls, body .playControls__bg,
            body .playControls__background, body .playControls__inner {
                background-color:var(--rustcloud-surface)!important;
                background-image:none!important;
                border-color:var(--rustcloud-edge)!important;
                backdrop-filter:blur(16px);
            }
            body .playControls__bg::before, body .playControls__bg::after {
                background-color:var(--rustcloud-surface)!important;
                background-image:none!important;
            }
            body .sc-type-light, body .sc-type-medium,
            body .soundTitle__username, body .soundTitle__tag,
            body .userInfo__followers, body .soundStats, body .soundStats__stat {
                color:var(--rustcloud-muted)!important;
            }
            body .soundTitle__title, body .sound__soundTitle,
            body .playlistHeader__title, body .userInfo__username,
            body .header__navMenu, body .header__navItem {
                color:var(--rustcloud-text)!important;
            }
            body .soundTitle__title[data-rustcloud-playing="true"],
            body .soundList__item .soundTitle__title[data-rustcloud-playing="true"],
            body .soundList__item [data-rustcloud-playing="true"],
            body .playbackSoundBadge__title,
            body .playbackSoundBadge__title.sc-link-primary {
                color:var(--rustcloud-accent)!important;
                text-shadow:0 0 9px var(--rustcloud-glow-soft);
            }
            body .soundList__item[data-rustcloud-playing="true"] {
                background-color:var(--rustcloud-glow-soft)!important;
            }
            body .soundList__item--playing,
            body .soundList__item.playing,
            body .soundList__item.sc-pause,
            body .soundList__item[aria-current="true"] {
                background-color:var(--rustcloud-glow-soft)!important;
            }
            body .soundList__item:hover, body .userStream__item:hover,
            body .sound__soundActions .sc-button:hover {
                background-color:color-mix(in srgb,var(--rustcloud-accent) 7%,transparent)!important;
                box-shadow:0 2px 12px var(--rustcloud-glow-soft);
            }
            body .playControl, body .playControls__play, body .sc-button-cta {
                color:#fff!important;
                background:linear-gradient(140deg,var(--rustcloud-accent),var(--rustcloud-accent-deep))!important;
                border:1px solid color-mix(in srgb,var(--rustcloud-accent) 70%,white)!important;
                box-shadow:0 3px 14px var(--rustcloud-glow)!important;
                transition:transform 160ms ease,filter 160ms ease,box-shadow 160ms ease!important;
            }
            body .playControl:hover, body .playControls__play:hover, body .sc-button-cta:hover {
                filter:brightness(1.12)!important; transform:translateY(-1px);
                box-shadow:0 5px 20px var(--rustcloud-glow)!important;
            }
            body .sc-button, body .sc-button-small, body .sc-button-medium,
            body .sc-button-large, body .soundActions .sc-button,
            body .playControls__control, body .volume__button {
                border-radius:999px!important;
                transition:background-color 160ms ease,border-color 160ms ease,
                    color 160ms ease,transform 160ms ease!important;
            }
            body .playControls, body .playControls__bg,
            body .playControls__background, body .playControls__inner {
                background:var(--rustcloud-player)!important;
                box-shadow:0 -3px 24px var(--rustcloud-glow-soft);
            }
            body .sc-button, body .sc-button-small, body .sc-button-medium,
            body .sc-button-large, body .soundActions .sc-button,
            body .playControls__control, body .volume__button {
                border-color:var(--rustcloud-edge)!important;
            }
            body .playbackTimeline__progress,
            body .playbackTimeline__progressBar,
            body .volume__sliderProgress {
                background:linear-gradient(90deg,var(--rustcloud-accent-deep),var(--rustcloud-accent))!important;
                border-radius:999px!important;
                box-shadow:0 0 8px var(--rustcloud-glow)!important;
            }
            body .playbackTimeline__progressBackground,
            body .volume__sliderBackground {
                background-color:var(--rustcloud-edge)!important;
                border-radius:999px!important;
            }
            body .playbackTimeline__progressHandle {
                background:var(--rustcloud-accent)!important;
                box-shadow:0 0 10px var(--rustcloud-glow)!important;
            }
            body .playControls .playControls__control,
            body .playControls .playControl,
            body .playControls .volume__button,
            body .playControls .shuffleControl,
            body .playControls .repeatControl {
                color:#f5f5f5!important;
                background-color:transparent!important;
                background-image:none!important;
                border-color:#ffffff1c!important;
                box-shadow:none!important;
                filter:none!important;
            }
            body .playControls .playControl {
                background-color:#ffffff18!important;
                border-color:#ffffff38!important;
            }
            body .playControls .volume__button {
                box-sizing:border-box!important;
                width:32px!important;
                min-width:32px!important;
                height:32px!important;
                min-height:32px!important;
                padding:0!important;
                border-radius:50%!important;
            }
            body .playControls .playControls__control svg,
            body .playControls .playControl svg,
            body .playControls .volume__button svg,
            body .playControls .shuffleControl svg,
            body .playControls .repeatControl svg {
                fill:currentColor!important;
            }
            body .playControls .playControls__control:hover,
            body .playControls .playControl:hover,
            body .playControls .volume__button:hover,
            body .playControls .shuffleControl:hover,
            body .playControls .repeatControl:hover {
                color:#111!important;
                background-color:var(--rustcloud-accent)!important;
                border-color:var(--rustcloud-accent)!important;
            }
            body .playControls .playControl.sc-pause,
            body .playControls .shuffleControl.m-shuffling,
            body .playControls .repeatControl.m-active,
            body .playControls .playControls__control.m-active {
                color:#111!important;
                background-color:var(--rustcloud-accent)!important;
                border-color:var(--rustcloud-accent)!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .sc-button,
            :root[data-rustcloud-theme="riot-static"] body .playControls__control,
            :root[data-rustcloud-theme="riot-static"] body .volume__button,
            :root[data-rustcloud-theme="riot-static"] body .playControl,
            :root[data-rustcloud-theme="riot-static"] body .playControls__play,
            :root[data-rustcloud-theme="riot-static"] body .sc-button-cta {
                border-radius:4px!important;
                text-transform:uppercase;
                letter-spacing:.035em;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls,
            :root[data-rustcloud-theme="riot-static"] body .playControls__inner {
                border-top:1px solid var(--rustcloud-edge)!important;
                box-shadow:0 -4px 26px var(--rustcloud-glow-soft)!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playbackTimeline__progress,
            :root[data-rustcloud-theme="riot-static"] body .playbackTimeline__progressBar {
                background:repeating-linear-gradient(
                    90deg,var(--rustcloud-accent) 0 5px,
                    color-mix(in srgb,var(--rustcloud-accent) 68%,#ffffff) 5px 6px
                )!important;
                box-shadow:0 0 7px var(--rustcloud-glow)!important;
            }
            @media (prefers-reduced-motion:reduce) {
                :root[data-rustcloud-theme="riot-static"] body,
                :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__title {
                    animation:none;
                }
            }
            :root[data-rustcloud-theme] body {
                background-image:
                    url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 180 180'%3E%3Cfilter id='n'%3E%3CfeTurbulence type='fractalNoise' baseFrequency='.92' numOctaves='3' stitchTiles='stitch'/%3E%3C/filter%3E%3Crect width='100%25' height='100%25' filter='url(%23n)' opacity='.12'/%3E%3C/svg%3E"),
                    radial-gradient(ellipse at 12% 8%,var(--rustcloud-glow-soft),transparent 43%),
                    radial-gradient(ellipse at 88% 48%,var(--rustcloud-glow-faint),transparent 39%)!important;
                background-blend-mode:soft-light,normal,normal!important;
            }
            :root[data-rustcloud-theme] body .header,
            :root[data-rustcloud-theme] body .header__inner,
            :root[data-rustcloud-theme] body .l-header {
                border-bottom:2px solid var(--rustcloud-edge)!important;
            }
            :root[data-rustcloud-theme] body .header__navMenu,
            :root[data-rustcloud-theme] body .header__navItem,
            :root[data-rustcloud-theme] body .header__navLink,
            :root[data-rustcloud-theme] body .soundTitle__username,
            :root[data-rustcloud-theme] body .soundTitle__tag,
            :root[data-rustcloud-theme] body .playlistHeader__username,
            :root[data-rustcloud-theme] body .soundStats__stat {
                font-family:"Bahnschrift","Arial Narrow",Impact,sans-serif!important;
                font-size:.88em!important;
                font-weight:800!important;
                letter-spacing:.09em!important;
                text-transform:uppercase!important;
            }
            :root[data-rustcloud-theme] body .soundTitle__title,
            :root[data-rustcloud-theme] body .playlistHeader__title,
            :root[data-rustcloud-theme] body .userInfo__username {
                font-family:"Bahnschrift","Arial Narrow",Impact,sans-serif!important;
                font-weight:900!important;
                letter-spacing:-.035em!important;
                text-transform:uppercase!important;
            }
            :root[data-rustcloud-theme] body .soundList__item,
            :root[data-rustcloud-theme] body .userStream__item {
                position:relative!important;
                border-bottom:1px solid var(--rustcloud-edge)!important;
                border-radius:0!important;
            }
            :root[data-rustcloud-theme] body .soundList__item::after,
            :root[data-rustcloud-theme] body .userStream__item::after {
                position:absolute;
                inset:3px 2px;
                z-index:2;
                border:2px dotted color-mix(in srgb,var(--rustcloud-text) 72%,transparent);
                box-shadow:2px 2px 0 color-mix(in srgb,var(--rustcloud-edge) 78%,transparent);
                content:"";
                filter:url(#rustcloud-zine-edge-warp);
                opacity:.9;
                pointer-events:none;
            }
            :root[data-rustcloud-theme] body .soundList__item:hover,
            :root[data-rustcloud-theme] body .userStream__item:hover {
                box-shadow:none!important;
            }
            :root[data-rustcloud-theme] body .sc-button,
            :root[data-rustcloud-theme] body .sc-button-small,
            :root[data-rustcloud-theme] body .sc-button-medium,
            :root[data-rustcloud-theme] body .sc-button-large,
            :root[data-rustcloud-theme] body .soundActions .sc-button {
                border-radius:2px!important;
                font-family:"Bahnschrift","Arial Narrow",Impact,sans-serif!important;
                font-weight:750!important;
                letter-spacing:.045em;
                text-transform:uppercase;
            }
            :root[data-rustcloud-theme] body .playbackTimeline__progress,
            :root[data-rustcloud-theme] body .playbackTimeline__progressBar,
            :root[data-rustcloud-theme] body .playbackTimeline__progressBackground,
            :root[data-rustcloud-theme] body .volume__sliderProgress,
            :root[data-rustcloud-theme] body .volume__sliderBackground {
                border-radius:0!important;
            }
            :root[data-rustcloud-theme] body .soundTitle__tag {
                border:1px solid var(--rustcloud-edge)!important;
                padding:1px 4px!important;
            }
            :root[data-rustcloud-theme="riot-static"] {
                --rustcloud-player:#101116; --rustcloud-page:#0c0d12;
                --rustcloud-surface:#111217; --rustcloud-text:#f0f0f2;
                --rustcloud-muted:#a6a7af; --rustcloud-edge:#292a30;
                --rustcloud-font:"Segoe UI",system-ui,sans-serif;
            }
            :root[data-rustcloud-theme="riot-static"] body {
                padding:65px 0 var(--station-player-height,76px) 215px!important;
                background:transparent!important;
                font-family:var(--rustcloud-font)!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .l-container.l-content {
                width:100%!important; max-width:none!important;
                box-sizing:border-box!important; padding:24px 32px 0!important; margin:0!important;
            }
            :root[data-rustcloud-theme="riot-static"] body:has(.modular-home-mixed-selection) .l-main {
                box-sizing:border-box!important; width:100%!important;
                padding:0!important; margin-right:0!important;
            }
            :root[data-rustcloud-theme="riot-static"] body:has(.modular-home-mixed-selection) .l-main > .l-content {
                padding:0!important;
            }
            :root[data-rustcloud-theme="riot-static"] body:has(.modular-home-mixed-selection) .l-main > .l-heading,
            :root[data-rustcloud-theme="riot-static"] body:has(.modular-home-mixed-selection) .banner.m-promotion {
                display:none!important;
            }
            :root[data-rustcloud-theme="riot-static"] body:has(.modular-home-mixed-selection) .l-sidebar-right {
                display:none!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls,
            :root[data-rustcloud-theme="riot-static"] body .playControls__inner {
                border-top:1px solid #ffffff1a!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls {
                box-shadow:none!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls__inner {
                box-shadow:0 -10px 30px #0003!important;
            }
            @supports (backdrop-filter:blur(1px)) {
                :root[data-rustcloud-theme="riot-static"] body .playControls {
                    background:transparent!important; backdrop-filter:none!important;
                    border:0!important;
                }
                :root[data-rustcloud-theme="riot-static"] body .playControls__inner {
                    background:linear-gradient(180deg,#ffffff12,#ffffff02),rgba(16,17,26,.55)!important;
                    backdrop-filter:blur(8px) saturate(1.12)!important;
                    border-top:1px solid #ffffff1a!important;
                }
                :root[data-rustcloud-theme="riot-static"] body .playControls__bg,
                :root[data-rustcloud-theme="riot-static"] body .playControls__background,
                :root[data-rustcloud-theme="riot-static"] body .playControls__bg::before,
                :root[data-rustcloud-theme="riot-static"] body .playControls__bg::after {
                    background:transparent!important; backdrop-filter:none!important;
                    border:0!important; box-shadow:none!important;
                }
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls__inner {
                transform:none!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls__wrapper {
                width:100%!important; max-width:none!important; height:100%!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls,
            :root[data-rustcloud-theme="riot-static"] body .playControls__inner {
                height:79px!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls__elements {
                display:grid!important;
                grid-template-columns:minmax(0,1fr) minmax(210px,1.4fr) minmax(0,1fr);
                grid-template-rows:34px 20px;
                align-content:center; align-items:center;
                column-gap:20px; height:100%!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls__soundBadge {
                grid-column:1; grid-row:1 / 3; min-width:0;
                width:100%!important; margin:0!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge {
                display:flex!important; align-items:center!important; width:100%!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__avatar {
                display:block!important; flex:0 0 48px!important;
                width:48px!important; height:48px!important;
                margin:0 10px 0 0!important; border-radius:6px; overflow:hidden;
            }
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__avatar .image,
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__avatar .image__full,
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__avatar img {
                display:block!important; width:100%!important; height:100%!important;
                object-fit:cover; background-size:cover!important; border-radius:inherit;
            }
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__titleContextContainer {
                display:flex!important; flex-direction:column-reverse; justify-content:center;
                min-width:0; margin:0 8px 0 0!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__title,
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__titleLink {
                color:var(--rustcloud-text)!important; font-size:11px!important; font-weight:650!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__lightLink {
                color:#898a94!important; font-size:10px!important; margin-top:5px;
            }
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__showQueue {
                display:none!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__actions {
                align-items:center; flex-shrink:0; gap:4px;
            }
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__like,
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__follow {
                position:relative; display:grid!important; place-items:center; width:24px!important;
                min-width:24px!important; height:24px!important; min-height:24px!important;
                margin:0!important; padding:0!important; border:0!important;
                background:transparent!important; box-shadow:none!important;
                color:#a1a1ab!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__like svg {
                display:none!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__like::after {
                content:""; position:absolute; inset:0; margin:auto;
                width:18px; height:18px; background:currentColor;
                mask:url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='black' stroke-width='1.7' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M20 5.5a5 5 0 0 0-7 0l-1 1-1-1a5 5 0 0 0-7 7L12 20l8-7.5a5 5 0 0 0 0-7z'/%3E%3C/svg%3E") center/contain no-repeat;
            }
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__like.sc-button-selected {
                color:var(--rustcloud-accent)!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls__prev,
            :root[data-rustcloud-theme="riot-static"] body .playControls__play,
            :root[data-rustcloud-theme="riot-static"] body .playControls__next,
            :root[data-rustcloud-theme="riot-static"] body .playControls__shuffle,
            :root[data-rustcloud-theme="riot-static"] body .playControls__repeat {
                grid-column:2; grid-row:1; position:relative!important;
                justify-self:center; margin:0!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls__shuffle { left:-80px; }
            :root[data-rustcloud-theme="riot-static"] body .playControls__prev { left:-40px; }
            :root[data-rustcloud-theme="riot-static"] body .playControls__next { left:40px; }
            :root[data-rustcloud-theme="riot-static"] body .playControls__repeat { left:80px; }
            :root[data-rustcloud-theme="riot-static"] body .playControls__shuffle,
            :root[data-rustcloud-theme="riot-static"] body .playControls__repeat {
                width:24px!important; height:24px!important;
                background:transparent!important; border:0!important; box-shadow:none!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls__shuffle button,
            :root[data-rustcloud-theme="riot-static"] body .playControls__repeat button {
                margin:0!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls__prev,
            :root[data-rustcloud-theme="riot-static"] body .playControls__next,
            :root[data-rustcloud-theme="riot-static"] body .shuffleControl,
            :root[data-rustcloud-theme="riot-static"] body .repeatControl {
                display:grid!important; place-items:center; width:24px!important;
                min-width:24px!important; height:24px!important; min-height:24px!important;
                padding:0!important; border:0!important; background:transparent!important;
                color:#aaaab2!important; box-shadow:none!important; transform:none!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls__prev svg,
            :root[data-rustcloud-theme="riot-static"] body .playControls__next svg,
            :root[data-rustcloud-theme="riot-static"] body .shuffleControl svg,
            :root[data-rustcloud-theme="riot-static"] body .repeatControl svg {
                display:none!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls__prev::after,
            :root[data-rustcloud-theme="riot-static"] body .playControls__next::after {
                content:""; position:absolute; inset:0; margin:auto;
                width:15px; height:15px; background:currentColor;
                mask:url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='black' stroke-width='1.7' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M6 5v14M18 5l-8 7 8 7'/%3E%3C/svg%3E") center/contain no-repeat;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls__next::after {
                transform:scaleX(-1);
            }
            :root[data-rustcloud-theme="riot-static"] body .shuffleControl::after,
            :root[data-rustcloud-theme="riot-static"] body .repeatControl::after {
                content:""; position:absolute; inset:0; margin:auto; width:17px; height:17px;
                background:currentColor; text-indent:0!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .shuffleControl::after {
                mask:url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='black' stroke-width='1.8' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M4 7h3c4 0 6 10 10 10h3m-3-3 3 3-3 3M4 17h3c1.5 0 2.8-1.5 4-3.5M14 8.5C15 7.5 16 7 17 7h3m-3-3 3 3-3 3'/%3E%3C/svg%3E") center/contain no-repeat;
            }
            :root[data-rustcloud-theme="riot-static"] body .repeatControl::after {
                mask:url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='black' stroke-width='1.8' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M17 3l3 3-3 3M20 6H8a4 4 0 0 0-4 4v1M7 21l-3-3 3-3M4 18h12a4 4 0 0 0 4-4v-1'/%3E%3C/svg%3E") center/contain no-repeat;
            }
            :root[data-rustcloud-theme="riot-static"] body .shuffleControl.m-shuffling,
            :root[data-rustcloud-theme="riot-static"] body .repeatControl.m-all,
            :root[data-rustcloud-theme="riot-static"] body .repeatControl.m-one {
                color:var(--rustcloud-accent)!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls button:focus-visible {
                outline:2px solid var(--rustcloud-accent)!important; outline-offset:3px;
            }
            :root[data-rustcloud-theme="riot-static"] body .repeatControl.m-one::before {
                content:"1"; position:absolute; right:0; top:0; font:8px/1 var(--rustcloud-font);
                text-indent:0;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls__play {
                width:28px!important; min-width:28px!important;
                height:28px!important; min-height:28px!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls__play svg {
                display:none!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls__play::after {
                content:""; position:absolute; inset:7px; background:#1a100c;
                mask:url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'%3E%3Cpath d='M7 4.5Q7 3 8.5 3.8l11 6.6q2.2 1.6 0 3.2l-11 6.6Q7 21 7 19.5z'/%3E%3C/svg%3E") center/contain no-repeat;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls__play.playing::after {
                content:""; inset:8px; background:#1a100c;
                mask:url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'%3E%3Crect x='6' y='4' width='4' height='16' rx='1.2'/%3E%3Crect x='14' y='4' width='4' height='16' rx='1.2'/%3E%3C/svg%3E") center/contain no-repeat;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls__timeline {
                grid-column:2; grid-row:2; width:100%!important; min-width:0;
                margin:0!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playbackTimeline__timePassed,
            :root[data-rustcloud-theme="riot-static"] body .playbackTimeline__duration {
                color:#b5b3bd!important; font-size:10px!important; font-variant-numeric:tabular-nums;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls__volume {
                grid-column:3; grid-row:1 / 3; display:flex!important;
                justify-content:flex-end; align-items:center; gap:9px; min-width:0;
            }
            :root[data-rustcloud-theme="riot-static"] body .volume__button {
                position:relative; border:0!important; background:transparent!important;
                color:#a1a1ab!important; box-shadow:none!important; transform:none!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .volume__button svg {
                display:none!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .volume__button::after {
                content:""; position:absolute; inset:0; margin:auto; width:18px; height:18px;
                background:currentColor;
                mask:url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='black' stroke-width='1.7' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M4 9v6h4l5 4V5L8 9zM17 9a5 5 0 0 1 0 6M19 6a9 9 0 0 1 0 12'/%3E%3C/svg%3E") center/contain no-repeat;
            }
            :root[data-rustcloud-theme="riot-static"] body .volume[data-level="0"] .volume__button::after {
                mask:url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='black' stroke-width='1.7' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M4 9v6h4l5 4V5L8 9zM17 9l5 6M22 9l-5 6'/%3E%3C/svg%3E") center/contain no-repeat;
            }
            :root[data-rustcloud-theme="riot-static"] body .zcloud-volume {
                display:flex; align-items:center; gap:8px; min-width:0;
                color:#a1a1ab; font:10px/1 var(--rustcloud-font);
            }
            :root[data-rustcloud-theme="riot-static"] body .zcloud-volume input {
                width:120px; min-width:0; height:20px; padding:0; margin:0; cursor:pointer;
                appearance:none; background:transparent;
            }
            :root[data-rustcloud-theme="riot-static"] body .zcloud-volume input::-webkit-slider-runnable-track {
                height:4px; border-radius:4px;
                background:linear-gradient(to right,var(--rustcloud-accent) var(--range-fill,0%),#3a3b45 var(--range-fill,0%));
            }
            :root[data-rustcloud-theme="riot-static"] body .zcloud-volume input::-webkit-slider-thumb {
                appearance:none; width:10px; height:10px; margin-top:-3px; border:0;
                border-radius:50%; background:var(--rustcloud-accent);
            }
            :root[data-rustcloud-theme="riot-static"] body .zcloud-volume output {
                flex:none; min-width:28px; text-align:right;
            }
            @media (min-width:721px) {
                :root[data-rustcloud-theme="riot-static"] body .playControls__volume:has(.zcloud-volume) .volume__sliderWrapper {
                    opacity:0!important; pointer-events:none!important;
                }
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls__castControl {
                grid-column:3; grid-row:1 / 3; justify-self:start;
            }
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__avatar img,
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__avatar .image__lightOutline span {
                filter:none!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__avatar::after,
            :root[data-rustcloud-theme="riot-static"] body .soundList__item::after,
            :root[data-rustcloud-theme="riot-static"] body .userStream__item::after {
                display:none!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playbackSoundBadge__title {
                animation:none!important; color:var(--rustcloud-text)!important;
                text-shadow:none!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playbackTimeline__progress,
            :root[data-rustcloud-theme="riot-static"] body .playbackTimeline__progressBar {
                background:var(--rustcloud-accent)!important;
                border-radius:999px!important; box-shadow:none!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .soundTitle__title,
            :root[data-rustcloud-theme="riot-static"] body .playlistHeader__title,
            :root[data-rustcloud-theme="riot-static"] body .userInfo__username,
            :root[data-rustcloud-theme="riot-static"] body .soundTitle__username,
            :root[data-rustcloud-theme="riot-static"] body .soundTitle__tag {
                font-family:var(--rustcloud-font)!important; font-weight:600!important;
                letter-spacing:normal!important; text-transform:none!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .sc-button {
                font-family:var(--rustcloud-font)!important; letter-spacing:normal;
                text-transform:none; border-radius:6px!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playControls .playControl {
                border-radius:50%!important; background:var(--rustcloud-accent)!important;
                color:#17100c!important; border:0!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .mixedSelectionModule__title {
                margin:0 0 14px!important; padding:0!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .mixedSelectionModule__titleText {
                color:var(--rustcloud-text)!important; font:700 18px/1.3 var(--rustcloud-font)!important;
                letter-spacing:-.02em!important; text-transform:none!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .modular-home-mixed-selection .mixedSelectionGallery,
            :root[data-rustcloud-theme="riot-static"] body .modular-home-mixed-selection .tileGallery__slider,
            :root[data-rustcloud-theme="riot-static"] body .modular-home-mixed-selection .tileGallery__sliderPeekContainer,
            :root[data-rustcloud-theme="riot-static"] body .modular-home-mixed-selection .tileGallery__sliderPanel,
            :root[data-rustcloud-theme="riot-static"] body .modular-home-mixed-selection .tileGallery__sliderPanelSlide {
                height:auto!important; max-height:none!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .modular-home-mixed-selection .playableTile {
                margin-bottom:0!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .playableTile__artwork {
                overflow:hidden; border-radius:6px; box-shadow:0 4px 14px #0004;
                transition:box-shadow .15s;
            }
            :root[data-rustcloud-theme="riot-static"] body .modular-home-mixed-selection .playableTile__image {
                transition:filter .15s;
            }
            :root[data-rustcloud-theme="riot-static"] body .modular-home-mixed-selection .playableTile:hover .playableTile__artwork,
            :root[data-rustcloud-theme="riot-static"] body .modular-home-mixed-selection .playableTile:focus-within .playableTile__artwork {
                box-shadow:0 7px 20px #0008;
            }
            :root[data-rustcloud-theme="riot-static"] body .modular-home-mixed-selection .playableTile:hover .playableTile__image,
            :root[data-rustcloud-theme="riot-static"] body .modular-home-mixed-selection .playableTile:focus-within .playableTile__image {
                filter:brightness(1.09);
            }
            :root[data-rustcloud-theme="riot-static"] body .modular-home-mixed-selection .playableTile__imageOverlay {
                background:transparent!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .modular-home-mixed-selection .playableTile__playButton {
                top:auto!important; left:auto!important; right:10px!important; bottom:10px!important;
                width:34px!important; height:34px!important; transform:translateY(4px)!important;
                transition:opacity .15s,transform .15s;
            }
            :root[data-rustcloud-theme="riot-static"] body .modular-home-mixed-selection .playableTile:hover .playableTile__playButton,
            :root[data-rustcloud-theme="riot-static"] body .modular-home-mixed-selection .playableTile:focus-within .playableTile__playButton {
                opacity:1!important; visibility:visible!important; transform:none!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .modular-home-mixed-selection .playableTile__playButton .playButton {
                width:34px!important; min-width:34px!important; height:34px!important;
                border:0!important; border-radius:50%!important;
                background:var(--rustcloud-accent)!important; color:#171219!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .modular-home-mixed-selection .playableTile__actions {
                top:0!important; bottom:auto!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .modular-home-mixed-selection .playableTile__actionButton {
                background:#fffffff0!important; box-shadow:0 2px 6px #0005!important;
            }
            @media (prefers-reduced-motion:reduce) {
                :root[data-rustcloud-theme="riot-static"] body .modular-home-mixed-selection .playableTile__artwork,
                :root[data-rustcloud-theme="riot-static"] body .modular-home-mixed-selection .playableTile__image,
                :root[data-rustcloud-theme="riot-static"] body .modular-home-mixed-selection .playableTile__playButton {
                    transition:none!important;
                }
            }
            :root[data-rustcloud-theme="riot-static"] body .playableTile__heading {
                color:var(--rustcloud-text)!important; font-weight:600!important;
            }
            :root[data-rustcloud-theme="riot-static"] body .zcloud-discover-intro {
                margin:0 0 24px;
            }
            :root[data-rustcloud-theme="riot-static"] body .zcloud-discover-intro p {
                margin:0 0 7px; color:var(--rustcloud-accent);
                font:700 10px/1.2 var(--rustcloud-font); letter-spacing:.12em;
                text-transform:uppercase;
            }
            :root[data-rustcloud-theme="riot-static"] body .zcloud-discover-intro h1 {
                margin:0 0 22px; color:var(--rustcloud-text);
                font:700 25px/1.2 var(--rustcloud-font); letter-spacing:-.03em;
            }
            :root[data-rustcloud-theme="riot-static"] body .zcloud-feature {
                box-sizing:border-box; min-height:178px; display:flex; flex-direction:column; justify-content:center;
                align-items:flex-start; padding:26px 30px; border:1px solid #ffffff12;
                border-radius:9px; background:radial-gradient(ellipse at 82% 15%,
                    color-mix(in srgb,var(--rustcloud-accent) 32%,#453234),
                    #30262f 38%,#17181e 82%); box-shadow:inset 0 1px #ffffff0b;
            }
            :root[data-rustcloud-theme="riot-static"] body .zcloud-feature h2 {
                max-width:100%; overflow:hidden; margin:7px 0 5px;
                color:#f0f0f2; font:700 29px/1.2 var(--rustcloud-font);
                text-overflow:ellipsis; white-space:nowrap; letter-spacing:-.03em;
            }
            :root[data-rustcloud-theme="riot-static"] body .zcloud-feature .zcloud-feature-artist {
                margin:0 0 15px; color:#c4b8b7; font:12px/1.3 var(--rustcloud-font);
                letter-spacing:0; text-transform:none;
            }
            :root[data-rustcloud-theme="riot-static"] body .zcloud-feature button {
                padding:9px 17px; border:0; border-radius:18px;
                color:#17100c; background:var(--rustcloud-accent);
                font:700 12px/1.2 var(--rustcloud-font); cursor:pointer;
            }
            :root[data-rustcloud-theme="riot-static"] body .zcloud-feature button:focus-visible {
                outline:2px solid #fff; outline-offset:3px;
            }
            @media (max-width:720px) {
                :root[data-rustcloud-theme="riot-static"] body {
                    padding-left:68px!important; padding-right:0!important;
                }
                :root[data-rustcloud-theme="riot-static"] body .l-container.l-content {
                    padding:20px 16px 0!important;
                }
                :root[data-rustcloud-theme="riot-static"] body .playControls__soundBadge {
                    min-width:0;
                }
                :root[data-rustcloud-theme="riot-static"] body .playControls__elements {
                    grid-template-columns:minmax(0,1fr) minmax(180px,1.4fr) minmax(0,1fr);
                    column-gap:8px;
                }
                :root[data-rustcloud-theme="riot-static"] body .zcloud-volume {
                    display:none;
                }
                :root[data-rustcloud-theme="riot-static"] body .modular-home-mixed-selection .tileGallery__sliderPanelSlide {
                    flex:0 0 50%!important; padding-right:10px!important;
                }
                :root[data-rustcloud-theme="riot-static"] body .announcements {
                    max-width:calc(100vw - 68px)!important;
                }
            }
            @media (max-width:540px) {
                :root[data-rustcloud-theme="riot-static"] body .selectionPlaylistBanner {
                    height:auto!important;
                }
                :root[data-rustcloud-theme="riot-static"] body .selectionPlaylistBanner .selectionPlaylistBanner {
                    display:flex; flex-direction:column; gap:12px;
                    box-sizing:border-box; padding:12px;
                }
                :root[data-rustcloud-theme="riot-static"] body .selectionPlaylistBanner__artwork {
                    position:relative!important; inset:auto!important;
                    width:min(180px,100%)!important; height:auto!important; aspect-ratio:1;
                }
                :root[data-rustcloud-theme="riot-static"] body .selectionPlaylistBannerTrackList,
                :root[data-rustcloud-theme="riot-static"] body .selectionPlaylistBannerTrackList__listArea {
                    position:relative!important; inset:auto!important;
                    width:100%!important; height:180px!important;
                }
            }
        `;
        const themeNonce = document.querySelector('script[nonce]')?.nonce;
        if (themeNonce) themeStyle.nonce = themeNonce;
        (document.head || document.documentElement).appendChild(themeStyle);
        const updateDiscoverIntro = () => {
            const discover = document.querySelector('.modular-home-mixed-selection');
            if (!discover) return;
            const tile = discover.querySelector('.mixedModularHome__item .playableTile');
            const title = tile?.querySelector('.playableTile__heading')?.textContent?.trim();
            const play = tile?.querySelector('.playableTile__playButton .playButton');
            if (!title || !play) return;
            let intro = discover.querySelector(':scope > .zcloud-discover-intro');
            if (!intro) {
                intro = document.createElement('section');
                intro.className = 'zcloud-discover-intro';
                intro.innerHTML = `
                    <p>Your listening room</p>
                    <h1>Good to see you.</h1>
                    <div class="zcloud-feature">
                        <p>Picked for you</p>
                        <h2></h2>
                        <p class="zcloud-feature-artist"></p>
                        <button type="button">▶ &nbsp; Play</button>
                    </div>
                `;
                intro.querySelector('button').addEventListener('click', () => {
                    discover.querySelector(
                        '.mixedModularHome__item .playableTile__playButton .playButton'
                    )?.click();
                });
                discover.prepend(intro);
            }
            const heading = intro.querySelector('.zcloud-feature h2');
            const artist = intro.querySelector('.zcloud-feature-artist');
            const artistName = tile.querySelector('.playableTile__usernameHeading')?.textContent?.trim() || '';
            if (heading.textContent !== title) heading.textContent = title;
            if (artist.textContent !== artistName) artist.textContent = artistName;
        };
        let discoverIntroScheduled = false;
        const discoverIntroObserver = new MutationObserver(() => {
            if (discoverIntroScheduled) return;
            discoverIntroScheduled = true;
            requestAnimationFrame(() => {
                discoverIntroScheduled = false;
                updateDiscoverIntro();
            });
        });
        discoverIntroObserver.observe(document.body, { childList:true, subtree:true });
        updateDiscoverIntro();
        let artworkObserver = null;
        let artworkRootObserver = null;
        let observedArtworkNode = null;
        let artworkUpdateScheduled = false;
        let activeGlowIndex = 0;
        let artworkGeneration = 0;
        let lastArtworkUrl = '';
        let shuffleStatusTimer = null;
        let libraryItems = [];
        let libraryLoadPromise = null;
        const collapsedLibraryGroups = new Set();
        const playlistPinsKey = 'rustcloud.playlist-pins.v1';
        let pinnedPlaylistUrls = new Set();

        window.__RUSTCLOUD_SHUFFLE_NOTIFY__ = message => {
            shuffleStatus.textContent = message;
            shuffleStatus.classList.add('visible');
            clearTimeout(shuffleStatusTimer);
            shuffleStatusTimer = window.setTimeout(
                () => shuffleStatus.classList.remove('visible'),
                5000
            );
        };

        const post = message => {
            if (window.ipc && typeof window.ipc.postMessage === 'function') {
                window.ipc.postMessage(JSON.stringify(message));
            }
        };
        root.getElementById('station-local-files').addEventListener('click', () => {
            sendLibrary();
            post({ type:'openLocalFiles' });
        });
        root.getElementById('library-compact').addEventListener('click', event => {
            const compact = host.dataset.libraryCompact !== 'true';
            host.dataset.libraryCompact = String(compact);
            document.documentElement.dataset.sidebarCompact = String(compact);
            event.currentTarget.setAttribute('aria-expanded', String(!compact));
            event.currentTarget.setAttribute('aria-label', compact ? 'Expand sidebar' : 'Collapse sidebar');
            event.currentTarget.textContent = compact ? '›' : '‹';
            sendLibrary();
        });
        const toggleSettings = () => {
            setLibraryOpen(false);
            setOpen(!panel.classList.contains('open'));
        };
        root.getElementById('station-settings').addEventListener('click', toggleSettings);
        window.__RUSTCLOUD_TOGGLE_SETTINGS__ = toggleSettings;
        let lastPresenceIdentity = '';
        let lastPresenceUpdateAt = 0;
        let presenceUpdateTimer = 0;
        let presenceInterval = null;
        let presenceObservedRoots = [];
        const presenceObserver = new MutationObserver(() => schedulePresenceUpdate());
        const presenceRootObserver = new MutationObserver(observePresenceRoots);
        const readPlaybackTrack = () => {
            const artworkNode = document.querySelector(
                '.playbackSoundBadge__avatar .image__lightOutline span'
            );
            const artworkImage = document.querySelector('.playbackSoundBadge__avatar img');
            const artworkStyle = artworkNode
                ? (artworkNode.style.backgroundImage || getComputedStyle(artworkNode).backgroundImage)
                : '';
            const artworkMatch = artworkStyle.match(/url\((["']?)(.*?)\1\)/);
            const artwork = artworkMatch ? artworkMatch[2] : artworkImage?.src || '';
            const title = artworkNode?.getAttribute('aria-label') ||
                document.querySelector('.playbackSoundBadge__title')?.textContent?.trim() || '';
            const author = document.querySelector('.playbackSoundBadge__lightLink')
                ?.textContent?.trim() || '';
            const playControl = document.querySelector('.playControls__play');
            return {
                title,
                author,
                artwork: artwork.replace('50x50.', '500x500.'),
                elapsed: document.querySelector(
                    '.playbackTimeline__timePassed span:last-child'
                )?.textContent?.trim() || '',
                duration: document.querySelector(
                    '.playbackTimeline__duration span:last-child'
                )?.textContent?.trim() || '',
                isPlaying: !!playControl?.classList.contains('playing')
            };
        };
        const updateStationNavigation = () => {
            const path = window.location.pathname.replace(/\/+$/, '') || '/';
            stationNavLinks.forEach(link => {
                const route = link.dataset.stationRoute;
                const active = route === '/you/stream'
                    ? path === '/' || path === route || path.startsWith(`${route}/`)
                    : path === route || path.startsWith(`${route}/`);
                if (active) link.setAttribute('aria-current', 'page');
                else link.removeAttribute('aria-current');
            });
        };
        const stationActionSelectors = {
            like: '.playControls .sc-button-like, .playControls [aria-label*="like" i], .playControls [title*="like" i]',
            follow: '.playControls .sc-button-follow, .playControls [aria-label*="follow" i], .playControls [title*="follow" i]',
            queue: '.playControls .playControls__queue, .playControls .playControls__queueButton, .playControls [aria-label*="queue" i], .playControls [title*="queue" i]'
        };
        const findStationAction = name => document.querySelector(stationActionSelectors[name]);
        const syncStationActions = () => {
            Object.entries(stationActionButtons).forEach(([name, button]) => {
                const control = findStationAction(name);
                button.disabled = !control;
                if (!control) return;
                button.setAttribute('aria-pressed', String(
                    control.getAttribute('aria-pressed') === 'true' ||
                    control.classList.contains('sc-button-selected') ||
                    control.classList.contains('sc-button-active')
                ));
            });
        };
        Object.entries(stationActionButtons).forEach(([name, button]) => {
            button.addEventListener('click', () => {
                const control = findStationAction(name);
                if (control) control.click();
            });
        });
        const updateStationPlayerHeight = () => {
            const player = document.querySelector('.playControls');
            const height = player?.getBoundingClientRect().height || 0;
            const safeHeight = height > 0 ? Math.ceil(height) : 76;
            document.documentElement.style.setProperty('--station-player-height', `${safeHeight}px`);
        };
        const stationPlayerHeightObserver = new ResizeObserver(updateStationPlayerHeight);
        const observeStationPlayerHeight = () => {
            stationPlayerHeightObserver.disconnect();
            const player = document.querySelector('.playControls');
            if (player) stationPlayerHeightObserver.observe(player);
            updateStationPlayerHeight();
        };
        let soundCloudWasPlaying = false;
        const updateStationTrack = () => {
            const track = readPlaybackTrack();
            if (track.isPlaying && !soundCloudWasPlaying) post({ type:'soundCloudPlaying' });
            soundCloudWasPlaying = track.isPlaying;
            stationTrackTitle.textContent = track.title || 'Nothing on air yet';
            stationTrackArtist.textContent = track.author || 'Choose a record to start listening';
            stationPlayState.textContent = track.isPlaying ? '● Live' : '● Standby';
            syncStationActions();

            let artworkUrl = '';
            if (track.artwork.startsWith('https://')) {
                try {
                    const parsed = new URL(track.artwork);
                    if (parsed.protocol === 'https:') artworkUrl = parsed.href;
                } catch (_) {}
            }
            if (artworkUrl) {
                if (stationArtwork.src !== artworkUrl) stationArtwork.src = artworkUrl;
                stationArtwork.hidden = false;
                stationArtPlaceholder.hidden = true;
            } else {
                stationArtwork.removeAttribute('src');
                stationArtwork.hidden = true;
                stationArtPlaceholder.hidden = false;
            }
        };
        const syncPlayerVolume = () => {
            const container = document.querySelector('.playControls__volume');
            const nativeSlider = container?.querySelector('.volume__sliderWrapper');
            const nativeTrack = container?.querySelector('.volume__sliderBackground');
            if (!container || !nativeSlider || !nativeTrack) return;

            let control = container.querySelector('.zcloud-volume');
            if (!control) {
                control = document.createElement('div');
                control.className = 'zcloud-volume';
                control.innerHTML = `
                    <input type="range" min="0" max="100" step="1" aria-label="Volume">
                    <output></output>
                `;
                const input = control.querySelector('input');
                input.addEventListener('keydown', event => {
                    if (!['ArrowLeft', 'ArrowDown', 'ArrowRight', 'ArrowUp'].includes(event.key)) return;
                    event.preventDefault();
                    event.stopPropagation();
                    const direction = ['ArrowLeft', 'ArrowDown'].includes(event.key) ? -1 : 1;
                    input.value = Number(input.value) + direction * 5;
                    input.dispatchEvent(new Event('input', { bubbles: true }));
                });
                input.addEventListener('input', () => {
                    const slider = container.querySelector('.volume__sliderWrapper');
                    const track = container.querySelector('.volume__sliderBackground');
                    const rect = track?.getBoundingClientRect();
                    if (!slider || !rect?.height) {
                        console.warn('[zodiac] SoundCloud volume slider is unavailable.');
                        return;
                    }
                    const x = rect.left + rect.width / 2;
                    const y = rect.bottom - rect.height * (Number(input.value) / 100) + 4;
                    for (const type of ['mousedown', 'mousemove', 'mouseup']) {
                        const target = type === 'mousedown' ? slider : document;
                        const event = new MouseEvent(type, {
                            bubbles: true, cancelable: true, clientX: x, clientY: y,
                            button: 0, buttons: type === 'mouseup' ? 0 : 1
                        });
                        Object.defineProperty(event, 'pageX', { value: x + window.scrollX });
                        Object.defineProperty(event, 'pageY', { value: y + window.scrollY });
                        target.dispatchEvent(event);
                    }
                });
                container.appendChild(control);
            }
            const value = Number(nativeSlider.getAttribute('aria-valuenow'));
            if (!Number.isFinite(value)) return;
            const percent = Math.round(Math.max(0, Math.min(1, value)) * 100);
            const input = control.querySelector('input');
            const output = control.querySelector('output');
            if (input.value !== String(percent)) input.value = String(percent);
            if (input.style.getPropertyValue('--range-fill') !== `${percent}%`) {
                input.style.setProperty('--range-fill', `${percent}%`);
            }
            if (output.textContent !== `${percent}%`) output.textContent = `${percent}%`;
        };
        const stationPlaybackObserver = new MutationObserver(() => {
            syncPlayerVolume();
            updateStationTrack();
        });
        let stationPlaybackRoots = [];
        const stationPlaybackRootObserver = new MutationObserver(() => {
            const roots = [...document.querySelectorAll('.playControls, .playbackSoundBadge')];
            if (roots.length !== stationPlaybackRoots.length ||
                roots.some((element, index) => element !== stationPlaybackRoots[index])) {
                stationPlaybackRoots = roots;
                stationPlaybackObserver.disconnect();
                roots.forEach(element => stationPlaybackObserver.observe(element, {
                    attributes: true,
                    childList: true,
                    characterData: true,
                    subtree: true
                }));
                observeStationPlayerHeight();
                syncPlayerVolume();
                updateStationTrack();
            }
        });
        const observeStationPlayback = () => {
            const root = document.body || document.documentElement;
            if (!root) return;
            stationPlaybackRoots = [...document.querySelectorAll('.playControls, .playbackSoundBadge')];
            stationPlaybackRoots.forEach(element => stationPlaybackObserver.observe(element, {
                attributes: true,
                childList: true,
                characterData: true,
                subtree: true
            }));
            observeStationPlayerHeight();
            stationPlaybackRootObserver.observe(root, { childList: true, subtree: true });
            syncPlayerVolume();
            updateStationTrack();
        };
        const sendPresenceUpdate = (force = false) => {
            if (!settings.discord_rich_presence_enabled) return;
            const track = readPlaybackTrack();
            const identity = JSON.stringify({
                title: track.title,
                author: track.author,
                artwork: track.artwork,
                duration: track.duration,
                isPlaying: track.isPlaying
            });
            const now = Date.now();
            if (!force && identity === lastPresenceIdentity &&
                (!track.isPlaying || now - lastPresenceUpdateAt < 15000)) return;
            lastPresenceIdentity = identity;
            lastPresenceUpdateAt = now;
            post({ type: 'trackUpdate', track });
        };
        const schedulePresenceUpdate = () => {
            clearTimeout(presenceUpdateTimer);
            presenceUpdateTimer = window.setTimeout(() => sendPresenceUpdate(), 250);
        };
        function observePresenceRoots() {
            if (!settings.discord_rich_presence_enabled) return;
            const roots = [...document.querySelectorAll('.playControls, .playbackSoundBadge')];
            if (roots.length === presenceObservedRoots.length &&
                roots.every((root, index) => root === presenceObservedRoots[index])) return;
            presenceObservedRoots = roots;
            presenceObserver.disconnect();
            for (const root of roots) {
                presenceObserver.observe(root, {
                    attributes: true,
                    childList: true,
                    characterData: true,
                    subtree: true
                });
            }
            sendPresenceUpdate(true);
        }
        const startPresenceObserver = () => {
            if (!settings.discord_rich_presence_enabled || presenceInterval !== null) return;
            const root = document.body || document.documentElement;
            if (!root) {
                document.addEventListener('DOMContentLoaded', startPresenceObserver, { once: true });
                return;
            }
            presenceRootObserver.observe(root, { childList: true, subtree: true });
            observePresenceRoots();
            presenceInterval = window.setInterval(() => sendPresenceUpdate(), 15000);
        };
        const stopPresenceObserver = () => {
            presenceRootObserver.disconnect();
            presenceObserver.disconnect();
            clearTimeout(presenceUpdateTimer);
            if (presenceInterval !== null) {
                clearInterval(presenceInterval);
                presenceInterval = null;
            }
            presenceObservedRoots = [];
        };
        const setOpen = open => {
            panel.classList.toggle('open', open);
            scrim.classList.toggle('open', open);
        };
        const setLibraryOpen = open => {
            const persistent = settings.theme === 'riot-static' && window.innerWidth > 720;
            const shouldOpen = persistent || open;
            libraryPanel.classList.toggle('open', shouldOpen);
            libraryLauncher.classList.toggle('hidden', shouldOpen);
            libraryLauncher.setAttribute('aria-expanded', String(shouldOpen));
            if (shouldOpen) setOpen(false);
        };
        window.matchMedia('(max-width: 720px)').addEventListener('change', event => {
            setLibraryOpen(!event.matches);
        });
        const setAccent = color => {
            if (!/^#[0-9a-f]{6}$/i.test(color)) return;
            host.style.setProperty('--accent', color);
            document.documentElement.style.setProperty('--rustcloud-custom-accent', color);
            colorPicker.value = color;
            swatches.forEach(button => button.classList.toggle('active', button.dataset.color === color));
            settings.accent_color = color;
            saveUiPreferences();
            post({ type: 'accent', color });
        };
        const applyTheme = () => {
            settings.theme = 'riot-static';
            document.documentElement.dataset.rustcloudTheme = settings.theme;
            host.dataset.theme = settings.theme;
            themeStyle.disabled = false;
            setLibraryOpen(window.innerWidth > 720);
            updateStationNavigation();
            observeStationPlayerHeight();
            updateStationTrack();
            saveUiPreferences();
            post({ type: 'theme', name: settings.theme });
        };
        const showLibraryMessage = message => {
            playlistItemsElement.replaceChildren();
            const empty = document.createElement('div');
            empty.className = 'library-empty';
            empty.textContent = message;
            playlistItemsElement.appendChild(empty);
        };
        const navigateSoundCloud = href => {
            let url;
            try {
                url = new URL(href, window.location.origin);
            } catch (error) {
                console.warn('[zodiac] Invalid navigation URL:', error);
                libraryStatus.textContent = 'Could not open this page.';
                return;
            }
            if (url.origin !== window.location.origin || url.pathname.startsWith('//')) {
                console.warn('[zodiac] Refusing navigation outside SoundCloud:', url.href);
                libraryStatus.textContent = 'Could not open this page.';
                return;
            }
            if (url.href === window.location.href) return;

            const link = document.createElement('a');
            // SoundCloud's router intercepts relative links, not absolute URLs.
            link.href = `${url.pathname}${url.search}${url.hash}`;
            link.hidden = true;
            document.body.appendChild(link);
            const click = new MouseEvent('click', { bubbles: true, cancelable: true, button: 0 });
            let reachedWindow = false;
            let handled = false;
            const preventReload = event => {
                if (event !== click) return;
                reachedWindow = true;
                handled = event.defaultPrevented;
                event.preventDefault();
            };
            window.addEventListener('click', preventReload);
            link.dispatchEvent(click);
            window.removeEventListener('click', preventReload);
            link.remove();
            if (!(reachedWindow ? handled : click.defaultPrevented)) {
                console.warn('[zodiac] SoundCloud did not handle in-page navigation:', url.href);
                libraryStatus.textContent = 'Could not open this page without stopping playback.';
            }
        };
        const sendLibrary = () => post({
            type: 'librarySnapshot',
            items: libraryItems.map(item => ({
                title: item.title, url: item.url, artwork: item.artwork || '',
                pinned: pinnedPlaylistUrls.has(item.url), kind:item.kind
            })),
            sidebar: {
                compact:host.dataset.libraryCompact === 'true',
                query:librarySearch.value,
                collapsed:[...collapsedLibraryGroups],
                status:libraryStatus.textContent,
                scrollbar:Math.max(0, window.innerWidth - document.documentElement.clientWidth)
            }
        });
        window.__RUSTCLOUD_SEND_LIBRARY__ = sendLibrary;
        window.addEventListener('resize', sendLibrary);
        window.__RUSTCLOUD_SIDEBAR_ACTION__ = (action, value) => {
            if (action === 'compact') {
                if ((host.dataset.libraryCompact === 'true') !== (value === 'true')) {
                    root.getElementById('library-compact').click();
                }
            } else if (action === 'search') {
                librarySearch.value = value;
                renderLibrary();
            } else if (action === 'group' && ['pinned', 'created', 'saved'].includes(value)) {
                if (collapsedLibraryGroups.has(value)) collapsedLibraryGroups.delete(value);
                else collapsedLibraryGroups.add(value);
                renderLibrary();
            } else if (action === 'refresh') {
                libraryRefresh.click();
            }
        };
        new MutationObserver(sendLibrary).observe(libraryStatus, { childList:true, characterData:true, subtree:true });
        window.__RUSTCLOUD_NAVIGATE__ = route => {
            if (['/discover', '/you/stream', '/you/likes'].includes(route)) navigateSoundCloud(route);
        };
        window.__RUSTCLOUD_OPEN_PLAYLIST__ = url => {
            if (libraryItems.some(item => item.url === url)) navigateSoundCloud(url);
        };
        window.__RUSTCLOUD_SET_PLAYLIST_PIN__ = (url, pinned) => {
            if (!libraryItems.some(item => item.url === url)) return;
            if (pinned) pinnedPlaylistUrls.add(url); else pinnedPlaylistUrls.delete(url);
            try {
                localStorage.setItem(playlistPinsKey, JSON.stringify([...pinnedPlaylistUrls]));
            } catch (error) {
                console.warn('[zodiac] Could not save pinned playlists:', error);
            }
            renderLibrary();
        };
        root.getElementById('station-search-form').addEventListener('submit', event => {
            event.preventDefault();
            const query = stationSearch.value.trim();
            if (!query) {
                stationSearch.focus();
                return;
            }
            navigateSoundCloud(`/search?${new URLSearchParams({ q: query })}`);
        });
        stationNavLinks.forEach(link => link.addEventListener('click', event => {
            if (event.defaultPrevented || event.button !== 0 ||
                event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
            event.preventDefault();
            navigateSoundCloud(link.href);
        }));
        const renderLibrary = () => {
            sendLibrary();
            const query = librarySearch.value.trim().toLocaleLowerCase();
            const filtered = libraryItems.filter(item => item.title.toLocaleLowerCase().includes(query));
            playlistItemsElement.replaceChildren();

            const pinned = filtered.filter(item => pinnedPlaylistUrls.has(item.url));
            const groups = [
                ['pinned', 'Pinned', pinned],
                ['created', 'Your playlists', filtered.filter(item =>
                    item.kind === 'created' && !pinnedPlaylistUrls.has(item.url)
                )],
                ['saved', 'Liked playlists', filtered.filter(item =>
                    item.kind === 'saved' && !pinnedPlaylistUrls.has(item.url)
                )]
            ];

            for (const [kind, label, items] of groups) {
                if (!items.length) continue;

                const group = document.createElement('section');
                group.className = 'library-group';
                const heading = document.createElement('button');
                heading.type = 'button';
                heading.className = 'library-group-title';
                const collapsed = collapsedLibraryGroups.has(kind);
                heading.textContent = `${collapsed ? '›' : '⌄'} ${label} (${items.length})`;
                heading.setAttribute('aria-expanded', String(!collapsed));
                heading.addEventListener('click', () => {
                    if (collapsedLibraryGroups.has(kind)) collapsedLibraryGroups.delete(kind);
                    else collapsedLibraryGroups.add(kind);
                    renderLibrary();
                });
                group.appendChild(heading);

                for (const item of items) {
                    if (collapsed) break;
                    const row = document.createElement('div');
                    row.className = 'library-item-row';
                    const button = document.createElement('button');
                    button.className = 'library-item';
                    button.type = 'button';
                    button.setAttribute('aria-label', `Open playlist ${item.title}`);
                    if (item.artwork) {
                        const image = document.createElement('img');
                        image.src = item.artwork;
                        image.alt = '';
                        image.loading = 'lazy';
                        image.referrerPolicy = 'no-referrer';
                        button.appendChild(image);
                    } else {
                        const placeholder = document.createElement('span');
                        placeholder.className = 'library-art-placeholder';
                        placeholder.setAttribute('aria-hidden', 'true');
                        placeholder.textContent = '♫';
                        button.appendChild(placeholder);
                    }

                    const title = document.createElement('span');
                    title.className = 'library-item-title';
                    title.textContent = item.title;
                    button.appendChild(title);
                    button.addEventListener('click', () => navigateSoundCloud(item.url));
                    row.appendChild(button);

                    const pin = document.createElement('button');
                    pin.className = 'library-pin';
                    pin.type = 'button';
                    pin.classList.toggle('pinned', pinnedPlaylistUrls.has(item.url));
                    pin.setAttribute('aria-pressed', String(pinnedPlaylistUrls.has(item.url)));
                    pin.title = pinnedPlaylistUrls.has(item.url) ? 'Unpin playlist' : 'Pin playlist';
                    pin.setAttribute('aria-label',
                        `${pinnedPlaylistUrls.has(item.url) ? 'Unpin' : 'Pin'} playlist ${item.title}`
                    );
                    pin.addEventListener('click', event => {
                        event.stopPropagation();
                        if (pinnedPlaylistUrls.has(item.url)) {
                            pinnedPlaylistUrls.delete(item.url);
                        } else {
                            pinnedPlaylistUrls.add(item.url);
                        }
                        try {
                            localStorage.setItem(playlistPinsKey,
                                JSON.stringify([...pinnedPlaylistUrls])
                            );
                        } catch (error) {
                            console.warn('[zodiac] Could not save pinned playlists:', error);
                        }
                        renderLibrary();
                    });
                    row.appendChild(pin);
                    group.appendChild(row);
                }
                playlistItemsElement.appendChild(group);
            }

            if (!filtered.length) {
                showLibraryMessage(query ? 'No playlists match that search.' : 'No playlists were found. Make sure you’re signed in and refresh.');
            }
        };
        const scrapePlaylistPage = (path, kind) => new Promise(resolve => {
            const frame = document.createElement('iframe');
            frame.title = 'zodiac playlist library source';
            frame.style.cssText =
                'position:fixed;left:-10000px;top:0;width:1280px;height:900px;opacity:0;' +
                'pointer-events:none;border:0;';

            const startedAt = Date.now();
            let interval = null;
            let timeout = null;
            let stableTicks = 0;
            let previousCount = 0;
            let clickedPlaylistTab = false;
            let finished = false;
            const finish = items => {
                if (finished) return;
                finished = true;
                if (interval !== null) clearInterval(interval);
                if (timeout !== null) clearTimeout(timeout);
                frame.remove();
                resolve(items);
            };
            const readItems = doc => {
                const results = new Map();
                const artworkByUrl = new Map();
                for (const script of doc.querySelectorAll('script')) {
                    const source = script.textContent || '';
                    if (!source.includes('/sets/') || !source.includes('artwork_url')) continue;
                    try {
                        const collect = value => {
                            if (!value || typeof value !== 'object') return;
                            if (Array.isArray(value)) {
                                value.forEach(collect);
                                return;
                            }
                            if (typeof value.permalink_url === 'string' &&
                                typeof value.artwork_url === 'string' &&
                                value.permalink_url.includes('/sets/')) {
                                try {
                                    const url = new URL(value.permalink_url, doc.location.href);
                                    artworkByUrl.set(
                                        `${url.origin}${url.pathname.replace(/\/$/, '')}`,
                                        value.artwork_url
                                    );
                                } catch (_) {}
                            }
                            Object.values(value).forEach(collect);
                        };
                        collect(JSON.parse(source));
                    } catch (_) {
                        const permalinkMatches = [
                            ...source.matchAll(/["'](?:permalink_url|url)["']\s*:\s*["']([^"']*\/sets\/[^"']+)["']/g)
                        ];
                        for (const match of permalinkMatches) {
                            const nearby = source.slice(
                                Math.max(0, match.index - 100),
                                Math.min(source.length, match.index + 1500)
                            );
                            const artworkMatch = nearby.match(/["']artwork_url["']\s*:\s*["']([^"']+)["']/);
                            if (!artworkMatch) continue;
                            try {
                                const url = new URL(match[1], doc.location.href);
                                artworkByUrl.set(
                                    `${url.origin}${url.pathname.replace(/\/$/, '')}`,
                                    artworkMatch[1]
                                );
                            } catch (_) {}
                        }
                    }
                }
                for (const link of doc.querySelectorAll('a[href]')) {
                    let url;
                    try {
                        url = new URL(link.href, doc.location.href);
                    } catch (_) {
                        continue;
                    }
                    const segments = url.pathname.split('/').filter(Boolean);
                    const setsIndex = segments.indexOf('sets');
                    if (url.origin !== window.location.origin ||
                        setsIndex < 1 || setsIndex !== segments.length - 2) continue;

                    const image = link.querySelector('img');
                    const heading = link.querySelector('h2,h3,[class*="title"]');
                    const title = [
                        heading && heading.textContent,
                        link.getAttribute('aria-label'),
                        link.textContent,
                        image && image.alt
                    ].map(value => (value || '').trim()).find(Boolean) || '';
                    const key = `${url.origin}${url.pathname.replace(/\/$/, '')}`;
                    if (!title || results.has(key)) continue;
                    let artwork = '';
                    const row = link.closest('.soundList__item, .userStreamItem, li, article') || link;
                    const candidates = [
                        link.querySelector('img[src], img[data-src], img[srcset], picture source[srcset]'),
                        row.querySelector('img[src], img[data-src], img[srcset], picture source[srcset]'),
                        ...row.querySelectorAll('[style*="background-image"]')
                    ];
                    artwork = artworkByUrl.get(key) || '';
                    for (const candidate of candidates) {
                        if (artwork) break;
                        if (!candidate) continue;
                        if (candidate.matches && candidate.matches('source')) {
                            artwork = candidate.srcset || candidate.getAttribute('srcset') || '';
                        } else if (candidate.style && candidate.style.backgroundImage) {
                            const match = candidate.style.backgroundImage.match(/url\(["']?([^"')]+)["']?\)/);
                            artwork = match ? match[1] : '';
                        } else {
                            artwork =
                                candidate.currentSrc ||
                                candidate.dataset.src ||
                                candidate.src ||
                                candidate.getAttribute('srcset') ||
                                '';
                            if (artwork.includes(',')) artwork = artwork.split(',')[0].trim().split(/\s+/)[0];
                        }
                        if (artwork) break;
                    }
                    results.set(key, {
                        kind,
                        title,
                        url: key,
                        artwork: artwork && artwork.startsWith('https://') ? artwork : ''
                    });
                }
                return [...results.values()];
            };

            const poll = () => {
                if (finished) return;
                if (Date.now() - startedAt > 25000) {
                    finish([]);
                    return;
                }

                try {
                    const doc = frame.contentDocument;
                    if (!doc || !doc.documentElement) return;
                    const elapsed = Date.now() - startedAt;

                    if (kind === 'saved' && !clickedPlaylistTab && elapsed > 3500) {
                        const playlistTab = [...doc.querySelectorAll('a,button,[role="tab"]')]
                            .find(element => /^(playlists?|albums)$/i.test(
                                (element.getAttribute('aria-label') || element.textContent || '').trim()
                            ));
                        if (playlistTab) {
                            clickedPlaylistTab = true;
                            playlistTab.click();
                            previousCount = 0;
                            stableTicks = 0;
                            return;
                        }
                        if (elapsed > 12000) clickedPlaylistTab = true;
                    }

                    const items = readItems(doc);
                    const count = items.length;
                    if (count > previousCount) {
                        previousCount = count;
                        stableTicks = 0;
                    } else if (elapsed > 6000) {
                        stableTicks++;
                    }

                    const scroller = doc.scrollingElement || doc.documentElement;
                    frame.contentWindow.scrollTo(0, scroller.scrollHeight);
                    if (stableTicks >= 6) finish(items);
                } catch (error) {
                    console.warn(`[zodiac] Could not read ${kind} playlists:`, error);
                    finish([]);
                }
            };

            frame.addEventListener('load', () => {
                if (interval === null) interval = window.setInterval(poll, 500);
            });
            frame.addEventListener('error', () => finish([]), { once: true });
            frame.src = new URL(path, window.location.origin).href;
            document.documentElement.appendChild(frame);
            timeout = window.setTimeout(() => finish([]), 26000);
        });
        const playlistCacheKey = 'rustcloud.playlist-library.v1';
        const readPlaylistCache = () => {
            try {
                const cached = JSON.parse(localStorage.getItem(playlistCacheKey) || 'null');
                if (!Array.isArray(cached)) return [];
                return cached.filter(item => {
                    if (!item || typeof item.title !== 'string' ||
                        typeof item.url !== 'string' ||
                        !['created', 'saved'].includes(item.kind)) return false;
                    try {
                        const url = new URL(item.url, window.location.origin);
                        return url.origin === window.location.origin &&
                            /\/[^/]+\/sets\/[^/]+/.test(url.pathname);
                    } catch (_) {
                        return false;
                    }
                }).map(item => ({
                    kind: item.kind,
                    title: item.title,
                    url: item.url,
                    artwork: isUsablePlaylistArtwork(normalizeArtworkUrl(item.artwork))
                        ? normalizeArtworkUrl(item.artwork)
                        : ''
                }));
            } catch (error) {
                console.warn('[zodiac] Could not read the playlist cache:', error);
                return [];
            }
        };
        const normalizeArtworkUrl = value => {
            if (typeof value !== 'string') return '';
            let url = value.trim().replace(/^http:\/\//, 'https://');
            if (!url.startsWith('https://')) return '';
            if (url.includes('i1.sndcdn.com')) {
                url = url.replace(/-(?:large|t\d+x\d+|crop|original)\.(?:jpg|png|jpeg)(?:\?.*)?$/i,
                    '-t500x500.jpg');
            }
            return url;
        };
        const isUsablePlaylistArtwork = value => {
            if (!value || typeof value !== 'string') return false;
            try {
                const url = new URL(normalizeArtworkUrl(value));
                return url.protocol === 'https:' &&
                    (url.hostname === 'i1.sndcdn.com' || url.hostname.endsWith('.sndcdn.com'));
            } catch (_) {
                return false;
            }
        };
        const findArtworkInHtml = html => {
            if (!html) return '';
            const parsed = new DOMParser().parseFromString(html, 'text/html');
            const meta = [
                parsed.querySelector('meta[property="og:image"]'),
                parsed.querySelector('meta[name="twitter:image"]'),
                parsed.querySelector('meta[name="twitter:image:src"]')
            ].find(element => element && element.content);
            if (meta) {
                const artwork = normalizeArtworkUrl(meta.content);
                if (isUsablePlaylistArtwork(artwork)) return artwork;
            }
            for (const script of parsed.querySelectorAll('script')) {
                const source = script.textContent || '';
                const matches = [
                    ...source.matchAll(/["'](?:artwork_url|image)["']\s*:\s*["']([^"']+)["']/g),
                    ...source.matchAll(/(?:artwork_url|image)["']?\s*[:=]\s*["']([^"']+)["']/g)
                ];
                for (const match of matches) {
                    const artwork = normalizeArtworkUrl(
                        match[1].replace(/\\u0026/g, '&').replace(/\\\//g, '/')
                    );
                    if (isUsablePlaylistArtwork(artwork)) return artwork;
                }
            }
            return '';
        };
        const fetchPlaylistArtwork = async item => {
            try {
                const response = await fetch(item.url, {
                    credentials: 'include',
                    headers: { 'Accept': 'text/html' }
                });
                if (response.ok) {
                    const html = await response.text();
                    const artwork = findArtworkInHtml(html);
                    if (artwork) return artwork;

                    const clientIds = [
                        ...html.matchAll(/["']client_id["']\s*:\s*["']([A-Za-z0-9]+)["']/g),
                        ...html.matchAll(/\bclient_id=([A-Za-z0-9]{32})/g)
                    ].map(match => match[1]);
                    let clientId = clientIds.find(Boolean);
                    if (!clientId) {
                        const scriptUrls = [
                            ...html.matchAll(/<script[^>]+src=["']([^"']+\.js[^"']*)["']/gi)
                        ].map(match => new URL(match[1], item.url).href)
                            .slice(-12);
                        for (const scriptUrl of scriptUrls) {
                            try {
                                const scriptResponse = await fetch(scriptUrl, {
                                    credentials: 'omit',
                                    headers: { 'Accept': 'application/javascript' }
                                });
                                if (!scriptResponse.ok) continue;
                                const scriptSource = await scriptResponse.text();
                                clientId = [
                                    ...scriptSource.matchAll(/client_id["']?\s*[:=]\s*["']([A-Za-z0-9]+)["']/g)
                                ].map(match => match[1]).find(Boolean);
                                if (clientId) break;
                            } catch (_) {}
                        }
                    }
                    if (clientId) {
                        const apiResponse = await fetch(
                            `https://api-v2.soundcloud.com/resolve?url=${encodeURIComponent(item.url)}&client_id=${encodeURIComponent(clientId)}`,
                            { credentials: 'omit', headers: { 'Accept': 'application/json' } }
                        );
                        if (apiResponse.ok) {
                            const playlist = await apiResponse.json();
                            const artwork = normalizeArtworkUrl(
                                playlist.artwork_url || playlist.avatar_url
                            );
                            if (isUsablePlaylistArtwork(artwork)) return artwork;
                        }
                    }
                }
            } catch (error) {
                console.warn(`[zodiac] Could not read artwork for ${item.title}:`, error);
            }
            return '';
        };
        const hydratePlaylistArtwork = async items => Promise.all(items.map(async item => {
            if (isUsablePlaylistArtwork(normalizeArtworkUrl(item.artwork))) {
                return {
                    ...item,
                    artwork: normalizeArtworkUrl(item.artwork)
                };
            }
            const artwork = await fetchPlaylistArtwork(item);
            return artwork ? { ...item, artwork } : item;
        }));
        const loadLibrary = () => {
            if (libraryLoadPromise) return libraryLoadPromise;

            libraryStatus.textContent = libraryItems.length ? 'Refreshing playlists…' : '';
            if (!libraryItems.length) showLibraryMessage('Loading your playlists…');
            libraryRefresh.disabled = true;
            libraryRefresh.classList.add('refreshing');
            libraryLoadPromise = Promise.all([
                scrapePlaylistPage('/you/sets', 'created'),
                scrapePlaylistPage('/you/likes', 'saved')
            ]).then(async ([created, saved]) => {
                const createdUrls = new Set(created.map(item => item.url));
                const previousByUrl = new Map(libraryItems.map(item => [item.url, item]));
                const scrapedItems = [
                    ...created,
                    ...saved.filter(item => !createdUrls.has(item.url))
                ].map(item => {
                    const previous = previousByUrl.get(item.url);
                    if (isUsablePlaylistArtwork(normalizeArtworkUrl(item.artwork))) return item;
                    if (previous && isUsablePlaylistArtwork(normalizeArtworkUrl(previous.artwork))) {
                        return {
                            ...item,
                            artwork: normalizeArtworkUrl(previous.artwork)
                        };
                    }
                    return { ...item, artwork: '' };
                });
                libraryItems = await hydratePlaylistArtwork(scrapedItems);
                try {
                    localStorage.setItem(playlistCacheKey, JSON.stringify(libraryItems));
                } catch (error) {
                    console.warn('[zodiac] Could not save the playlist cache:', error);
                }
                renderLibrary();
                libraryStatus.textContent = 'Playlists refreshed.';
            }).catch(error => {
                console.error('[zodiac] Could not load your playlist library:', error);
                libraryStatus.textContent = libraryItems.length
                    ? 'Refresh failed; showing the saved list.'
                    : 'Refresh failed. Check your connection and try again.';
                if (!libraryItems.length) showLibraryMessage('No playlists loaded. Press refresh to try again.');
            }).finally(() => {
                libraryLoadPromise = null;
                libraryRefresh.disabled = false;
                libraryRefresh.classList.remove('refreshing');
            });
            return libraryLoadPromise;
        };

        adblock.checked = settings.ad_block_enabled !== false;
        coverGlow.checked = settings.cover_glow_enabled === true;
        galaxyMotion.checked = settings.galaxy_motion_enabled !== false;
        galaxyIntensity.value = settings.galaxy_intensity;
        galaxyIntensityValue.textContent = `${settings.galaxy_intensity}%`;
        fullPlaylistShuffle.checked = settings.full_playlist_shuffle_enabled === true;
        discordRichPresence.checked = settings.discord_rich_presence_enabled !== false;
        colorPicker.value = settings.accent_color;
        swatches.forEach(button => {
            button.style.background = button.dataset.color;
            button.addEventListener('click', () => setAccent(button.dataset.color));
        });
        setAccent(settings.accent_color);
        applyTheme();
        libraryItems = readPlaylistCache();
        if (libraryItems.length) {
            hydratePlaylistArtwork(libraryItems).then(hydrated => {
                libraryItems = hydrated;
                try {
                    localStorage.setItem(playlistCacheKey, JSON.stringify(libraryItems));
                } catch (error) {
                    console.warn('[zodiac] Could not save hydrated playlist artwork:', error);
                }
                if (libraryPanel.classList.contains('open')) renderLibrary();
            });
        }
        try {
            const pinned = JSON.parse(localStorage.getItem(playlistPinsKey) || '[]');
            if (Array.isArray(pinned)) {
                pinnedPlaylistUrls = new Set(pinned.filter(url =>
                    typeof url === 'string' &&
                    /^https:\/\/soundcloud\.com\/[^/]+\/sets\/[^/]+/.test(url)
                ));
            }
        } catch (error) {
            console.warn('[zodiac] Could not read pinned playlists:', error);
        }
        if (libraryItems.length) renderLibrary(); else sendLibrary();
        libraryLauncher.addEventListener('click', () => {
            setLibraryOpen(!libraryPanel.classList.contains('open'));
        });
        libraryClose.addEventListener('click', () => setLibraryOpen(false));
        libraryRefresh.addEventListener('click', loadLibrary);
        librarySearch.addEventListener('input', renderLibrary);
        if (settings.theme === 'riot-static' && !libraryItems.length) loadLibrary();
        document.addEventListener('pointerdown', event => {
            if (!libraryPanel.classList.contains('open')) return;
            if (settings.theme === 'riot-static' && window.innerWidth > 720) return;
            if (!event.composedPath().includes(host)) setLibraryOpen(false);
        }, true);
        root.getElementById('close').addEventListener('click', () => setOpen(false));
        scrim.addEventListener('click', () => setOpen(false));
        adblock.addEventListener('change', () => {
            settings.ad_block_enabled = adblock.checked;
            post({ type: 'adblock', enabled: adblock.checked });
        });
        const getArtworkUrl = () => {
            const artwork = document.querySelector('.playbackSoundBadge__avatar .image__lightOutline span');
            const background = artwork && (
                artwork.style.backgroundImage || getComputedStyle(artwork).backgroundImage
            );
            if (background && background !== 'none') {
                const url = background
                    .replace(/^url\((['"]?)/, '')
                    .replace(/(['"]?)\)$/, '');
                if (url.startsWith('https://')) return url;
            }
            const image = document.querySelector('.playbackSoundBadge__avatar img');
            return image && (image.currentSrc || image.src).startsWith('https://')
                ? (image.currentSrc || image.src)
                : '';
        };
        const updateArtworkGlow = () => {
            if (!settings.cover_glow_enabled) {
                artworkGeneration++;
                artGlowLayers.forEach(layer => { layer.style.opacity = '0'; });
                return;
            }
            const artworkUrl = getArtworkUrl();
            if (!artworkUrl) {
                artworkGeneration++;
                lastArtworkUrl = '';
                artGlowLayers.forEach(layer => { layer.style.opacity = '0'; });
                return;
            }
            if (artworkUrl === lastArtworkUrl && Number(artGlowLayers[activeGlowIndex].style.opacity) > 0) return;

            lastArtworkUrl = artworkUrl;
            const generation = ++artworkGeneration;
            const previousGlow = artGlowLayers[activeGlowIndex];
            const nextGlowIndex = 1 - activeGlowIndex;
            const nextGlow = artGlowLayers[nextGlowIndex];
            const safeUrl = artworkUrl.replace(/["\\]/g, '\\$&');
            nextGlow.style.opacity = '0';
            nextGlow.style.backgroundImage =
                `radial-gradient(ellipse at center, transparent 22%, #101014a8 100%), url("${safeUrl}")`;

            const artworkImage = new Image();
            artworkImage.onload = () => {
                if (!settings.cover_glow_enabled || generation !== artworkGeneration) return;
                requestAnimationFrame(() => {
                    if (!settings.cover_glow_enabled || generation !== artworkGeneration) return;
                    nextGlow.style.opacity = '0.24';
                    previousGlow.style.opacity = '0';
                    activeGlowIndex = nextGlowIndex;
                });
            };
            artworkImage.src = artworkUrl;
        };
        const originalPlayingTitleStyles = new WeakMap();
        const isSoundCloudOrange = color => {
            const match = color.match(/^rgba?\((\d+),\s*(\d+),\s*(\d+)/i);
            return match &&
                Number(match[1]) >= 245 &&
                Number(match[2]) >= 55 && Number(match[2]) <= 115 &&
                Number(match[3]) <= 12;
        };
        const syncPlayingTrackTheme = () => {
            const previousTitles = [
                ...document.querySelectorAll('.soundTitle__title[data-rustcloud-playing="true"]')
            ];
            for (const title of previousTitles) {
                const originalStyle = originalPlayingTitleStyles.get(title);
                if (originalStyle) {
                    if (originalStyle.color) {
                        title.style.setProperty('color', originalStyle.color, originalStyle.colorPriority);
                    } else {
                        title.style.removeProperty('color');
                    }
                    if (originalStyle.textShadow) {
                        title.style.setProperty(
                            'text-shadow',
                            originalStyle.textShadow,
                            originalStyle.textShadowPriority
                        );
                    } else {
                        title.style.removeProperty('text-shadow');
                    }
                    originalPlayingTitleStyles.delete(title);
                }
                title.removeAttribute('data-rustcloud-playing');
            }
            document.querySelectorAll('.soundList__item[data-rustcloud-playing="true"]')
                .forEach(item => item.removeAttribute('data-rustcloud-playing'));

            const badgeTitle = document.querySelector('.playbackSoundBadge__title');
            const badgeLink = badgeTitle && (
                badgeTitle.matches('a[href]') ? badgeTitle : badgeTitle.closest('a[href]')
            );
            let currentUrl = '';
            try {
                if (badgeLink) {
                    currentUrl = new URL(badgeLink.href, window.location.origin).pathname
                        .replace(/\/+$/, '').toLocaleLowerCase();
                }
            } catch (_) {}
            const currentTitle = badgeTitle
                ? badgeTitle.textContent.trim().replace(/\s+/g, ' ').toLocaleLowerCase()
                : '';
            const titleElements = [...document.querySelectorAll('.soundTitle__title')];
            const currentUrlMatches = currentUrl
                ? titleElements.filter(element => {
                    const link = element.matches('a[href]')
                        ? element
                        : element.closest('a[href]') || element.querySelector('a[href]');
                    if (!link) return false;
                    try {
                        return new URL(link.href, window.location.origin).pathname
                            .replace(/\/+$/, '').toLocaleLowerCase() === currentUrl;
                    } catch (_) {
                        return false;
                    }
                })
                : [];
            let matchingTitles = currentUrlMatches.length
                ? currentUrlMatches
                : currentTitle
                    ? titleElements.filter(element =>
                        element.textContent.trim().replace(/\s+/g, ' ').toLocaleLowerCase() === currentTitle
                    )
                    : [];
            if (!matchingTitles.length) {
                const orangeTitles = titleElements.filter(element =>
                    isSoundCloudOrange(getComputedStyle(element).color)
                );
                const activeRows = orangeTitles.filter(element => {
                    const row = element.closest('.soundList__item');
                    return row && (
                        row.classList.contains('playing') ||
                        row.classList.contains('sc-pause') ||
                        row.classList.contains('soundList__item--playing')
                    );
                });
                matchingTitles = activeRows.length ? activeRows : orangeTitles.slice(0, 1);
            }

            for (const title of matchingTitles) {
                originalPlayingTitleStyles.set(title, {
                    color: title.style.getPropertyValue('color'),
                    colorPriority: title.style.getPropertyPriority('color'),
                    textShadow: title.style.getPropertyValue('text-shadow'),
                    textShadowPriority: title.style.getPropertyPriority('text-shadow')
                });
                title.setAttribute('data-rustcloud-playing', 'true');
                title.style.setProperty('color', 'var(--rustcloud-accent)', 'important');
                title.style.setProperty('text-shadow', '0 0 9px var(--rustcloud-glow-soft)');
                title.closest('.soundList__item')
                    ?.setAttribute('data-rustcloud-playing', 'true');
            }
        };
        let playingTrackObserver = null;
        let playingTrackUpdateScheduled = false;
        const schedulePlayingTrackThemeSync = () => {
            if (playingTrackUpdateScheduled) return;
            playingTrackUpdateScheduled = true;
            requestAnimationFrame(() => {
                playingTrackUpdateScheduled = false;
                syncPlayingTrackTheme();
            });
        };
        const observePlayingTrack = () => {
            const root = document.body || document.documentElement;
            if (!root) {
                document.addEventListener('DOMContentLoaded', observePlayingTrack, { once: true });
                return;
            }
            if (!playingTrackObserver) {
                playingTrackObserver = new MutationObserver(schedulePlayingTrackThemeSync);
            }
            playingTrackObserver.disconnect();
            playingTrackObserver.observe(root, {
                attributes: true,
                attributeFilter: ['class', 'href'],
                childList: true,
                subtree: true
            });
            syncPlayingTrackTheme();
        };
        const scheduleArtworkGlowUpdate = () => {
            if (artworkUpdateScheduled) return;
            artworkUpdateScheduled = true;
            requestAnimationFrame(() => {
                artworkUpdateScheduled = false;
                updateArtworkGlow();
            });
        };
        const observeArtwork = () => {
            if (!settings.cover_glow_enabled) {
                if (artworkObserver) artworkObserver.disconnect();
                observedArtworkNode = null;
                return;
            }
            const artworkNode = document.querySelector('.playbackSoundBadge__avatar');
            if (artworkNode === observedArtworkNode) return;
            if (artworkObserver) artworkObserver.disconnect();
            observedArtworkNode = artworkNode;
            if (artworkNode) {
                artworkObserver = new MutationObserver(scheduleArtworkGlowUpdate);
                artworkObserver.observe(artworkNode, {
                    attributes: true,
                    attributeFilter: ['style', 'src'],
                    childList: true,
                    subtree: true
                });
            }
            scheduleArtworkGlowUpdate();
        };
        artworkObserver = new MutationObserver(scheduleArtworkGlowUpdate);
        artworkRootObserver = new MutationObserver(() => {
            observeArtwork();
        });
        const observeArtworkRoot = () => {
            if (!settings.cover_glow_enabled) {
                artworkRootObserver.disconnect();
                if (artworkObserver) artworkObserver.disconnect();
                observedArtworkNode = null;
                return;
            }
            const root = document.body || document.documentElement;
            if (root) {
                artworkRootObserver.disconnect();
                artworkRootObserver.observe(root, { childList: true, subtree: true });
                observeArtwork();
            } else {
                document.addEventListener('DOMContentLoaded', observeArtworkRoot, { once: true });
            }
        };
        galaxyMotion.addEventListener('change', () => {
            settings.galaxy_motion_enabled = galaxyMotion.checked;
            window.__zcloudGalaxySetMotion(galaxyMotion.checked);
            post({ type: 'galaxyMotion', enabled: galaxyMotion.checked });
        });
        galaxyIntensity.addEventListener('input', () => {
            const value = Number(galaxyIntensity.value);
            galaxyIntensityValue.textContent = `${value}%`;
            window.__zcloudGalaxySetIntensity(value);
        });
        galaxyIntensity.addEventListener('change', () => {
            settings.galaxy_intensity = Number(galaxyIntensity.value);
            post({ type: 'galaxyIntensity', value: settings.galaxy_intensity });
        });
        coverGlow.addEventListener('change', () => {
            settings.cover_glow_enabled = coverGlow.checked;
            observeArtworkRoot();
            updateArtworkGlow();
            post({ type: 'coverGlow', enabled: coverGlow.checked });
        });
        fullPlaylistShuffle.addEventListener('change', () => {
            settings.full_playlist_shuffle_enabled = fullPlaylistShuffle.checked;
            post({ type: 'fullPlaylistShuffle', enabled: fullPlaylistShuffle.checked });
            if (fullPlaylistShuffle.checked) installShuffleEnhancement();
        });
        discordRichPresence.addEventListener('change', () => {
            settings.discord_rich_presence_enabled = discordRichPresence.checked;
            post({ type: 'discordRichPresence', enabled: discordRichPresence.checked });
            if (discordRichPresence.checked) {
                lastPresenceIdentity = '';
                startPresenceObserver();
            } else {
                stopPresenceObserver();
            }
        });
        colorPicker.addEventListener('change', () => setAccent(colorPicker.value));
        window.addEventListener('keydown', event => {
            if (event.key === 'F1') {
                event.preventDefault();
                event.stopPropagation();
                toggleSettings();
            } else if (event.key === 'Escape' && (
                panel.classList.contains('open') ||
                (libraryPanel.classList.contains('open') &&
                    !(settings.theme === 'riot-static' && window.innerWidth > 720))
            )) {
                event.preventDefault();
                setOpen(false);
                setLibraryOpen(false);
            }
        }, true);
        observeArtworkRoot();
        updateArtworkGlow();
        observePlayingTrack();
        observeStationPlayback();
        startPresenceObserver();
        installShuffleEnhancement();
    };

    if (document.readyState === 'loading') {
        document.addEventListener('DOMContentLoaded', mount, { once: true });
    } else {
        mount();
    }
})();
"##;

    const DEMO_HTML: &str = r#"<!doctype html>
<meta charset="utf-8">
<title>zodiac blocker check</title>
<style>body{font:16px sans-serif;max-width:42rem;margin:4rem auto;line-height:1.5}</style>
<h1>Request-blocking check</h1>
<p>This page requests an image from <code>ads.soundcloud.com</code> and an audio file
from the observed SoundCloud ad-delivery path.</p>
<p>zodiac should intercept both and show a blocked-request count in F1 Settings, under Ad blocking.
The requests are answered locally; they are not sent to those hosts.</p>
<img src="https://ads.soundcloud.com/rustcloud-block-test.gif" alt="Blocked test request">
<audio controls autoplay src="https://delivery-cdn-cf.adswizz.com/soundcloud_newEnco/ad_test.mp3"></audio>
"#;

    fn page_bounds(window: &Window) -> Rect {
        let size = window.inner_size().to_logical::<u32>(window.scale_factor());
        Rect {
            position: LogicalPosition::new(0, 0).into(),
            size: LogicalSize::new(size.width, size.height).into(),
        }
    }

    fn install_settings_shortcut(
        webview: &WebView,
        event_proxy: EventLoopProxy<UserEvent>,
    ) -> windows::core::Result<()> {
        const VK_F1: u32 = 0x70;

        let controller = webview.controller();
        let handler =
            AcceleratorKeyPressedEventHandler::create(Box::new(move |_controller, args| {
                if let Some(args) = args {
                    let mut virtual_key = 0;
                    if let Err(error) = unsafe { args.VirtualKey(&mut virtual_key) } {
                        eprintln!("Could not read the WebView2 accelerator key: {error}");
                        return Ok(());
                    }
                    if virtual_key != VK_F1 {
                        return Ok(());
                    }

                    let mut key_event_kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                    if let Err(error) = unsafe { args.KeyEventKind(&mut key_event_kind) } {
                        eprintln!("Could not read the WebView2 accelerator event kind: {error}");
                        return Ok(());
                    }
                    if key_event_kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                        && key_event_kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
                    {
                        return Ok(());
                    }

                    let mut key_status = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
                    let first_press = match unsafe { args.PhysicalKeyStatus(&mut key_status) } {
                        Ok(()) => !key_status.WasKeyDown.as_bool(),
                        Err(error) => {
                            eprintln!("Could not read the WebView2 accelerator key state: {error}");
                            true
                        }
                    };
                    if let Err(error) = unsafe { args.SetHandled(true) } {
                        eprintln!("Could not handle the F1 accelerator in WebView2: {error}");
                        return Ok(());
                    }
                    if first_press {
                        if let Err(error) = event_proxy.send_event(UserEvent::ToggleSettings) {
                            eprintln!("Could not send the zodiac settings shortcut: {error}");
                        }
                    }
                }
                Ok(())
            }));
        let mut token = 0;
        unsafe { controller.add_AcceleratorKeyPressed(&handler, &mut token) }
    }

    enum UserEvent {
        RequestBlocked(usize),
        ToggleSettings,
        OpenLocalFiles,
        ShowSoundCloud,
        LocalPlaying,
        LocalCleared,
        LocalReady,
        GalaxyMotionChanged,
        SoundCloudPlaying,
        LibrarySnapshot(Vec<LibraryPlaylist>, SidebarState),
        SidebarAction(String, String),
        OpenPlaylist(String),
        PinPlaylist(String, bool),
        OpenRoute(String),
        OpenSettings,
    }

    struct App {
        window: Option<Window>,
        webview: Option<WebView>,
        local_webview: Option<WebView>,
        web_context: Option<WebContext>,
        local_visible: bool,
        local_active: bool,
        local_ready: bool,
        library_snapshot: Vec<LibraryPlaylist>,
        sidebar_state: SidebarState,
        block_test: bool,
        event_proxy: EventLoopProxy<UserEvent>,
        filter_engine: Arc<RwLock<Engine>>,
        settings: Arc<Mutex<AppSettings>>,
        blocking_enabled: Arc<AtomicBool>,
        presence_sender: Sender<PresenceCommand>,
    }

    fn app_icon() -> Icon {
        let image = image::load_from_memory_with_format(APP_ICON_PNG, image::ImageFormat::Png)
            .expect("The embedded zodiac icon must be a valid PNG")
            .into_rgba8();
        let (width, height) = image.dimensions();
        Icon::from_rgba(image.into_raw(), width, height)
            .expect("The embedded zodiac icon must have valid RGBA dimensions")
    }

    fn legacy_webview_data_directory(executable: &Path) -> Option<PathBuf> {
        let directory = executable.parent()?;
        let current = directory.join("zodiac.exe.WebView2");
        let legacy = directory.join("zcloud.exe.WebView2");
        if !current.exists() && legacy.exists() {
            Some(legacy)
        } else {
            None
        }
    }

    impl App {
        fn update_local_view(&self) {
            let (Some(window), Some(local)) = (&self.window, &self.local_webview) else {
                return;
            };
            let visible = self.local_visible || self.local_active;
            if visible {
                let compact = !self.local_visible;
                let show_local_player = self.local_active;
                let size = window.inner_size().to_logical::<f64>(window.scale_factor());
                let height = if compact {
                    size.height.min(79.0)
                } else if show_local_player {
                    size.height
                } else {
                    (size.height - 79.0).max(1.0)
                };
                let top = if compact { size.height - height } else { 0.0 };
                let bounds = Rect {
                    position: LogicalPosition::new(0.0, top).into(),
                    size: LogicalSize::new(size.width, height).into(),
                };
                if let Err(error) = local.set_bounds(bounds) {
                    eprintln!("Could not resize the local files view: {error}");
                }

                if self.local_ready {
                    match self.settings.lock() {
                        Ok(settings) => match serde_json::to_string(&settings.accent_color) {
                            Ok(color) => {
                                let script = format!(
                                    "window.__zcloudSetView({compact},{show_local_player},{},{top});window.__zcloudSetAccent({color});window.__zcloudGalaxySetMotion({});window.__zcloudGalaxySetIntensity({});",
                                    size.height, settings.galaxy_motion_enabled, settings.galaxy_intensity
                                );
                                if let Err(error) = local.evaluate_script(&script) {
                                    eprintln!("Could not update the local files view: {error}");
                                }
                            }
                            Err(error) => eprintln!("Could not encode the accent color: {error}"),
                        },
                        Err(error) => eprintln!("Could not read the accent color: {error}"),
                    }
                }
            }
            if let Err(error) = local.set_visible(visible) {
                eprintln!("Could not change local files visibility: {error}");
            }
            if !self.local_visible {
                if let Some(webview) = &self.webview {
                    if let Err(error) = webview.evaluate_script("window.__zcloudGalaxySync?.();") {
                        eprintln!("Could not synchronize the galaxy: {error}");
                    }
                }
            }
        }

        fn update_local_library(&self) {
            if !self.local_ready {
                return;
            }
            if let Some(local) = &self.local_webview {
                match (
                    serde_json::to_string(&self.library_snapshot),
                    serde_json::to_string(&self.sidebar_state),
                ) {
                    (Ok(items), Ok(sidebar)) => {
                        if let Err(error) = local.evaluate_script(&format!(
                            "window.__zcloudSetPlaylists({items}, {sidebar});"
                        )) {
                            eprintln!("Could not update the unified library: {error}");
                        }
                    }
                    (Err(error), _) | (_, Err(error)) => {
                        eprintln!("Could not encode the playlist library: {error}")
                    }
                }
            }
        }
    }

    impl ApplicationHandler<UserEvent> for App {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            if self.window.is_some() {
                return;
            }

            let window = match event_loop.create_window(
                Window::default_attributes()
                    .with_title("zodiac")
                    .with_decorations(true)
                    .with_resizable(true)
                    .with_inner_size(LogicalSize::new(1200.0, 800.0))
                    .with_window_icon(Some(app_icon())),
            ) {
                Ok(window) => window,
                Err(error) => {
                    eprintln!("Could not create the application window: {error}");
                    event_loop.exit();
                    return;
                }
            };

            let settings = match self.settings.lock() {
                Ok(settings) => settings.clone(),
                Err(error) => {
                    eprintln!("Could not read zodiac settings: {error}");
                    event_loop.exit();
                    return;
                }
            };
            let initialization_script = match settings_initialization_script(&settings) {
                Ok(script) => script,
                Err(error) => {
                    eprintln!("Could not prepare zodiac settings UI: {error}");
                    event_loop.exit();
                    return;
                }
            };
            let shared_settings = Arc::clone(&self.settings);
            let blocking_enabled = Arc::clone(&self.blocking_enabled);
            let presence_sender = self.presence_sender.clone();
            let settings_event_proxy = self.event_proxy.clone();
            let data_directory = match std::env::current_exe() {
                Ok(executable) => legacy_webview_data_directory(&executable),
                Err(error) => {
                    eprintln!("Could not locate the previous WebView profile: {error}");
                    None
                }
            };
            let mut web_context = WebContext::new(data_directory);
            let webview = match WebViewBuilder::new_with_web_context(&mut web_context)
                .with_initialization_script(initialization_script)
                .with_ipc_handler(move |request| {
                    handle_settings_message(
                        request.body(),
                        &shared_settings,
                        &blocking_enabled,
                        &presence_sender,
                        &settings_event_proxy,
                    );
                })
                .with_url("about:blank")
                .with_bounds(page_bounds(&window))
                .build_as_child(&window)
            {
                Ok(webview) => webview,
                Err(error) => {
                    eprintln!("Could not start WebView2. Install or update the Microsoft Edge WebView2 Runtime: {error}");
                    event_loop.exit();
                    return;
                }
            };
            if let Err(error) = install_settings_shortcut(&webview, self.event_proxy.clone()) {
                eprintln!("Could not install the zodiac F1 shortcut: {error}");
            }

            if let Err(error) = install_blocker(
                &webview,
                self.event_proxy.clone(),
                Arc::clone(&self.filter_engine),
                Arc::clone(&self.blocking_enabled),
            ) {
                eprintln!("Could not enable WebView2 request blocking: {error}");
                event_loop.exit();
                return;
            }

            let local_event_proxy = self.event_proxy.clone();
            let local_webview = match WebViewBuilder::new_with_web_context(&mut web_context)
                .with_initialization_script(format!("{GALAXY_SCRIPT}\n{PAGE_TRANSITION_SCRIPT}"))
                .with_custom_protocol("zcloudfiles".to_string(), |_id, request| {
                    if request.method() == wry::http::Method::GET && request.uri().path() == "/" {
                        wry::http::Response::builder()
                            .header("Content-Type", "text/html; charset=utf-8")
                            .header("Cache-Control", "no-store")
                            .body(std::borrow::Cow::Borrowed(LOCAL_FILES_HTML.as_bytes()))
                            .expect("Valid local files response")
                    } else {
                        wry::http::Response::builder()
                            .status(404)
                            .body(std::borrow::Cow::Borrowed(&[] as &[u8]))
                            .expect("Valid local files error response")
                    }
                })
                .with_navigation_handler(|url| url == LOCAL_FILES_ORIGIN || url == LOCAL_FILES_URL)
                .with_ipc_handler(move |request| {
                    if request.uri().to_string() != LOCAL_FILES_ORIGIN {
                        eprintln!("Ignored local files message from an unexpected origin.");
                        return;
                    }
                    let event = match serde_json::from_str::<LocalFilesMessage>(request.body()) {
                        Ok(LocalFilesMessage::ShowSoundCloud) => UserEvent::ShowSoundCloud,
                        Ok(LocalFilesMessage::Playing) => UserEvent::LocalPlaying,
                        Ok(LocalFilesMessage::Cleared) => UserEvent::LocalCleared,
                        Ok(LocalFilesMessage::Ready) => UserEvent::LocalReady,
                        Ok(LocalFilesMessage::OpenPlaylist { url }) => UserEvent::OpenPlaylist(url),
                        Ok(LocalFilesMessage::PinPlaylist { url, pinned }) => {
                            UserEvent::PinPlaylist(url, pinned)
                        }
                        Ok(LocalFilesMessage::OpenRoute { route }) => UserEvent::OpenRoute(route),
                        Ok(LocalFilesMessage::OpenSettings) => UserEvent::OpenSettings,
                        Ok(LocalFilesMessage::SidebarAction { action, value }) => {
                            let valid = match action.as_str() {
                                "compact" => value == "true" || value == "false",
                                "search" => value.len() <= 2048,
                                "group" => matches!(value.as_str(), "pinned" | "created" | "saved"),
                                "refresh" => value.is_empty(),
                                _ => false,
                            };
                            if !valid {
                                eprintln!("Ignored invalid sidebar action.");
                                return;
                            }
                            UserEvent::SidebarAction(action, value)
                        }
                        Err(error) => {
                            eprintln!("Ignored invalid local files message: {error}");
                            return;
                        }
                    };
                    if let Err(error) = local_event_proxy.send_event(event) {
                        eprintln!("Could not send local files event: {error}");
                    }
                })
                .with_url(LOCAL_FILES_URL)
                .with_visible(false)
                .with_focused(false)
                .with_bounds(page_bounds(&window))
                .build_as_child(&window)
            {
                Ok(webview) => Some(webview),
                Err(error) => {
                    eprintln!("Could not start the local files view: {error}");
                    None
                }
            };

            let navigation = if self.block_test {
                webview.load_html(DEMO_HTML)
            } else {
                webview.load_url(SOUNDCLOUD_HOME_URL)
            };
            if let Err(error) = navigation {
                eprintln!("Could not load the requested page: {error}");
                event_loop.exit();
                return;
            }

            self.window = Some(window);
            self.webview = Some(webview);
            self.local_webview = local_webview;
            self.web_context = Some(web_context);
        }

        fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserEvent) {
            match event {
                UserEvent::RequestBlocked(count) => {
                    if let Some(webview) = &self.webview {
                        let script = format!(
                            "window.__RUSTCLOUD_BLOCKED_COUNT__={count};\
                            if (typeof window.__RUSTCLOUD_RENDER_BLOCKED_COUNT__ === 'function') \
                            window.__RUSTCLOUD_RENDER_BLOCKED_COUNT__();"
                        );
                        if let Err(error) = webview.evaluate_script(&script) {
                            eprintln!("Could not update the ad-blocking counter: {error}");
                        }
                    }
                }
                UserEvent::ToggleSettings => {
                    if let Some(webview) = &self.webview {
                        let script =
                            "if (typeof window.__RUSTCLOUD_TOGGLE_SETTINGS__ === 'function') \
                            window.__RUSTCLOUD_TOGGLE_SETTINGS__();";
                        if let Err(error) = webview.evaluate_script(script) {
                            eprintln!("Could not toggle zodiac settings with F1: {error}");
                        }
                    }
                }
                UserEvent::OpenLocalFiles => {
                    if self.local_webview.is_some() {
                        let was_visible = self.local_visible;
                        self.local_visible = true;
                        self.update_local_view();
                        if !was_visible && self.local_ready {
                            if let Some(local) = &self.local_webview {
                                if let Err(error) = local.evaluate_script(
                                    "window.__zcloudGalaxySync?.();window.__zcloudAnimatePage?.(document.querySelector('main'));",
                                ) {
                                    eprintln!("Could not animate the local library: {error}");
                                }
                            }
                        }
                    }
                    if let Some(local) = &self.local_webview {
                        if let Err(error) = local.focus() {
                            eprintln!("Could not focus local files: {error}");
                        }
                    } else if let Some(webview) = &self.webview {
                        if let Err(error) = webview.evaluate_script(
                            "alert('Local Files could not be opened. Check the zodiac console for details.');",
                        ) {
                            eprintln!("Could not report the local files error: {error}");
                        }
                    }
                }
                UserEvent::ShowSoundCloud => {
                    let was_visible = self.local_visible;
                    self.local_visible = false;
                    self.update_local_view();
                    if let Some(webview) = &self.webview {
                        if was_visible {
                            if let Err(error) = webview.evaluate_script(
                                "window.__zcloudAnimatePage?.(document.querySelector('.l-main'));",
                            ) {
                                eprintln!("Could not animate the SoundCloud page: {error}");
                            }
                        }
                        if let Err(error) = webview.focus() {
                            eprintln!("Could not focus SoundCloud: {error}");
                        }
                    }
                }
                UserEvent::LocalPlaying => {
                    self.local_active = true;
                    if let Some(webview) = &self.webview {
                        let script = "document.querySelector('.playControls__play.playing')?.click();\
                            setTimeout(() => { if (document.querySelector('.playControls__play.playing')) \
                            window.ipc.postMessage(JSON.stringify({type:'soundCloudPlaying'})); }, 500);";
                        if let Err(error) = webview.evaluate_script(script) {
                            eprintln!("Could not pause SoundCloud for local playback: {error}");
                        }
                    }
                    self.update_local_view();
                }
                UserEvent::LocalCleared => {
                    self.local_active = false;
                    self.update_local_view();
                }
                UserEvent::LocalReady => {
                    self.local_ready = true;
                    self.update_local_view();
                    self.update_local_library();
                    if self.local_visible {
                        if let Some(local) = &self.local_webview {
                            if let Err(error) = local.evaluate_script(
                                "window.__zcloudAnimatePage?.(document.querySelector('main'));",
                            ) {
                                eprintln!("Could not animate the local library: {error}");
                            }
                        }
                    }
                    if let Some(webview) = &self.webview {
                        if let Err(error) =
                            webview.evaluate_script("window.__RUSTCLOUD_SEND_LIBRARY__?.();")
                        {
                            eprintln!("Could not request the playlist library: {error}");
                        }
                    }
                }
                UserEvent::GalaxyMotionChanged => self.update_local_view(),
                UserEvent::SoundCloudPlaying => {
                    if self.local_active {
                        if let Some(local) = &self.local_webview {
                            if let Err(error) =
                                local.evaluate_script("window.__zcloudPauseLocal();")
                            {
                                eprintln!("Could not pause local playback: {error}");
                            }
                        }
                        self.local_active = false;
                        self.update_local_view();
                    }
                }
                UserEvent::LibrarySnapshot(items, sidebar) => {
                    self.library_snapshot = items;
                    self.sidebar_state = sidebar;
                    self.update_local_library();
                }
                UserEvent::SidebarAction(action, value) => {
                    if let Some(webview) = &self.webview {
                        match (
                            serde_json::to_string(&action),
                            serde_json::to_string(&value),
                        ) {
                            (Ok(action), Ok(value)) => {
                                let script = format!(
                                    "window.__RUSTCLOUD_SIDEBAR_ACTION__?.({action},{value});"
                                );
                                if let Err(error) = webview.evaluate_script(&script) {
                                    eprintln!("Could not update the SoundCloud sidebar: {error}");
                                }
                            }
                            (Err(error), _) | (_, Err(error)) => {
                                eprintln!("Could not encode sidebar action: {error}")
                            }
                        }
                    }
                }
                UserEvent::OpenPlaylist(url) => {
                    if let Some(webview) = &self.webview {
                        if let Ok(url) = serde_json::to_string(&url) {
                            let script = format!(
                                "if (window.location.href === {url}) \
                                 window.__zcloudAnimatePage?.(document.querySelector('.l-main'));\
                                 window.__RUSTCLOUD_OPEN_PLAYLIST__?.({url});"
                            );
                            if let Err(error) = webview.evaluate_script(&script) {
                                eprintln!("Could not open the playlist: {error}");
                                return;
                            }
                            self.local_visible = false;
                            self.update_local_view();
                            if let Err(error) = webview.focus() {
                                eprintln!("Could not focus SoundCloud: {error}");
                            }
                        }
                    }
                }
                UserEvent::PinPlaylist(url, pinned) => {
                    if let Some(webview) = &self.webview {
                        if let Ok(url) = serde_json::to_string(&url) {
                            let script =
                                format!("window.__RUSTCLOUD_SET_PLAYLIST_PIN__?.({url},{pinned});");
                            if let Err(error) = webview.evaluate_script(&script) {
                                eprintln!("Could not update the playlist pin: {error}");
                            }
                        }
                    }
                }
                UserEvent::OpenRoute(route) => {
                    if !matches!(route.as_str(), "/discover" | "/you/stream" | "/you/likes") {
                        eprintln!("Ignored invalid library navigation route.");
                        return;
                    }
                    if let Some(webview) = &self.webview {
                        if let Ok(route) = serde_json::to_string(&route) {
                            let script = format!(
                                "if (window.location.href === new URL({route}, window.location.href).href) \
                                 window.__zcloudAnimatePage?.(document.querySelector('.l-main'));\
                                 window.__RUSTCLOUD_NAVIGATE__?.({route});"
                            );
                            if let Err(error) = webview.evaluate_script(&script) {
                                eprintln!("Could not navigate SoundCloud: {error}");
                                return;
                            }
                            self.local_visible = false;
                            self.update_local_view();
                            if let Err(error) = webview.focus() {
                                eprintln!("Could not focus SoundCloud: {error}");
                            }
                        }
                    }
                }
                UserEvent::OpenSettings => {
                    self.local_visible = false;
                    self.update_local_view();
                    if let Some(webview) = &self.webview {
                        if let Err(error) =
                            webview.evaluate_script("window.__RUSTCLOUD_TOGGLE_SETTINGS__?.();")
                        {
                            eprintln!("Could not open zodiac settings: {error}");
                        }
                        if let Err(error) = webview.focus() {
                            eprintln!("Could not focus SoundCloud: {error}");
                        }
                    }
                }
            }
        }

        fn window_event(
            &mut self,
            event_loop: &ActiveEventLoop,
            _window_id: WindowId,
            event: WindowEvent,
        ) {
            match event {
                WindowEvent::CloseRequested => event_loop.exit(),
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                    if let Some(window) = &self.window {
                        if let Some(webview) = &self.webview {
                            if let Err(error) = webview.set_bounds(page_bounds(window)) {
                                eprintln!("Could not resize the SoundCloud page viewport: {error}");
                            }
                        }
                        self.update_local_view();
                    }
                }
                _ => {}
            }
        }
    }

    fn install_blocker(
        webview: &WebView,
        event_proxy: EventLoopProxy<UserEvent>,
        filter_engine: Arc<RwLock<Engine>>,
        blocking_enabled: Arc<AtomicBool>,
    ) -> Result<(), Box<dyn Error>> {
        let core_webview: ICoreWebView2 = webview.webview();
        let filtering_webview: ICoreWebView2_22 = core_webview.cast()?;
        let environment = webview.environment();

        unsafe {
            filtering_webview.AddWebResourceRequestedFilterWithRequestSourceKinds(
                w!("*"),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
            )?;
        }

        let blocked_count = Arc::new(AtomicUsize::new(0));
        let handler = WebResourceRequestedEventHandler::create(Box::new(move |_sender, args| {
            let Some(args) = args else {
                return Ok(());
            };
            let request = unsafe { args.Request()? };
            let mut request_uri = PWSTR::null();
            unsafe {
                request.Uri(&mut request_uri)?;
            }
            let request_uri = CoTaskMemPWSTR::from(request_uri);
            let request_url = request_uri.to_string();
            let mut resource_context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT(0);
            unsafe {
                args.ResourceContext(&mut resource_context)?;
            }
            let request_type = match resource_context {
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => "document",
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => "stylesheet",
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => "image",
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => "font",
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => "script",
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA => "media",
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST => "xmlhttprequest",
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH => "fetch",
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET => "websocket",
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING => "ping",
                _ => "other",
            };

            let should_block_request = if blocking_enabled.load(Ordering::Relaxed) {
                match filter_engine.read() {
                    Ok(engine) => should_block(&engine, &request_url, SOUNDCLOUD_URL, request_type),
                    Err(error) => {
                        eprintln!("Could not read the ad filter engine: {error}");
                        false
                    }
                }
            } else {
                false
            };

            if should_block_request {
                let response = unsafe {
                    environment.CreateWebResourceResponse(
                        None::<&IStream>,
                        204,
                        w!("No Content"),
                        w!(""),
                    )?
                };
                unsafe {
                    args.SetResponse(&response)?;
                }

                let count = blocked_count.fetch_add(1, Ordering::Relaxed) + 1;
                println!("BLOCKED ({request_type}, filter list): {request_url}");
                let _ = event_proxy.send_event(UserEvent::RequestBlocked(count));
            }

            Ok(())
        }));

        let mut token = 0i64;
        unsafe {
            core_webview.add_WebResourceRequested(&handler, &mut token)?;
        }
        println!("WebView2 network request blocking is active.");
        Ok(())
    }

    fn app_data_directory() -> Option<PathBuf> {
        let local_app_data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
        let data_directory = local_app_data.join("zCloud");
        let legacy_directory = local_app_data.join("RustCloud");
        if !data_directory.exists() && legacy_directory.exists() {
            if let Err(error) = fs::rename(&legacy_directory, &data_directory) {
                eprintln!("Could not migrate zodiac data from the RustCloud folder: {error}");
                return Some(legacy_directory);
            }
        }
        Some(data_directory)
    }

    fn app_settings_path() -> Option<PathBuf> {
        app_data_directory().map(|path| path.join("settings.json"))
    }

    fn load_settings() -> AppSettings {
        let Some(path) = app_settings_path() else {
            eprintln!("LOCALAPPDATA is unavailable; zodiac settings will not persist.");
            return AppSettings::default();
        };
        let contents = match fs::read_to_string(path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return AppSettings::default();
            }
            Err(error) => {
                eprintln!("Could not read zodiac settings: {error}");
                return AppSettings::default();
            }
        };

        match serde_json::from_str::<AppSettings>(&contents) {
            Ok(mut settings) => {
                if !is_valid_accent_color(&settings.accent_color) {
                    eprintln!("Ignoring invalid saved accent color.");
                    settings.accent_color = AppSettings::default().accent_color;
                } else if settings.accent_color.eq_ignore_ascii_case("#f2f2f2") {
                    settings.accent_color = AppSettings::default().accent_color;
                }
                if !is_valid_theme(&settings.theme) {
                    eprintln!("Ignoring invalid saved theme.");
                    settings.theme = AppSettings::default().theme;
                }
                if settings.galaxy_intensity > 100 {
                    eprintln!("Ignoring invalid saved galaxy intensity.");
                    settings.galaxy_intensity = AppSettings::default().galaxy_intensity;
                }
                settings
            }
            Err(error) => {
                eprintln!("Could not parse zodiac settings: {error}");
                AppSettings::default()
            }
        }
    }

    fn save_settings(settings: &AppSettings) {
        let Some(path) = app_settings_path() else {
            eprintln!("LOCALAPPDATA is unavailable; zodiac settings could not be saved.");
            return;
        };
        let Some(parent) = path.parent() else {
            eprintln!("Could not determine the zodiac settings directory.");
            return;
        };
        if let Err(error) = fs::create_dir_all(parent) {
            eprintln!("Could not create zodiac settings directory: {error}");
            return;
        }
        let contents = match serde_json::to_string_pretty(settings) {
            Ok(contents) => contents,
            Err(error) => {
                eprintln!("Could not serialize zodiac settings: {error}");
                return;
            }
        };
        if let Err(error) = fs::write(path, contents) {
            eprintln!("Could not save zodiac settings: {error}");
        }
    }

    fn is_valid_accent_color(color: &str) -> bool {
        let bytes = color.as_bytes();
        bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit)
    }

    fn is_valid_theme(theme: &str) -> bool {
        theme == "riot-static"
    }

    fn settings_initialization_script(settings: &AppSettings) -> Result<String, serde_json::Error> {
        Ok(format!(
            "window.__RUSTCLOUD_SETTINGS__={};\n{}\n{}\n{}",
            serde_json::to_string(settings)?,
            GALAXY_SCRIPT,
            PAGE_TRANSITION_SCRIPT,
            SETTINGS_UI_SCRIPT
        ))
    }

    fn handle_settings_message(
        raw_message: &str,
        settings: &Mutex<AppSettings>,
        blocking_enabled: &AtomicBool,
        presence_sender: &Sender<PresenceCommand>,
        event_proxy: &EventLoopProxy<UserEvent>,
    ) {
        let message = match serde_json::from_str::<SettingsMessage>(raw_message) {
            Ok(message) => message,
            Err(error) => {
                eprintln!("Ignored invalid zodiac settings message: {error}");
                return;
            }
        };
        let event = match &message {
            SettingsMessage::OpenLocalFiles => Some(UserEvent::OpenLocalFiles),
            SettingsMessage::SoundCloudPlaying => Some(UserEvent::SoundCloudPlaying),
            SettingsMessage::LibrarySnapshot { items, sidebar } => {
                if items.len() > 2_000
                    || sidebar.query.len() > 2048
                    || sidebar.status.len() > 1024
                    || sidebar.scrollbar > 100
                    || sidebar.collapsed.len() > 3
                    || sidebar
                        .collapsed
                        .iter()
                        .any(|group| !matches!(group.as_str(), "pinned" | "created" | "saved"))
                    || items.iter().any(|item| {
                        item.title.len() > 512
                            || item.url.len() > 2048
                            || item.artwork.len() > 2048
                            || !matches!(item.kind.as_str(), "created" | "saved")
                    })
                {
                    eprintln!("Ignored an oversized playlist library.");
                    return;
                }
                Some(UserEvent::LibrarySnapshot(items.clone(), sidebar.clone()))
            }
            _ => None,
        };
        if let Some(event) = event {
            if let Err(error) = event_proxy.send_event(event) {
                eprintln!("Could not send player event: {error}");
            }
            return;
        }
        if let SettingsMessage::TrackUpdate { track } = &message {
            if track.title.len() > 1024
                || track.author.len() > 1024
                || track.artwork.len() > 2048
                || track.elapsed.len() > 32
                || track.duration.len() > 32
            {
                eprintln!("Ignored invalid Discord Rich Presence track update.");
                return;
            }
            if let Err(error) = presence_sender.send(PresenceCommand::Track(track.clone())) {
                eprintln!("Could not send track data to Discord Rich Presence: {error}");
            }
            return;
        }

        let mut settings = match settings.lock() {
            Ok(settings) => settings,
            Err(error) => {
                eprintln!("Could not update zodiac settings: {error}");
                return;
            }
        };
        match message {
            SettingsMessage::AdBlock { enabled } => {
                settings.ad_block_enabled = enabled;
                blocking_enabled.store(enabled, Ordering::Relaxed);
                println!(
                    "Ad blocking {}",
                    if enabled { "enabled" } else { "disabled" }
                );
            }
            SettingsMessage::Accent { color } => {
                if !is_valid_accent_color(&color) {
                    eprintln!("Ignored invalid zodiac accent color.");
                    return;
                }
                settings.accent_color = color;
            }
            SettingsMessage::Theme { name } => {
                if !is_valid_theme(&name) {
                    eprintln!("Ignored invalid zodiac theme.");
                    return;
                }
                settings.theme = name;
            }
            SettingsMessage::CoverGlow { enabled } => {
                settings.cover_glow_enabled = enabled;
            }
            SettingsMessage::GalaxyMotion { enabled } => {
                settings.galaxy_motion_enabled = enabled;
                if let Err(error) = event_proxy.send_event(UserEvent::GalaxyMotionChanged) {
                    eprintln!("Could not synchronize galaxy motion: {error}");
                }
            }
            SettingsMessage::GalaxyIntensity { value } => {
                if value > 100 {
                    eprintln!("Ignored invalid galaxy intensity.");
                    return;
                }
                settings.galaxy_intensity = value;
                if let Err(error) = event_proxy.send_event(UserEvent::GalaxyMotionChanged) {
                    eprintln!("Could not synchronize galaxy intensity: {error}");
                }
            }
            SettingsMessage::FullPlaylistShuffle { enabled } => {
                settings.full_playlist_shuffle_enabled = enabled;
            }
            SettingsMessage::DiscordRichPresence { enabled } => {
                settings.discord_rich_presence_enabled = enabled;
                if let Err(error) = presence_sender.send(PresenceCommand::SetEnabled(enabled)) {
                    eprintln!("Could not update Discord Rich Presence setting: {error}");
                }
            }
            SettingsMessage::TrackUpdate { .. } => unreachable!(),
            SettingsMessage::OpenLocalFiles
            | SettingsMessage::SoundCloudPlaying
            | SettingsMessage::LibrarySnapshot { .. } => unreachable!(),
        }
        save_settings(&settings);
    }

    fn filter_list_cache_path() -> Option<PathBuf> {
        app_data_directory().map(|path| path.join("filter-lists.txt"))
    }

    fn read_filter_cache(path: &PathBuf) -> Option<String> {
        match fs::read_to_string(path) {
            Ok(contents) if !contents.trim().is_empty() => Some(contents),
            Ok(_) => {
                eprintln!("The cached ad filter lists are empty: {}", path.display());
                None
            }
            Err(error) => {
                eprintln!("Could not read cached ad filter lists: {error}");
                None
            }
        }
    }

    fn download_filter_lists() -> Result<Vec<String>, String> {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(25)))
            .build();
        let agent = ureq::Agent::new_with_config(config);

        std::thread::scope(|scope| {
            let downloads = FILTER_LIST_URLS
                .iter()
                .map(|url| {
                    let url = *url;
                    let agent = agent.clone();
                    scope.spawn(move || {
                        let response = agent
                            .get(url)
                            .call()
                            .map_err(|error| format!("{url}: {error}"))?;
                        response
                            .into_body()
                            .read_to_string()
                            .map_err(|error| format!("{url}: {error}"))
                    })
                })
                .collect::<Vec<_>>();

            downloads
                .into_iter()
                .map(|download| {
                    download
                        .join()
                        .map_err(|_| String::from("An ad filter list download worker panicked"))?
                })
                .collect()
        })
    }

    fn cached_filter_lists() -> (Option<String>, bool) {
        let cache_path = filter_list_cache_path();
        if let Some(path) = &cache_path {
            match fs::metadata(path) {
                Ok(metadata) => {
                    let cache_is_fresh = metadata
                        .modified()
                        .ok()
                        .and_then(|modified| modified.elapsed().ok())
                        .is_some_and(|age| age < FILTER_LIST_CACHE_TTL);
                    return (read_filter_cache(path), !cache_is_fresh);
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    eprintln!("Could not inspect cached ad filter lists: {error}");
                }
            }
        }
        (None, true)
    }

    fn cache_filter_lists(path: &PathBuf, lists: &[String]) {
        if let Some(parent) = path.parent() {
            if let Err(error) = fs::create_dir_all(parent) {
                eprintln!("Could not create ad filter cache directory: {error}");
                return;
            }
        }
        if let Err(error) = fs::write(path, lists.join("\n")) {
            eprintln!("Could not cache the downloaded ad filter lists: {error}");
        }
    }

    fn refresh_filter_engine(filter_engine: Arc<RwLock<Engine>>, cache_path: Option<PathBuf>) {
        println!("Refreshing ad filter lists from Ghostery in the background...");
        match download_filter_lists() {
            Ok(lists) => {
                println!("Loaded {} ad filter lists.", lists.len());
                if let Some(path) = cache_path {
                    cache_filter_lists(&path, &lists);
                }
                let updated_engine = build_filter_engine(lists);
                match filter_engine.write() {
                    Ok(mut engine) => {
                        *engine = updated_engine;
                        println!("Updated the active ad filter engine.");
                    }
                    Err(error) => {
                        eprintln!("Could not update the active ad filter engine: {error}");
                    }
                }
            }
            Err(error) => eprintln!("Could not refresh Ghostery ad filter lists: {error}"),
        }
    }

    pub fn run() -> Result<(), Box<dyn Error>> {
        let settings = Arc::new(Mutex::new(load_settings()));
        let (saved_ad_block_enabled, discord_presence_enabled) = {
            let settings = settings
                .lock()
                .map_err(|error| format!("Could not read zodiac settings: {error}"))?;
            (
                settings.ad_block_enabled,
                settings.discord_rich_presence_enabled,
            )
        };
        let blocking_enabled = Arc::new(AtomicBool::new(saved_ad_block_enabled));
        let presence_sender = spawn_presence_worker(discord_presence_enabled)?;
        let (cached_lists, cache_is_stale) = cached_filter_lists();
        let filter_engine = Arc::new(RwLock::new(match cached_lists {
            Some(contents) => {
                println!("Using cached Ghostery filter lists at startup.");
                build_filter_engine([contents])
            }
            None => {
                println!("Using built-in ad rules while filter lists load.");
                build_filter_engine([])
            }
        }));
        if cache_is_stale {
            let refresh_engine = Arc::clone(&filter_engine);
            let cache_path = filter_list_cache_path();
            if let Err(error) = std::thread::Builder::new()
                .name(String::from("rustcloud-filter-refresh"))
                .spawn(move || refresh_filter_engine(refresh_engine, cache_path))
            {
                eprintln!("Could not start background ad filter refresh: {error}");
            }
        }
        let event_loop = EventLoop::<UserEvent>::with_user_event().build()?;
        event_loop.set_control_flow(ControlFlow::Wait);
        let event_proxy = event_loop.create_proxy();
        let mut app = App {
            window: None,
            webview: None,
            local_webview: None,
            web_context: None,
            local_visible: false,
            local_active: false,
            local_ready: false,
            library_snapshot: Vec::new(),
            sidebar_state: SidebarState::default(),
            block_test: std::env::args().any(|arg| arg == "--block-test"),
            event_proxy,
            filter_engine,
            settings,
            blocking_enabled,
            presence_sender,
        };
        event_loop.run_app(&mut app)?;
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::{
            is_valid_theme, legacy_webview_data_directory, parse_time_millis,
            presence_timestamps_at, AppSettings, PlaybackTrack,
        };

        #[test]
        fn galaxy_intensity_defaults_for_existing_settings_and_round_trips() {
            let mut settings: AppSettings = serde_json::from_str("{}").unwrap();
            assert_eq!(settings.galaxy_intensity, 100);
            settings.galaxy_intensity = 35;
            let encoded = serde_json::to_string(&settings).unwrap();
            let decoded: AppSettings = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded.galaxy_intensity, 35);
        }

        #[test]
        fn reuses_legacy_webview_profile_unless_a_zodiac_profile_exists() {
            let directory = std::env::temp_dir().join(format!(
                "zodiac-profile-test-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir(&directory).unwrap();
            let executable = directory.join("zodiac.exe");
            let legacy = directory.join("zcloud.exe.WebView2");
            let current = directory.join("zodiac.exe.WebView2");
            assert_eq!(legacy_webview_data_directory(&executable), None);
            std::fs::create_dir(&legacy).unwrap();
            assert_eq!(
                legacy_webview_data_directory(&executable),
                Some(legacy.clone())
            );
            std::fs::create_dir(&current).unwrap();
            assert_eq!(legacy_webview_data_directory(&executable), None);
            std::fs::remove_dir(current).unwrap();
            std::fs::remove_dir(legacy).unwrap();
            std::fs::remove_dir(directory).unwrap();
        }

        #[test]
        fn accepts_the_riot_static_theme() {
            assert!(is_valid_theme("riot-static"));
            assert!(!is_valid_theme("default"));
            assert!(!is_valid_theme("midnight-glass"));
            assert!(!is_valid_theme("unknown-theme"));
        }

        #[test]
        fn defaults_to_riot_static_with_soundcloud_orange() {
            let settings = AppSettings::default();
            assert_eq!(settings.theme, "riot-static");
            assert_eq!(settings.accent_color, "#ff5500");
        }

        #[test]
        fn parses_elapsed_and_remaining_track_times() {
            assert_eq!(parse_time_millis("1:02:03"), Some(3_723_000));
            assert_eq!(parse_time_millis("-2:10"), Some(-130_000));
            assert_eq!(parse_time_millis(""), None);
            assert_eq!(parse_time_millis("not-a-time"), None);
        }

        #[test]
        fn creates_discord_timestamps_in_milliseconds() {
            let track = PlaybackTrack {
                title: String::from("Title"),
                author: String::from("Artist"),
                artwork: String::new(),
                elapsed: String::from("1:15"),
                duration: String::from("3:00"),
                is_playing: true,
            };
            assert_eq!(
                presence_timestamps_at(&track, 10_000_000),
                Some((9_925_000, 10_105_000))
            );
        }
    }
}

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    desktop::run()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("zodiac currently supports Windows only.");
}
