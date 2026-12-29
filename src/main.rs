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
        Win32::Foundation::HWND,
        Win32::Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn},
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
    use zodiac::{build_filter_engine, local_view_bounds, should_block};

    const SOUNDCLOUD_URL: &str = "https://soundcloud.com/";
    const SOUNDCLOUD_HOME_URL: &str = "https://soundcloud.com/discover";
    const LOCAL_FILES_URL: &str = "zcloudfiles://localhost/";
    const LOCAL_FILES_ORIGIN: &str = "http://zcloudfiles.localhost/";
    const LOCAL_FILES_HTML: &str = include_str!("local_files.html");
    const GALAXY_SCRIPT: &str = include_str!("galaxy.js");
    const PAGE_TRANSITION_SCRIPT: &str = include_str!("page_transition.js");
    const FONTS_SCRIPT: &str = include_str!("ui/fonts.js");
    const STAGE_SCRIPT: &str = include_str!("ui/stage.js");
    const FADE_SCRIPT: &str = include_str!("ui/fade.js");
    const SHELL_HTML: &str = include_str!("ui/shell.html");
    const SHELL_CSS: &str = include_str!("ui/shell.css");
    const THEME_CSS: &str = include_str!("ui/theme.css");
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
        background_color: String,
        theme: String,
        cover_glow_enabled: bool,
        galaxy_motion_enabled: bool,
        galaxy_intensity: u8,
        full_playlist_shuffle_enabled: bool,
        crossfade_seconds: u8,
        discord_rich_presence_enabled: bool,
    }

    impl Default for AppSettings {
        fn default() -> Self {
            Self {
                ad_block_enabled: true,
                accent_color: String::from("#82a5f0"),
                background_color: String::from("#2a2030"),
                theme: String::from("riot-static"),
                cover_glow_enabled: false,
                galaxy_motion_enabled: true,
                galaxy_intensity: 100,
                full_playlist_shuffle_enabled: true,
                crossfade_seconds: 0,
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
        #[serde(rename = "background")]
        Background { color: String },
        #[serde(rename = "theme")]
        Theme { name: String },
        #[serde(rename = "coverGlow")]
        CoverGlow { enabled: bool },
        #[serde(rename = "galaxyMotion")]
        GalaxyMotion { enabled: bool },
        #[serde(rename = "galaxyIntensity")]
        GalaxyIntensity { value: u8 },
        #[serde(rename = "crossfade")]
        Crossfade { value: u8 },
        #[serde(rename = "fullPlaylistShuffle")]
        FullPlaylistShuffle { enabled: bool },
        #[serde(rename = "discordRichPresence")]
        DiscordRichPresence { enabled: bool },
        #[serde(rename = "trackUpdate")]
        TrackUpdate { track: PlaybackTrack },
        #[serde(rename = "openLocalFiles")]
        OpenLocalFiles,
        #[serde(rename = "playLocalPin")]
        PlayLocalPin { key: String },
        #[serde(rename = "showSoundCloud")]
        ShowSoundCloud,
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
        #[serde(rename = "full-player")]
        FullPlayer { open: bool },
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
        #[serde(rename = "local-pins")]
        LocalPins { items: Vec<LocalPin> },
        #[serde(rename = "sidebar-action")]
        SidebarAction { action: String, value: String },
    }

    /// A song pinned in the Library, listed in the menu.
    #[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
    struct LocalPin {
        key: String,
        title: String,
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
        accent_color: '#82a5f0',
        background_color: '#2a2030',
        theme: 'riot-static',
        cover_glow_enabled: false,
        galaxy_motion_enabled: true,
        galaxy_intensity: 100,
        full_playlist_shuffle_enabled: true,
        crossfade_seconds: 0,
        discord_rich_presence_enabled: true,
        ...(window.__RUSTCLOUD_SETTINGS__ || {})
    };
    const uiPreferencesKey = 'rustcloud.ui-preferences.v3';
    try {
        const savedPreferences = JSON.parse(localStorage.getItem(uiPreferencesKey) || 'null');
        if (savedPreferences && typeof savedPreferences === 'object') {
            if (typeof savedPreferences.accent_color === 'string' &&
                /^#[0-9a-f]{6}$/i.test(savedPreferences.accent_color)) {
                settings.accent_color = savedPreferences.accent_color;
            }
            if (typeof savedPreferences.background_color === 'string' &&
                /^#[0-9a-f]{6}$/i.test(savedPreferences.background_color)) {
                settings.background_color = savedPreferences.background_color;
            }
        }
    } catch (error) {
        console.warn('[zodiac] Could not restore theme preferences:', error);
    }
    // Move people still on an old default color to the new one, once.
    let movedToGlass = true;
    try { movedToGlass = !!localStorage.getItem('rustcloud.glass-accent'); } catch (_) {}
    if (!movedToGlass) {
        try { localStorage.setItem('rustcloud.glass-accent', '1'); } catch (_) {}
        if (['#ff5500', '#c9b2f5'].includes(settings.accent_color.toLowerCase())) settings.accent_color = '#82a5f0';
    }
    // Full-playlist shuffle used to be off; switch it on once, so shuffle mixes the whole playlist.
    let shuffleUpgraded = true;
    try { shuffleUpgraded = !!localStorage.getItem('rustcloud.full-shuffle-default'); } catch (_) {}
    if (!shuffleUpgraded) {
        try { localStorage.setItem('rustcloud.full-shuffle-default', '1'); } catch (_) {}
        settings.full_playlist_shuffle_enabled = true;
        window.ipc?.postMessage(JSON.stringify({ type:'fullPlaylistShuffle', enabled:true }));
    }
    settings.theme = 'riot-static';
    const saveUiPreferences = () => {
        try {
            localStorage.setItem(uiPreferencesKey, JSON.stringify({
                theme: settings.theme,
                accent_color: settings.accent_color,
                background_color: settings.background_color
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

    // SoundCloud's play queue, so the player bar can say what shuffle really did.
    let queueController = null;
    window.__zodiacQueueController = () => {
        if (!queueController) {
            const runtime = findWebpackRequire();
            queueController = runtime && findShuffleController(runtime);
        }
        return queueController;
    };

    const isShuffleActive = () => {
        // The player's own button first; pages can hold other buttons labelled "shuffle".
        const control = document.querySelector('.playControls .shuffleControl') || document.querySelector(
            'button[aria-label*="shuffle" i], button[title*="shuffle" i], ' +
            'button[class*="shuffle"], [role="button"][aria-label*="shuffle" i]'
        );
        if (!control) return false;
        return control.getAttribute('aria-pressed') === 'true' ||
            [...control.classList].some(name => /(?:active|shuffling)/i.test(name));
    };

    const installShuffleEnhancement = () => {
        if (window.__rustcloudShuffleController) return;
        const runtime = findWebpackRequire();
        const controller = runtime && findShuffleController(runtime);
        if (!controller) {
            if (!shufflePatchTimer) {
                shufflePatchAttempts = 0;
                shufflePatchTimer = window.setInterval(() => {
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

    const loadWholeQueue = async controller => {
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
    };

    const shuffleMemoryKey = 'rustcloud.shuffle-on';
    const rememberShuffle = controller => {
        try {
            localStorage.setItem(shuffleMemoryKey, controller.getState?.('shuffle') ? '1' : '0');
        } catch (_) {}
    };
    let playlistGeneration = 0;

    // A newly started playlist is mixed straight away when shuffle is already on.
    const mixNewPlaylist = async (controller, toggle) => {
        const generation = ++playlistGeneration;
        const pause = () => new Promise(resolve => setTimeout(resolve, 200));
        const current = () => generation === playlistGeneration && controller.getState?.('shuffle');
        const deadline = Date.now() + 10000;
        do { await pause(); } while (current() && !controller.getCurrentQueueItem?.() && Date.now() < deadline);
        while (current() && shuffleLoading) await pause();
        if (!current() || !controller.getCurrentQueueItem?.()) return;
        if (controller.hasMoreAhead()) await loadWholeQueue(controller);
        if (!current()) return;

        const upcoming = () => {
            const items = controller.getQueue();
            const from = items.indexOf(controller.getCurrentQueueItem()) + 1;
            return Array.from({ length: items.length - from }, (_, i) => items.at(from + i));
        };
        // Off and on again mixes everything that is waiting, not only what had loaded.
        toggle.call(controller);
        const before = upcoming();
        toggle.call(controller);
        const after = upcoming();
        const moved = after.filter((item, i) => item !== before[i]).length;
        showShuffleStatus(`Shuffle on: ${after.length} songs waiting, ${moved} moved.`);
    };

    const patchShuffleController = controller => {
        if (window.__rustcloudShuffleController) return;
        const originalToggle = controller.toggleShuffle;
        const toggle = function(...args) {
            const result = originalToggle.apply(this, args);
            rememberShuffle(controller);
            return result;
        };
        controller.toggleShuffle = async function(...args) {
            if (!settings.full_playlist_shuffle_enabled || isShuffleActive()) {
                return toggle.apply(this, args);
            }
            if (shuffleLoading) return;

            const queue = controller.getQueue();
            if (!queue || !controller.hasMoreAhead()) {
                return toggle.apply(this, args);
            }

            await loadWholeQueue(controller);
            return toggle.apply(this, args);
        };
        const originalPlaySource = controller.playSource;
        if (typeof originalPlaySource === 'function') {
            controller.playSource = function(...args) {
                const result = originalPlaySource.apply(this, args);
                if (settings.full_playlist_shuffle_enabled && controller.getState?.('shuffle')) {
                    mixNewPlaylist(controller, originalToggle);
                }
                return result;
            };
        }
        window.__rustcloudShuffleController = controller;
        // Shuffle stays on from one start of zodiac to the next.
        let remembered = false;
        try { remembered = localStorage.getItem(shuffleMemoryKey) === '1'; } catch (_) {}
        if (remembered && controller.getState?.('shuffle') === false) originalToggle.call(controller);
    };

    const mount = () => {
        if (!document.documentElement || document.getElementById('rustcloud-settings-host')) return;

        const host = document.createElement('div');
        host.id = 'rustcloud-settings-host';
        host.style.cssText = 'position:fixed;z-index:2147483647;inset:0;pointer-events:none;';
        host.style.setProperty('--accent', settings.accent_color);

        const root = host.attachShadow({ mode: 'open' });
        const ui = window.__ZODIAC_UI__;
        root.innerHTML = `<style>${ui.shellCss}</style>${ui.html}`;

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
        const crossfade = root.getElementById('crossfade');
        const crossfadeValue = root.getElementById('crossfade-value');
        const showCrossfade = () => {
            const value = Number(crossfade.value);
            crossfadeValue.textContent = value ? `${value} s` : 'Off';
        };
        const discordRichPresence = root.getElementById('discord-rich-presence');
        const shuffleStatus = root.getElementById('shuffle-status');
        const artGlowLayers = [
            root.getElementById('cover-art-glow-a'),
            root.getElementById('cover-art-glow-b')
        ];
        const colorPicker = root.getElementById('custom-color');
        const backgroundPicker = root.getElementById('custom-background');
        const backgroundSwatches = [...root.querySelectorAll('.bg-swatch')];
        const swatches = [...root.querySelectorAll('.swatch')];
        const themeStyle = document.createElement('style');
        themeStyle.id = 'rustcloud-theme-styles';
        themeStyle.textContent = ui.themeCss;
        const themeNonce = document.querySelector('script[nonce]')?.nonce;
        if (themeNonce) themeStyle.nonce = themeNonce;
        (document.head || document.documentElement).appendChild(themeStyle);
        // The glow layers sit in the page itself, so they can be behind its content.
        artGlowLayers.forEach(layer => document.body.appendChild(layer));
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
        const stage = window.__zodiacMountStage({
            root, post,
            reducedMotion: () => window.matchMedia('(prefers-reduced-motion: reduce)').matches
        });
        root.getElementById('station-local-files').addEventListener('click', () => {
            window.__zodiacLibraryOpen?.(true);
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
            // The Library page would cover the settings panel, so leave it first.
            if (!panel.classList.contains('open')) post({ type:'showSoundCloud' });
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
            stage.movePill();
        };
        const stationActionSelectors = {
            like: '.playControls .sc-button-like, .playControls [aria-label*="like" i], .playControls [title*="like" i]',
            follow: '.playControls .sc-button-follow, .playControls [aria-label*="follow" i], .playControls [title*="follow" i]',
            queue: '.playControls .playbackSoundBadge__showQueue, .playControls .playControls__queueButton, .playControls [aria-label*="queue" i], .playControls [title*="queue" i]'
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
            stationTrackTitle.textContent = track.title || 'Nothing playing yet';
            stationTrackArtist.textContent = track.author || 'Pick a song to start';
            stationPlayState.textContent = track.isPlaying ? 'Playing' : 'Paused';
            syncStationActions();
            stage.update(track);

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
        const stationPlaybackObserver = new MutationObserver(() => {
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
        const setBackground = color => {
            if (!/^#[0-9a-f]{6}$/i.test(color)) return;
            window.__zodiacSetBackground?.(color);
            backgroundPicker.value = color;
            backgroundSwatches.forEach(button => button.classList.toggle('active', button.dataset.color === color));
            settings.background_color = color;
            saveUiPreferences();
            post({ type: 'background', color });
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
        let localPinItems = [];
        let pinsShown = '';
        const renderPins = () => {
            const list = root.getElementById('station-pin-list');
            const pins = [
                ...libraryItems.filter(item => pinnedPlaylistUrls.has(item.url))
                    .map(item => ({ title:item.title, url:item.url, artwork:item.artwork || '' })),
                ...localPinItems
            ];
            const signature = JSON.stringify(pins);
            if (signature === pinsShown) return;
            pinsShown = signature;
            root.getElementById('station-pins').hidden = !pins.length;
            list.replaceChildren(...pins.map(item => {
                const button = document.createElement('button');
                button.type = 'button';
                button.className = 'station-pin';
                button.title = item.title;
                const art = document.createElement('i');
                if (/^https:\/\/[a-z0-9.-]+\.sndcdn\.com\/[^"\\]+$/i.test(item.artwork || '')) {
                    art.style.backgroundImage = `url("${item.artwork}")`;
                } else {
                    art.textContent = '♫';
                }
                const name = document.createElement('span');
                name.textContent = item.title;
                button.append(art, name);
                if (item.key) {
                    button.addEventListener('click', () => post({ type:'playLocalPin', key:item.key }));
                } else {
                    button.dataset.path = new URL(item.url).pathname;
                    button.addEventListener('click', () => {
                        post({ type:'showSoundCloud' });
                        navigateSoundCloud(item.url);
                    });
                }
                return button;
            }));
            stage.movePill();
        };
        window.__zodiacSetLocalPins = items => {
            localPinItems = items.map(item => ({ key:item.key, title:item.title }));
            renderPins();
        };
        const sendLibrary = () => (renderPins(), post({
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
        }));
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
            // The menu stays visible beside the Library page, so leave that page first.
            post({ type:'showSoundCloud' });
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
        crossfade.value = settings.crossfade_seconds;
        showCrossfade();
        discordRichPresence.checked = settings.discord_rich_presence_enabled !== false;
        colorPicker.value = settings.accent_color;
        swatches.forEach(button => {
            button.style.background = button.dataset.color;
            button.addEventListener('click', () => setAccent(button.dataset.color));
        });
        setAccent(settings.accent_color);
        backgroundSwatches.forEach(button => {
            button.style.background = button.dataset.color;
            button.addEventListener('click', () => setBackground(button.dataset.color));
        });
        setBackground(settings.background_color || '#2a2030');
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
                artGlowLayers.forEach(layer => layer.classList.remove('lit'));
                return;
            }
            const artworkUrl = getArtworkUrl();
            if (!artworkUrl) {
                artworkGeneration++;
                lastArtworkUrl = '';
                artGlowLayers.forEach(layer => layer.classList.remove('lit'));
                return;
            }
            if (artworkUrl === lastArtworkUrl && artGlowLayers[activeGlowIndex].classList.contains('lit')) return;

            lastArtworkUrl = artworkUrl;
            const generation = ++artworkGeneration;
            const previousGlow = artGlowLayers[activeGlowIndex];
            const nextGlowIndex = 1 - activeGlowIndex;
            const nextGlow = artGlowLayers[nextGlowIndex];
            const safeUrl = artworkUrl.replace(/["\\]/g, '\\$&');
            nextGlow.classList.remove('lit');
            nextGlow.style.setProperty('--art', `url("${safeUrl}")`);

            const artworkImage = new Image();
            artworkImage.onload = () => {
                if (!settings.cover_glow_enabled || generation !== artworkGeneration) return;
                requestAnimationFrame(() => {
                    if (!settings.cover_glow_enabled || generation !== artworkGeneration) return;
                    nextGlow.classList.add('lit');
                    previousGlow.classList.remove('lit');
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
        crossfade.addEventListener('input', () => {
            showCrossfade();
            window.__zodiacSetCrossfade?.(Number(crossfade.value));
        });
        crossfade.addEventListener('change', () => {
            settings.crossfade_seconds = Number(crossfade.value);
            post({ type: 'crossfade', value: settings.crossfade_seconds });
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
        backgroundPicker.addEventListener('input', () => setBackground(backgroundPicker.value));
        window.addEventListener('keydown', event => {
            if (event.key === 'F1') {
                event.preventDefault();
                event.stopPropagation();
                toggleSettings();
            } else if (event.key === 'Escape' && stage.isFull()) {
                event.preventDefault();
                stage.closeFull();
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

    /// Clips a child webview to a rounded rectangle (width, height, corner diameter), or unclips it.
    fn round_view(view: &WebView, shape: Option<(i32, i32, i32)>) {
        let mut hwnd = HWND::default();
        // SAFETY: the controller belongs to a live webview on this thread, and Windows takes
        // ownership of the region once SetWindowRgn succeeds.
        unsafe {
            if let Err(error) = view.controller().ParentWindow(&mut hwnd) {
                eprintln!("Could not find the local files window: {error}");
                return;
            }
            let region = shape.map(|(width, height, corner)| {
                CreateRoundRectRgn(0, 0, width + 1, height + 1, corner, corner)
            });
            if SetWindowRgn(hwnd, region, true) == 0 {
                eprintln!("Could not shape the local files view.");
            }
        }
    }

    enum UserEvent {
        RequestBlocked(usize),
        ToggleSettings,
        OpenLocalFiles,
        ShowSoundCloud,
        LocalPlaying,
        LocalCleared,
        LocalFull(bool),
        LocalReady,
        GalaxyMotionChanged,
        SoundCloudPlaying,
        LibrarySnapshot(Vec<LibraryPlaylist>, SidebarState),
        SidebarAction(String, String),
        OpenPlaylist(String),
        PinPlaylist(String, bool),
        LocalPins(Vec<LocalPin>),
        PlayLocalPin(String),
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
        local_full: bool,
        local_ready: bool,
        library_snapshot: Vec<LibraryPlaylist>,
        sidebar_state: SidebarState,
        local_pins: Vec<LocalPin>,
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
        fn send_local_pins(&self) {
            let (Some(webview), Ok(pins)) =
                (&self.webview, serde_json::to_string(&self.local_pins))
            else {
                return;
            };
            if let Err(error) =
                webview.evaluate_script(&format!("window.__zodiacSetLocalPins?.({pins});"))
            {
                eprintln!("Could not show the pinned songs: {error}");
            }
        }

        fn update_local_view(&self) {
            let (Some(window), Some(local)) = (&self.window, &self.local_webview) else {
                return;
            };
            let visible = self.local_visible || self.local_active;
            // While hidden, keep it laid out as the Library, so opening it is instant.
            {
                let compact = visible && !self.local_visible;
                let show_local_player = self.local_active;
                let size = window.inner_size().to_logical::<f64>(window.scale_factor());
                let view = local_view_bounds(
                    size.width,
                    size.height,
                    self.local_visible || !visible,
                    self.local_active,
                );
                let narrow = view.narrow;
                let top = view.y;
                let full = self.local_full && self.local_active;
                let bounds = if full {
                    Rect {
                        position: LogicalPosition::new(0.0, 0.0).into(),
                        size: LogicalSize::new(size.width, size.height).into(),
                    }
                } else {
                    Rect {
                        position: LogicalPosition::new(view.x, view.y).into(),
                        size: LogicalSize::new(view.width, view.height).into(),
                    }
                };
                if let Err(error) = local.set_bounds(bounds) {
                    eprintln!("Could not resize the local files view: {error}");
                }
                // As a bar it sits over the app's page: cut it to the player's shape, or its corners show.
                let rounded = (compact && !full).then(|| {
                    let scale = window.scale_factor();
                    let pixels = |length: f64| (length * scale).round() as i32;
                    (pixels(view.width), pixels(view.height), pixels(48.0))
                });
                round_view(local, rounded);

                if self.local_ready {
                    match self.settings.lock() {
                        Ok(settings) => match serde_json::to_string(&settings.accent_color) {
                            Ok(color) => {
                                let background = serde_json::to_string(&settings.background_color)
                                    .unwrap_or_else(|_| String::from("\"\""));
                                let script = format!(
                                    "window.__zcloudSetView({compact},{show_local_player},{},{top},{narrow});window.__zcloudSetAccent({color});window.__zodiacSetBackground?.({background});window.__zcloudGalaxySetMotion({});window.__zcloudGalaxySetIntensity({});window.__zcloudSetFull?.({full});window.__zcloudSetCrossfade?.({});",
                                    size.height, settings.galaxy_motion_enabled, settings.galaxy_intensity,
                                    settings.crossfade_seconds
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
            if let Some(webview) = &self.webview {
                let script = format!(
                    "window.__zodiacLibraryOpen?.({});window.__zcloudGalaxySync?.();",
                    self.local_visible
                );
                {
                    if let Err(error) = webview.evaluate_script(&script) {
                        eprintln!("Could not synchronize the main view: {error}");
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
                .with_initialization_script(format!(
                    "{FONTS_SCRIPT}\n{GALAXY_SCRIPT}\n{PAGE_TRANSITION_SCRIPT}"
                ))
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
                        Ok(LocalFilesMessage::FullPlayer { open }) => UserEvent::LocalFull(open),
                        Ok(LocalFilesMessage::Ready) => UserEvent::LocalReady,
                        Ok(LocalFilesMessage::OpenPlaylist { url }) => UserEvent::OpenPlaylist(url),
                        Ok(LocalFilesMessage::PinPlaylist { url, pinned }) => {
                            UserEvent::PinPlaylist(url, pinned)
                        }
                        Ok(LocalFilesMessage::OpenRoute { route }) => UserEvent::OpenRoute(route),
                        Ok(LocalFilesMessage::OpenSettings) => UserEvent::OpenSettings,
                        Ok(LocalFilesMessage::LocalPins { items }) => {
                            if items.len() > 200
                                || items
                                    .iter()
                                    .any(|item| item.key.len() > 4096 || item.title.len() > 1024)
                            {
                                eprintln!("Ignored an oversized list of pinned songs.");
                                return;
                            }
                            UserEvent::LocalPins(items)
                        }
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
                // The app's own dark plum, so nothing flashes before the page has painted.
                .with_background_color((34, 28, 42, 255))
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
            if matches!(
                event,
                UserEvent::ToggleSettings
                    | UserEvent::OpenSettings
                    | UserEvent::OpenLocalFiles
                    | UserEvent::ShowSoundCloud
                    | UserEvent::OpenPlaylist(_)
                    | UserEvent::OpenRoute(_)
                    | UserEvent::LocalCleared
                    | UserEvent::SoundCloudPlaying
            ) && self.local_full
            {
                self.local_full = false;
                self.update_local_view();
            }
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
                                if let Err(error) =
                                    local.evaluate_script("window.__zcloudGalaxySync?.();")
                                {
                                    eprintln!("Could not synchronize the local library: {error}");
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
                    self.local_visible = false;
                    self.update_local_view();
                    if let Some(webview) = &self.webview {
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
                UserEvent::LocalFull(open) => {
                    self.local_full = open;
                    self.update_local_view();
                    if let Some(local) = &self.local_webview {
                        if let Err(error) = local.focus() {
                            eprintln!("Could not focus the full player: {error}");
                        }
                    }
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
                    self.send_local_pins();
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
                UserEvent::LocalPins(items) => {
                    self.local_pins = items;
                    self.send_local_pins();
                }
                UserEvent::PlayLocalPin(key) => {
                    if let (Some(local), Ok(key)) =
                        (&self.local_webview, serde_json::to_string(&key))
                    {
                        let script = format!("window.__zcloudPlayPin?.({key});");
                        if let Err(error) = local.evaluate_script(&script) {
                            eprintln!("Could not play the pinned song: {error}");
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
                settings.crossfade_seconds = settings.crossfade_seconds.min(12);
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
            "window.__RUSTCLOUD_SETTINGS__={};\nwindow.__ZODIAC_UI__={{html:{},shellCss:{},themeCss:{}}};\n{}\n{}\n{}\n{}\n{}\n{}",
            serde_json::to_string(settings)?,
            serde_json::to_string(SHELL_HTML)?,
            serde_json::to_string(SHELL_CSS)?,
            serde_json::to_string(THEME_CSS)?,
            FONTS_SCRIPT,
            STAGE_SCRIPT,
            FADE_SCRIPT,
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
            SettingsMessage::ShowSoundCloud => Some(UserEvent::ShowSoundCloud),
            SettingsMessage::PlayLocalPin { key } if key.len() <= 4096 => {
                Some(UserEvent::PlayLocalPin(key.clone()))
            }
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
            SettingsMessage::Background { color } => {
                if !is_valid_accent_color(&color) {
                    eprintln!("Ignored invalid zodiac background color.");
                    return;
                }
                settings.background_color = color;
                if let Err(error) = event_proxy.send_event(UserEvent::GalaxyMotionChanged) {
                    eprintln!("Could not update the Library background: {error}");
                }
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
            SettingsMessage::Crossfade { value } => {
                if value > 12 {
                    eprintln!("Ignored invalid crossfade length.");
                    return;
                }
                settings.crossfade_seconds = value;
                // Sends the local player its new setting.
                if let Err(error) = event_proxy.send_event(UserEvent::GalaxyMotionChanged) {
                    eprintln!("Could not synchronize crossfade: {error}");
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
            // An oversized key gets this far; ignore it.
            SettingsMessage::PlayLocalPin { .. } => return,
            SettingsMessage::OpenLocalFiles
            | SettingsMessage::ShowSoundCloud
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
            local_full: false,
            local_ready: false,
            library_snapshot: Vec::new(),
            sidebar_state: SidebarState::default(),
            local_pins: Vec::new(),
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
        fn defaults_to_riot_static_with_periwinkle() {
            let settings = AppSettings::default();
            assert_eq!(settings.theme, "riot-static");
            assert_eq!(settings.accent_color, "#82a5f0");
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
