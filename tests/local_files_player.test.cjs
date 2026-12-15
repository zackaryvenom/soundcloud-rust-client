const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const { webcrypto } = require('node:crypto');

class Element extends EventTarget {
  constructor() {
    super();
    this.children = [];
    this.attributes = {};
    this.dataset = {};
    this.style = { setProperty() {} };
    this.value = '';
    this.textContent = '';
    this.hidden = false;
  }
  appendChild(child) { this.children.push(child); }
  replaceChildren(...children) { this.children = children; }
  setAttribute(name, value) { this.attributes[name] = String(value); }
  getAttribute(name) { return this.attributes[name]; }
  removeAttribute(name) { delete this.attributes[name]; }
  click() { if (!this.disabled) this.dispatchEvent(new Event('click')); }
}

class Audio extends Element {
  constructor() {
    super();
    this.paused = true;
    this.currentTime = 0;
    this.duration = 20;
    this.volume = 1;
    this.muted = false;
    this.playCount = 0;
  }
  async play() {
    this.paused = false;
    this.playCount++;
    this.dispatchEvent(new Event('play'));
  }
  pause() { this.paused = true; this.dispatchEvent(new Event('pause')); }
  load() {}
}

function player() {
  const elements = new Map();
  const audio = new Audio();
  elements.set('audio', audio);
  const element = id => {
    if (!elements.has(id)) elements.set(id, new Element());
    return elements.get(id);
  };
  const document = {
    getElementById: element,
    createElement: () => new Element(),
    body: new Element(),
    documentElement: new Element()
  };
  const files = ['Alpha', 'Bravo', 'Charlie', 'Delta'].map(name => ({
    name: `${name}.mp3`,
    kind: 'file',
    getFile: async () => new Blob([])
  }));
  const folder = {
    name: 'music',
    kind: 'directory',
    queryPermission: async () => 'granted',
    isSameEntry: async other => folder === other,
    async *entries() { for (const file of files) yield [file.name, file]; }
  };
  const database = {
    transaction() {
      const tx = {
        objectStore: () => ({
          getAll: () => {
            const request = { result: [] };
            queueMicrotask(() => tx.oncomplete());
            return request;
          },
          put: () => {
            const request = {};
            queueMicrotask(() => tx.oncomplete());
            return request;
          }
        })
      };
      return tx;
    }
  };
  const indexedDB = {
    open() {
      const request = { result: database };
      queueMicrotask(() => request.onsuccess());
      return request;
    }
  };
  const messages = [];
  const window = {
    indexedDB,
    ipc: { postMessage: value => messages.push(JSON.parse(value).type) },
    showDirectoryPicker: async () => folder
  };
  const random = Object.create(Math);
  random.random = () => 0;
  const source = fs.readFileSync(require('node:path').join(__dirname, '..', 'src', 'local_files.html'), 'utf8');
  const script = source.match(/<script>([\s\S]*?)<\/script>/)[1];
  vm.runInNewContext(script, {
    window, document, indexedDB, console, Blob, TextDecoder, DataView, Uint8Array,
    crypto: webcrypto, Math: random,
    URL: { createObjectURL: () => 'blob:test', revokeObjectURL() {} }
  });
  return { element, audio, folder, files, messages, window, document };
}

async function settle() {
  for (let i = 0; i < 10; i++) await new Promise(resolve => setImmediate(resolve));
}

async function addSongs(p) {
  await settle();
  p.element('add-folder').click();
  await settle();
  assert.equal(p.element('tracks').children.length, 4);
}

test('shuffle visits each song once and previous follows playback history', async () => {
  const p = player();
  await addSongs(p);
  p.element('tracks').children[0].click();
  await settle();
  p.element('shuffle').click();
  assert.equal(p.element('shuffle').getAttribute('aria-pressed'), 'true');
  const order = [p.element('now-title').textContent];
  for (let i = 0; i < 3; i++) {
    p.element('next').click();
    await settle();
    order.push(p.element('now-title').textContent);
  }
  assert.deepEqual(order, ['Alpha', 'Charlie', 'Delta', 'Bravo']);
  p.element('next').click();
  await settle();
  assert.equal(p.element('now-title').textContent, 'Bravo');
  p.element('previous').click();
  await settle();
  assert.equal(p.element('now-title').textContent, 'Delta');
  p.element('next').click();
  await settle();
  assert.equal(p.element('now-title').textContent, 'Bravo');
  p.element('repeat').click();
  p.element('next').click();
  await settle();
  assert.notEqual(p.element('now-title').textContent, 'Bravo');
});

test('repeat and clearing a removed song update playback', async () => {
  const p = player();
  await addSongs(p);
  p.element('tracks').children[0].click();
  await settle();
  p.element('repeat').click();
  p.element('repeat').click();
  assert.equal(p.element('repeat').getAttribute('aria-label'), 'Repeat one');
  const count = p.audio.playCount;
  p.audio.dispatchEvent(new Event('ended'));
  await settle();
  assert.equal(p.element('now-title').textContent, 'Alpha');
  assert.equal(p.audio.playCount, count + 1);
  p.files.shift();
  p.element('rescan').click();
  await settle();
  assert.equal(p.element('now-title').textContent, 'Nothing playing');
  assert.equal(p.audio.paused, true);
  assert.ok(p.messages.includes('local-cleared'));
});

test('a single shuffled song only repeats when repeat is enabled', async () => {
  const p = player();
  p.files.splice(1);
  await settle();
  p.element('add-folder').click();
  await settle();
  p.element('tracks').children[0].click();
  await settle();
  p.element('shuffle').click();
  const count = p.audio.playCount;
  p.audio.dispatchEvent(new Event('ended'));
  await settle();
  assert.equal(p.audio.playCount, count);
  p.element('repeat').click();
  p.audio.dispatchEvent(new Event('ended'));
  await settle();
  assert.equal(p.audio.playCount, count + 1);
});
