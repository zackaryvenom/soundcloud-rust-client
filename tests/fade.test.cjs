const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

test('a SoundCloud song fades in and out around the volume already chosen', () => {
    class Media { constructor() { this.volume = 0.8; this.currentTime = 0; this.duration = 100; } play() {} }
    let tick;
    const window = {
        __RUSTCLOUD_SETTINGS__: { crossfade_seconds: 10 },
        HTMLMediaElement: Media,
        setInterval: (callback) => { tick = callback; }
    };
    vm.runInNewContext(fs.readFileSync(path.join(__dirname, '../src/ui/fade.js'), 'utf8'), { window });
    const media = new Media();
    media.play();
    const volumeAt = (time) => { media.currentTime = time; tick(); return Math.round(media.volume * 100) / 100; };
    assert.strictEqual(volumeAt(1), 0.4); // the new song comes in quickly
    assert.strictEqual(volumeAt(5), 0.8);
    assert.strictEqual(volumeAt(50), 0.8);
    assert.strictEqual(volumeAt(95), 0.4);
    media.volume = 0.5; // the listener turns it down
    assert.strictEqual(volumeAt(50), 0.5);
    window.__zodiacSetCrossfade(0);
    assert.strictEqual(volumeAt(95), 0.5);
});
