// Crossfade for SoundCloud songs. SoundCloud has a single player, so for a real overlap the
// ending is played from a copy of the audio it already loaded, while it starts the next song.
// When that is not possible, the ending song fades out and the next one fades in.
(() => {
    let seconds = Number(window.__RUSTCLOUD_SETTINGS__?.crossfade_seconds) || 0;
    window.__zodiacSetCrossfade = (value) => { seconds = Number(value) || 0; };
    const prototype = window.HTMLMediaElement?.prototype;
    if (!prototype) return;

    // The loaded audio of the latest songs, held in memory only.
    const sources = new Map(); // blob URL -> MediaSource
    const songs = new WeakMap(); // MediaSource -> { init, segments: Map(start time -> parts) }
    const owners = new WeakMap(); // SourceBuffer -> song
    const has = (bytes, name, limit = 256) => {
        const [a, b, c, d] = [...name].map((letter) => letter.charCodeAt(0));
        for (let i = 0; i + 3 < Math.min(bytes.length, limit); i++) {
            if (bytes[i] === a && bytes[i + 1] === b && bytes[i + 2] === c && bytes[i + 3] === d) return i;
        }
        return -1;
    };
    const keep = (song, data) => {
        const bytes = new Uint8Array(ArrayBuffer.isView(data)
            ? data.buffer.slice(data.byteOffset, data.byteOffset + data.byteLength) : data.slice(0));
        // Audio chunks can start with a header too, so a start time is what marks one.
        const at = has(bytes, 'tfdt', 4096);
        if (at < 0) {
            if (has(bytes, 'moov') >= 0) song.init = bytes;
            else song.segments.get(song.last)?.push(bytes); // the rest of the chunk before
            return;
        }
        const view = new DataView(bytes.buffer);
        song.last = view.getUint32(at + 8) * (bytes[at + 4] === 1 ? 2 ** 32 : 1) +
            (bytes[at + 4] === 1 ? view.getUint32(at + 12) : 0);
        song.segments.set(song.last, [bytes]);
    };
    const mediaSource = window.MediaSource?.prototype;
    if (mediaSource && window.SourceBuffer) {
        const createObjectURL = window.URL.createObjectURL;
        window.URL.createObjectURL = function (object) {
            const url = createObjectURL.call(this, object);
            if (object instanceof window.MediaSource) {
                sources.set(url, object);
                if (sources.size > 3) sources.delete(sources.keys().next().value);
            }
            return url;
        };
        const addSourceBuffer = mediaSource.addSourceBuffer;
        mediaSource.addSourceBuffer = function (type) {
            const buffer = addSourceBuffer.call(this, type);
            if (/^audio\//.test(type)) {
                const song = { init: null, segments: new Map() };
                songs.set(this, song);
                owners.set(buffer, song);
            }
            return buffer;
        };
        const appendBuffer = window.SourceBuffer.prototype.appendBuffer;
        window.SourceBuffer.prototype.appendBuffer = function (data) {
            const song = owners.get(this);
            if (song) keep(song, data);
            return appendBuffer.call(this, data);
        };
    }

    let context = null;
    let tail = null; // the ending that is playing from the copy
    const stopTail = () => {
        if (!tail) return;
        try { tail.node.stop(); } catch { /* already ended */ }
        tail = null;
    };
    // Decodes the song's ending a little before it is needed.
    const prepare = (media, volume) => {
        const song = songs.get(sources.get(media.currentSrc));
        const loaded = media.buffered?.length ? media.buffered.end(media.buffered.length - 1) : 0;
        if (!song?.segments.size || loaded < media.duration - 0.5) return;
        volume.ending = { src: media.currentSrc, audio: null };
        // The last three chunks (about 20 seconds or more) cover the longest crossfade.
        const last = [...song.segments.keys()].sort((a, b) => a - b).slice(-3);
        const parts = [...(song.init ? [song.init] : []), ...last.flatMap((key) => song.segments.get(key))];
        const all = new Uint8Array(parts.reduce((total, part) => total + part.length, 0));
        parts.reduce((offset, part) => { all.set(part, offset); return offset + part.length; }, 0);
        context = context || new window.AudioContext();
        const ending = volume.ending;
        context.decodeAudioData(all.buffer).then((audio) => { ending.audio = audio; })
            .catch((error) => console.warn('[zodiac] This song cannot overlap, fading instead:', error));
    };
    // Plays the ending from the copy and moves SoundCloud on to the next song.
    const overlap = (media, volume) => {
        const next = document.querySelector('.playControls .skipControl__next');
        const left = media.duration - media.currentTime;
        const audio = volume.ending?.src === media.currentSrc && volume.ending.audio;
        if (!audio || !next || next.classList.contains('disabled') || left < 1 || audio.duration < left ||
            document.querySelector('.playControls .repeatControl.m-one') || media.muted) return false;
        const slider = Number(document.querySelector('.volume__sliderWrapper')?.getAttribute('aria-valuenow') ?? 1);
        const loudness = volume.own < 1 ? volume.own : slider;
        stopTail();
        context.resume?.();
        const node = context.createBufferSource();
        const gain = context.createGain();
        node.buffer = audio;
        node.connect(gain).connect(context.destination);
        const now = context.currentTime;
        // A very short blend hides the handover from SoundCloud's player to the copy.
        const curve = Float32Array.from({ length: 32 }, (_, i) => loudness * Math.cos(i / 31 * Math.PI / 2));
        gain.gain.setValueAtTime(0, now);
        gain.gain.linearRampToValueAtTime(loudness, now + 0.08);
        gain.gain.setValueCurveAtTime(curve, now + 0.09, left - 0.1);
        node.start(now, audio.duration - left);
        tail = { node, media, src: media.currentSrc, started: false };
        node.onended = () => { if (tail?.node === node) tail = null; };
        window.setTimeout(() => {
            if (tail?.node !== node) return;
            media.volume = 0;
            volume.set = media.volume;
            volume.blend = true;
            next.click();
        }, 80);
        return true;
    };

    const players = new Map(); // element -> what this script knows about its volume
    const play = prototype.play;
    prototype.play = function (...args) {
        if (!players.has(this)) {
            players.set(this, { own: this.volume, set: this.volume });
            // Once the next song is running, pausing or skipping it silences the old ending too.
            // On skip, SoundCloud first rewinds and pauses the old song: only a new one counts.
            this.addEventListener?.('playing', () => {
                if (tail?.media === this && this.currentSrc !== tail.src) tail.started = true;
            });
            for (const type of ['pause', 'emptied']) {
                this.addEventListener?.(type, () => { if (tail?.media === this && tail.started) stopTail(); });
            }
        }
        return play.apply(this, args);
    };
    window.setInterval(() => {
        for (const [media, volume] of players) {
            // Anything other than what was set here means SoundCloud or the listener changed it.
            if (Math.abs(media.volume - volume.set) > 0.001) volume.own = media.volume;
            const { currentTime: time, duration, currentSrc: src } = media;
            const long = seconds > 0 && duration > seconds * 2;
            // The player is briefly empty between songs; that is not a new song.
            if (src && volume.src !== src) {
                volume.src = src;
                // A song that starts under an overlap rises for as long as the old one falls.
                volume.rise = volume.blend ? seconds : Math.min(seconds, 2);
                volume.blend = false;
                volume.done = false;
            }
            // Waiting for SoundCloud to swap songs: stay silent. If it never does, the volume comes back.
            if (volume.blend) {
                if (tail) continue;
                volume.blend = false;
            }
            if (long && !media.paused && !volume.done) {
                const left = duration - time;
                if (left <= seconds + 4 && volume.ending?.src !== src) prepare(media, volume);
                if (left <= seconds && overlap(media, volume)) { volume.done = true; continue; }
            }
            const rise = volume.rise ?? Math.min(seconds, 2);
            let level = 1;
            if (long) level = Math.max(0, Math.min(1, time / rise, (duration - time) / seconds));
            media.volume = volume.own * level;
            volume.set = media.volume;
        }
    }, 100);
})();
