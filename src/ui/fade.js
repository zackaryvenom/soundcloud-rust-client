// Crossfade for SoundCloud songs. SoundCloud plays one song at a time, so this fades the
// ending song out and the next one in, on top of whatever volume SoundCloud has set.
(() => {
    let seconds = Number(window.__RUSTCLOUD_SETTINGS__?.crossfade_seconds) || 0;
    window.__zodiacSetCrossfade = (value) => { seconds = Number(value) || 0; };
    const prototype = window.HTMLMediaElement?.prototype;
    if (!prototype) return;
    const players = new Map(); // element -> { own, set }
    const play = prototype.play;
    prototype.play = function (...args) {
        if (!players.has(this)) players.set(this, { own: this.volume, set: this.volume });
        return play.apply(this, args);
    };
    window.setInterval(() => {
        for (const [media, volume] of players) {
            // Anything other than what was set here means SoundCloud or the listener changed it.
            if (Math.abs(media.volume - volume.set) > 0.001) volume.own = media.volume;
            const { currentTime: time, duration } = media;
            const level = seconds > 0 && duration > seconds * 2
                ? Math.max(0, Math.min(1, time / Math.min(seconds, 2), (duration - time) / seconds)) : 1;
            media.volume = volume.own * level;
            volume.set = media.volume;
        }
    }, 100);
})();
