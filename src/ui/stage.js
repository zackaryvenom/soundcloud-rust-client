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
        for (const [id, selector] of Object.entries(controls)) {
            $(id).addEventListener('click', () => {
                native(selector)?.click();
                setTimeout(syncModes, 50);
            });
        }
        const syncModes = () => {
            const shuffle = native('.shuffleControl');
            const repeat = native('.repeatControl');
            $('stage-shuffle').setAttribute('aria-pressed', String(!!shuffle?.classList.contains('m-shuffling')));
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

        // SoundCloud only reports the time once a second, so the bar moves on its
        // own between reports and is corrected each time a new one arrives.
        let played = 0;
        let anchor = { at: 0, time: 0 };
        let length = 0;
        let playing = false;
        let reported = '';
        let frame = 0;
        let seeking = null;
        const paint = () => {
            const passed = playing && length ? (performance.now() - anchor.time) / 1000 : 0;
            // Never run far ahead of the last report, for example while buffering.
            played = length ? Math.min(1, anchor.at + Math.min(passed, 1.5) / length) : anchor.at;
            wave.style.setProperty('--played', String(played));
        };
        const tick = () => {
            paint();
            frame = playing ? requestAnimationFrame(tick) : 0;
        };
        const moveTo = at => {
            anchor = { at, time: performance.now() };
            paint();
            if (playing && !frame) frame = requestAnimationFrame(tick);
        };

        const seek = fraction => {
            const target = Math.max(0, Math.min(1, fraction));
            // Show the new position at once, before SoundCloud has caught up.
            if (length) {
                seeking = { at: target, until: performance.now() + 2000 };
                moveTo(target);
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

        const setFull = full => {
            if (stage.dataset.full === String(full)) return;
            stage.dataset.full = String(full);
            const button = $('stage-expand');
            button.setAttribute('aria-expanded', String(full));
            button.setAttribute('aria-label', full ? 'Close full view' : 'Open full view');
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
            const report = `${track.title}|${track.elapsed}|${track.duration}|${track.isPlaying}`;
            if (report !== reported) {
                const newTrack = !reported.startsWith(`${track.title}|`);
                reported = report;
                playing = track.isPlaying;
                length = at > 0 ? seconds(track.elapsed) / at : seconds(track.duration);
                // Right after a click, skip reports that still show the old position.
                const stale = seeking && !newTrack && performance.now() < seeking.until &&
                    Math.abs(at - seeking.at) * length > 3;
                if (!stale) {
                    seeking = null;
                    // Pausing keeps the bar where it is instead of stepping back.
                    const hold = !playing && !newTrack && Math.abs(at - played) * length < 1.5;
                    moveTo(hold ? played : at);
                }
            }
            wave.setAttribute('aria-valuenow', String(Math.round(played * 100)));
            syncModes();
            syncVolume();
        };

        // The sliding highlight behind the current tab.
        const pill = $('station-pill');
        const movePill = () => {
            const current = root.querySelector('.station-nav-link[aria-current="page"]');
            pill.style.opacity = current ? '1' : '0';
            if (!current) return;
            pill.style.width = `${current.offsetWidth}px`;
            pill.style.transform = `translateX(${current.offsetLeft}px)`;
        };
        window.addEventListener('resize', movePill);
        document.fonts?.ready.then(movePill);

        return { update, movePill, closeFull: () => setFull(false), isFull: () => stage.dataset.full === 'true' };
    };
    window.__zodiacStageMath = { seconds, progress };
})();
