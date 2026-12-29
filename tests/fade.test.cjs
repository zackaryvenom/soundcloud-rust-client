const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

test('a SoundCloud song fades in and out around the volume already chosen', () => {
    class Media { constructor() { this.paused = true; this.volume = 0.8; this.currentTime = 0; this.duration = 100; } play() {} }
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

test('a loaded song overlaps the next one from a copy of its ending', async () => {
    class Media extends EventTarget {
        constructor() { super(); Object.assign(this, { volume: 0.5, currentTime: 0, duration: 100, currentSrc: '', paused: false }); }
        get buffered() { return { length: 1, end: () => 100 }; }
        play() {}
    }
    class Buffer { appendBuffer() {} }
    class Source { addSourceBuffer() { return new Buffer(); } }
    const started = [];
    let skipped = 0;
    let decoded;
    let stopped = 0;
    class Context {
        constructor() { this.currentTime = 0; }
        async decodeAudioData(data) { decoded = [...new Uint8Array(data)]; return { duration: 100 }; }
        createBufferSource() { return { connect: (node) => node, start: (when, offset) => started.push(offset), stop: () => { stopped++; } }; }
        createGain() { return { connect() {}, gain: { setValueAtTime() {}, linearRampToValueAtTime() {}, setValueCurveAtTime() {} } }; }
    }
    let tick;
    const window = {
        __RUSTCLOUD_SETTINGS__: { crossfade_seconds: 8 },
        HTMLMediaElement: Media, MediaSource: Source, SourceBuffer: Buffer, AudioContext: Context,
        URL: { createObjectURL: () => 'blob:song' },
        setInterval: (callback) => { tick = callback; },
        setTimeout: (callback) => callback()
    };
    const next = { classList: { contains: () => false }, click: () => { skipped++; } };
    const document = { querySelector: (selector) => selector.endsWith('skipControl__next') ? next : null };
    vm.runInNewContext(fs.readFileSync(path.join(__dirname, '../src/ui/fade.js'), 'utf8'),
        { window, document, console, DataView, Uint8Array, ArrayBuffer, Float32Array });
    const source = new Source();
    const media = new Media();
    media.currentSrc = window.URL.createObjectURL(source);
    const buffer = source.addSourceBuffer('audio/mp4');
    const box = (name, ...rest) => new Uint8Array([0, 0, 0, 0, ...Buffer_(name), ...rest]);
    function Buffer_(name) { return [...name].map((letter) => letter.charCodeAt(0)); }
    const segment = (time) => box('ftyp', ...Buffer_('tfdt'), 0, 0, 0, 0, 0, 0, 0, time);
    buffer.appendBuffer(box('moov'));
    buffer.appendBuffer(segment(1)); // too early to be part of the ending
    buffer.appendBuffer(segment(9)); // loaded out of order, as after seeking
    buffer.appendBuffer(segment(3));
    buffer.appendBuffer(segment(12));
    media.play();
    media.currentTime = 90; tick();
    await new Promise((resolve) => setImmediate(resolve));
    media.currentTime = 93; tick();
    assert.deepStrictEqual(decoded, [...box('moov'), ...segment(3), ...segment(9), ...segment(12)]);
    assert.deepStrictEqual(started, [93]);
    assert.strictEqual(skipped, 1);
    assert.strictEqual(media.volume, 0);
    // SoundCloud rewinds and pauses the old song before swapping: the ending must play on.
    const fire = (type) => media.dispatchEvent(new Event(type));
    fire('playing'); fire('pause'); fire('emptied');
    assert.strictEqual(stopped, 0);
    media.currentSrc = 'blob:next';
    fire('playing'); fire('pause'); // the listener pauses the new song
    assert.strictEqual(stopped, 1);
});
