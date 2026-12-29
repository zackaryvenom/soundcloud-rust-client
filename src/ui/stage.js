// Drives the zodiac player panel. SoundCloud's own (hidden) player does the real
// work: every button here clicks or reads the matching SoundCloud control.
(() => {
    if (window.top !== window || window.__zodiacMountStage) return;

    const seconds = text => {
        const value = String(text || '').trim();
        const total = value.replace('-', '').split(':').reduce((sum, part) => sum * 60 + Number(part), 0);
        return Number.isFinite(total) ? total : 0;
    };
    const progress = track => {
        const elapsed = seconds(track.elapsed);
        const shown = seconds(track.duration);
        // SoundCloud can show the time remaining ("-1:20") instead of the length.
        const duration = String(track.duration).trim().startsWith('-') ? elapsed + shown : shown;
        return duration > 0 ? Math.min(1, elapsed / duration) : 0;
    };

    // SoundCloud plays through an audio element that is not part of the page, so
    // remember it when it starts.
    let media = null;
    const play = window.HTMLMediaElement?.prototype.play;
    if (play) {
        window.HTMLMediaElement.prototype.play = function (...args) {
            media = this;
            return play.apply(this, args);
        };
    }

    window.__zodiacMountStage = ({ root, post, reducedMotion }) => {
        const $ = id => root.getElementById(id);
        const stage = $('station-onair');
        const wave = $('stage-wave');
        const volume = $('stage-volume');
        const native = selector => document.querySelector(`.playControls ${selector}`);
        const controls = {
            'stage-play': '.playControls__play',
            'stage-prev': '.playControls__prev',
            'stage-next': '.playControls__next',
            'stage-shuffle': '.shuffleControl',
            'stage-repeat': '.repeatControl'
        };
        const say = message => window.__RUSTCLOUD_SHUFFLE_NOTIFY__?.(message);
        let report = 0;
        const shuffleOn = queue => queue?.getState
            ? !!queue.getState('shuffle')
            : !!native('.shuffleControl')?.classList.contains('m-shuffling');
        // Asks SoundCloud's queue directly, then says what happened to it.
        const toggleShuffle = () => {
            clearInterval(report);
            const queue = window.__zodiacQueueController?.();
            const button = native('.shuffleControl');
            if (!queue && !button) return say('Shuffle: SoundCloud has no player to shuffle yet.');
            const was = shuffleOn(queue);
            const upcoming = () => {
                const items = queue?.getQueue();
                if (!items) return [];
                const from = items.indexOf(queue.getCurrentQueueItem()) + 1;
                return Array.from({ length: items.length - from }, (_, i) => items.at(from + i));
            };
            const before = upcoming();
            const startedAt = Date.now();
            say(queue ? 'Shuffle pressed…' : 'Shuffle pressed… (using SoundCloud’s button)');
            if (queue) queue.toggleShuffle();
            else button.click();
            report = setInterval(() => {
                const on = shuffleOn(queue);
                const waited = Date.now() - startedAt;
                if (on === was) {
                    // Loading a long playlist first can take up to a minute.
                    if (waited > 65000) clearInterval(report);
                    if (waited > 3000) say('Shuffle has not switched yet. SoundCloud may still be loading the playlist.');
                    return;
                }
                clearInterval(report);
                syncModes();
                if (!on) return say('Shuffle off.');
                if (!queue) return say('Shuffle on, but Zodiac cannot read the queue.');
                const after = upcoming();
                const moved = after.filter((item, i) => item !== before[i]).length;
                const next = after[0]?.sound?.attributes?.title;
                say(`Shuffle on: ${after.length} songs waiting, ${moved} moved.${next ? ` Next: ${next}` : ''}`);
            }, 250);
        };

        for (const [id, selector] of Object.entries(controls)) {
            $(id).addEventListener('click', () => {
                if (id === 'stage-shuffle') toggleShuffle();
                else native(selector)?.click();
                setTimeout(syncModes, 50);
            });
        }
        const syncModes = () => {
            const repeat = native('.repeatControl');
            $('stage-shuffle').setAttribute('aria-pressed', String(shuffleOn(window.__zodiacQueueController?.())));
            const repeating = !!repeat && (repeat.classList.contains('m-one') || repeat.classList.contains('m-all'));
            $('stage-repeat').setAttribute('aria-pressed', String(repeating));
            $('stage-repeat').setAttribute('aria-label', repeat?.classList.contains('m-one') ? 'Repeat one' : 'Repeat');
        };

        const mouse = (target, type, x, y) => {
            const event = new MouseEvent(type, {
                bubbles: true, cancelable: true, clientX: x, clientY: y,
                button: 0, buttons: type === 'mouseup' ? 0 : 1
            });
            Object.defineProperty(event, 'pageX', { value: x + window.scrollX });
            Object.defineProperty(event, 'pageY', { value: y + window.scrollY });
            target.dispatchEvent(event);
        };
        const drag = (handle, x, y) => {
            mouse(handle, 'mousedown', x, y);
            mouse(document, 'mousemove', x, y);
            mouse(document, 'mouseup', x, y);
        };

        // The bar runs on its own clock and is steered towards the real position
        // by speeding up or slowing down, so it never steps backwards to correct.
        let played = 0;
        let position = 0;
        let length = 0;
        let elapsed = 0;
        let playing = false;
        let title = null;
        let frame = 0;
        let last = performance.now();
        let seeking = null;

        // How far the clock is from the truth, in seconds.
        const error = () => {
            // SoundCloud's audio element knows the exact time. Its length must match,
            // so that some other sound on the page is not mistaken for the track.
            if (media && Math.abs(media.duration - length) < 3) return media.currentTime - position;
            // Otherwise the time on the page, which is only given in whole seconds.
            if (position < elapsed) return elapsed - position;
            return position > elapsed + 1 ? elapsed + 1 - position : 0;
        };
        const paint = () => {
            played = length ? Math.max(0, Math.min(1, position / length)) : 0;
            wave.style.setProperty('--played', String(played));
            wave.setAttribute('aria-valuenow', String(Math.round(played * 100)));
        };
        const advance = () => {
            const now = performance.now();
            const passed = Math.min(1, (now - last) / 1000);
            last = now;
            if (seeking) {
                // Just clicked: wait for SoundCloud to get there before steering.
                if (Math.abs(error()) < 1.5 || now > seeking) seeking = null;
                return paint();
            }
            const off = error();
            if (Math.abs(off) > 3) position += off;
            else if (playing) position += passed * Math.max(0, Math.min(2, 1 + off));
            paint();
        };
        const tick = () => {
            advance();
            frame = playing || seeking ? requestAnimationFrame(tick) : 0;
        };
        const run = () => {
            if (!frame) {
                last = performance.now();
                frame = requestAnimationFrame(tick);
            }
        };

        const seek = fraction => {
            const target = Math.max(0, Math.min(1, fraction));
            // Show the new position at once, before SoundCloud has caught up.
            if (length) {
                position = target * length;
                seeking = performance.now() + 2500;
                paint();
                run();
            }
            const bar = native('.playbackTimeline__progressWrapper');
            const rect = bar?.getBoundingClientRect();
            if (!rect?.width) return;
            drag(bar, rect.left + rect.width * target, rect.top + rect.height / 2);
        };
        wave.addEventListener('click', event => {
            const rect = wave.getBoundingClientRect();
            seek((event.clientX - rect.left) / rect.width);
        });
        wave.addEventListener('keydown', event => {
            const step = { ArrowLeft: -.05, ArrowDown: -.05, ArrowRight: .05, ArrowUp: .05 }[event.key];
            if (!step) return;
            event.preventDefault();
            event.stopPropagation();
            seek(played + step);
        });

        const volumeParts = () => ({
            slider: native('.volume__sliderWrapper'),
            track: native('.volume__sliderBackground')
        });
        volume.addEventListener('keydown', event => event.stopPropagation());
        volume.addEventListener('input', () => {
            const { slider, track } = volumeParts();
            const rect = track?.getBoundingClientRect();
            if (!slider || !rect?.height) return;
            drag(slider, rect.left + rect.width / 2, rect.bottom - rect.height * (volume.value / 100) + 4);
        });
        const syncVolume = () => {
            const value = Number(volumeParts().slider?.getAttribute('aria-valuenow'));
            if (Number.isFinite(value) && root.activeElement !== volume) volume.value = Math.round(value * 100);
        };

        const restart = element => {
            element.classList.remove('swap');
            void element.offsetWidth;
            element.classList.add('swap');
        };

        // The cover you clicked flies into the player.
        let picked = null;
        document.addEventListener('pointerdown', event => {
            const tile = event.target.closest?.('.playableTile, .soundList__item, .library-item');
            const art = tile?.querySelector('.image__full, .playableTile__image span, img');
            if (!art) return;
            const image = art.currentSrc || art.src ||
                getComputedStyle(art).backgroundImage.match(/url\(["']?(.*?)["']?\)/)?.[1];
            if (image?.startsWith('https://')) {
                picked = { image, rect: art.getBoundingClientRect(), at: Date.now() };
            }
        }, true);
        const fly = () => {
            const from = picked;
            picked = null;
            if (!from || Date.now() - from.at > 4000 || reducedMotion() || !from.rect.width) return;
            const to = root.querySelector('.moon').getBoundingClientRect();
            const ghost = document.createElement('img');
            ghost.className = 'ghost';
            ghost.alt = '';
            ghost.src = from.image;
            const box = rect => ({
                left: `${rect.left}px`, top: `${rect.top}px`,
                width: `${rect.width}px`, height: `${rect.height}px`
            });
            Object.assign(ghost.style, box(from.rect));
            root.appendChild(ghost);
            const animation = ghost.animate?.([box(from.rect), box(to)],
                { duration: 560, easing: 'cubic-bezier(.22,.9,.24,1)', fill: 'forwards' });
            if (animation) animation.onfinish = animation.oncancel = () => ghost.remove();
            else ghost.remove();
        };

        // Up next: the coming songs, read from SoundCloud's play queue.
        const upList = $('up-next-list');
        const asked = new Set();
        let upKey = null;
        let upTimer = 0;
        const clock = ms => ms > 0 ? `${Math.floor(ms / 60000)}:${String(Math.floor(ms / 1000) % 60).padStart(2, '0')}` : '';
        const renderUpNext = () => {
            const queue = window.__zodiacQueueController?.();
            const all = queue?.getQueue();
            const from = all ? all.indexOf(queue.getCurrentQueueItem()) + 1 : 0;
            const items = all
                ? Array.from({ length: Math.min(30, all.length - from) }, (_, i) => all.at(from + i))
                : [];
            const rows = items.map(item => {
                const sound = item.sound;
                const data = sound?.attributes || {};
                // Songs further down the queue only get their details when asked for.
                if (!data.title && sound?.fetch && !asked.has(data.id)) {
                    asked.add(data.id);
                    sound.fetch();
                }
                const art = data.artwork_url || data.user?.avatar_url || '';
                return { item, id: data.id, title: data.title || 'Loading…', artist: data.user?.username || '',
                    art: art.startsWith('https://') ? art : '', length: clock(data.duration) };
            });
            const key = JSON.stringify(rows.map(row => [row.id, row.title]));
            if (key === upKey) return;
            upKey = key;
            if (!rows.length) {
                const empty = document.createElement('p');
                empty.className = 'up-empty';
                empty.textContent = 'Nothing is waiting. Start a playlist to see what comes next.';
                upList.replaceChildren(empty);
                return;
            }
            upList.replaceChildren(...rows.map(row => {
                const button = document.createElement('button');
                button.type = 'button';
                button.className = 'up-row';
                const cover = document.createElement('i');
                if (row.art) cover.style.backgroundImage = `url(${JSON.stringify(row.art)})`;
                const text = document.createElement('span');
                const title = document.createElement('b');
                const artist = document.createElement('small');
                const length = document.createElement('em');
                title.textContent = row.title;
                artist.textContent = row.artist;
                length.textContent = row.length;
                text.append(title, artist);
                button.append(cover, text, length);
                button.addEventListener('click', () => {
                    queue.setCurrentItem(row.item, { userInitiated: true });
                    renderUpNext();
                });
                return button;
            }));
        };

        const setFull = full => {
            if (stage.dataset.full === String(full)) return;
            stage.dataset.full = String(full);
            clearInterval(upTimer);
            if (full) {
                upKey = null;
                asked.clear();
                renderUpNext();
                upTimer = setInterval(renderUpNext, 700);
            }
            const button = $('stage-expand');
            button.setAttribute('aria-expanded', String(full));
            button.setAttribute('aria-label', full ? 'Close full player' : 'Open full player');
        };
        $('stage-expand').addEventListener('click', () => {
            const full = stage.dataset.full !== 'true';
            // The local library covers part of the window, so leave it first.
            if (full) post({ type: 'showSoundCloud' });
            setFull(full);
        });
        $('station-action-queue').addEventListener('click', () => {
            setFull(false);
            post({ type: 'showSoundCloud' });
        });

        let lastTitle = null;
        const update = track => {
            stage.dataset.playing = String(track.isPlaying);
            $('stage-play').setAttribute('aria-label', track.isPlaying ? 'Pause' : 'Play');
            $('stage-elapsed').textContent = track.elapsed || '0:00';
            $('stage-duration').textContent = track.duration || '0:00';
            if (track.title !== lastTitle) {
                const first = lastTitle === null;
                lastTitle = track.title;
                if (!first) {
                    restart(root.querySelector('.stage-text'));
                    restart(root.querySelector('.moon'));
                    fly();
                }
            }
            const at = progress(track);
            elapsed = seconds(track.elapsed);
            length = at > 0 ? elapsed / at : seconds(track.duration);
            playing = track.isPlaying;
            if (track.title !== title) {
                title = track.title;
                drawWave(title);
                position = elapsed;
                seeking = null;
            }
            if (playing || seeking) run();
            else {
                // Paused: stay put unless the position was changed somewhere else.
                if (Math.abs(error()) > 1.5) position += error();
                paint();
            }
            syncModes();
            syncVolume();
        };

        // The waveform is decoration: its shape is made from the track's name.
        const drawWave = name => {
            let seed = 7;
            for (const letter of String(name)) seed = (seed * 31 + letter.codePointAt(0)) % 9973;
            const level = x => Math.min(1, .25 + .75 * Math.abs(Math.sin(x * 11 + seed) * .6 + Math.sin(x * 29 + seed * 3) * .4));
            for (const layer of wave.querySelectorAll('.wave-dim, .wave-lit')) {
                layer.replaceChildren(...Array.from({ length: 60 }, (_, i) => {
                    const bar = document.createElement('i');
                    bar.style.height = `${Math.round(5 + level(i / 60) * 17)}px`;
                    return bar;
                }));
            }
            const points = Array.from({ length: 61 }, (_, i) => {
                const top = 90 - level(i / 60) * 80 * Math.min(1, .35 + Math.sin(Math.PI * i / 60));
                return `${(i / .6).toFixed(1)}% ${top.toFixed(1)}%`;
            });
            wave.style.setProperty('--area', `polygon(0% 100%,${points.join(',')},100% 100%)`);
        };
        drawWave('zodiac');

        // The sliding highlight behind the current tab.
        const pill = $('station-pill');
        let libraryOpen = false;
        const movePill = () => {
            const current = libraryOpen
                ? $('station-local-files')
                : root.querySelector('.station-nav-link[aria-current="page"]');
            for (const link of root.querySelectorAll('.station-nav-link')) link.classList.toggle('on', link === current);
            pill.style.opacity = current ? '1' : '0';
            for (const pin of root.querySelectorAll('.station-pin[data-path]')) {
                pin.classList.toggle('on', !libraryOpen && pin.dataset.path === window.location.pathname);
            }
            if (!current) return;
            pill.style.width = `${current.offsetWidth}px`;
            pill.style.height = `${current.offsetHeight}px`;
            pill.style.transform = `translate(${current.offsetLeft}px, ${current.offsetTop}px)`;
        };
        // The app tells the menu when the Library page is in front.
        window.__zodiacLibraryOpen = open => {
            libraryOpen = open === true;
            // The Library page cannot show the song colors, so pause them to keep the background matching.
            document.documentElement.dataset.zodiacLibrary = String(libraryOpen);
            movePill();
        };
        window.addEventListener('resize', movePill);
        document.fonts?.ready.then(movePill);

        // SoundCloud scrolls the whole document. A still copy of the background covers everything outside
        // the pane and player: unlike a clip updated on scroll, it cannot trail behind the page.
        const pane = $('station-pane');
        const player = $('station-onair');
        const cover = document.createElement('div');
        cover.id = 'zcloud-cover';
        cover.style.cssText = 'position:fixed;inset:0;z-index:45';
        const copied = new Set();
        const copyLayer = (id) => {
            const original = document.getElementById(id);
            if (!original || copied.has(id)) return;
            copied.add(id);
            const twin = original.cloneNode(true);
            cover.appendChild(twin);
            const from = [original, ...original.querySelectorAll('*')];
            const to = [twin, ...twin.querySelectorAll('*')];
            const drifts = (element) => element.getAnimations({ subtree: true }).filter((a) => a.animationName);
            const align = () => requestAnimationFrame(() => {
                const theirs = drifts(original);
                drifts(twin).forEach((a, i) => { if (theirs[i]) a.startTime = theirs[i].startTime; });
            });
            new window.MutationObserver((records) => {
                for (const { target, attributeName } of records) {
                    const other = to[from.indexOf(target)];
                    const value = target.getAttribute(attributeName);
                    if (value === null) other?.removeAttribute(attributeName);
                    else other?.setAttribute(attributeName, value);
                }
                align();
            }).observe(original, { attributes: true, subtree: true });
            align();
        };
        const coverPath = (width, height, holes) => `M0 0H${width}V${height}H0z` + holes.map(
            ({ left, top, right, bottom }) => {
                if (right <= left) return '';
                // 2px inside the outline: Windows display scaling otherwise leaks a sliver past it.
                const w = right - left - 48, h = bottom - top - 48;
                return `M${left + 24} ${top + 2}h${w}a22 22 0 0 1 22 22v${h}a22 22 0 0 1 -22 22h${-w}` +
                    `a22 22 0 0 1 -22 -22v${-h}a22 22 0 0 1 22 -22z`;
            }).join('');
        const coverPage = () => {
            if (!document.getElementById('app')) return;
            ['zcloud-galaxy', 'cover-art-glow-a', 'cover-art-glow-b'].forEach(copyLayer);
            if (!cover.isConnected) document.body.appendChild(cover);
            cover.style.clipPath = `path(evenodd, "${coverPath(window.innerWidth, window.innerHeight,
                [pane.getBoundingClientRect(), player.getBoundingClientRect()])}")`;
        };
        window.addEventListener('resize', coverPage);
        if (window.ResizeObserver) {
            const observer = new window.ResizeObserver(coverPage);
            observer.observe(document.body);
            observer.observe(player);
        }
        coverPage();

        return { update, movePill, closeFull: () => setFull(false), isFull: () => stage.dataset.full === 'true' };
    };
    window.__zodiacStageMath = { seconds, progress };
})();
