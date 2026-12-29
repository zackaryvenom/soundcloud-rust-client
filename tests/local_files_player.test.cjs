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
    this.properties = {};
    this.style = { setProperty: (name, value) => { this.properties[name] = value; } };
    this.value = '';
    this.textContent = '';
    this.hidden = false;
    const classes = new Set();
    this.classList = {
      toggle(name, force) {
        if (force !== undefined) {
          if (force) classes.add(name); else classes.delete(name);
          return force;
        }
        if (classes.has(name)) { classes.delete(name); return false; }
        classes.add(name);
        return true;
      }
    };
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
  elements.set('fade-out', new Audio());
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
  const messageBodies = [];
  const storage = new Map();
  const window = {
    indexedDB,
    ipc: { postMessage: value => { const message = JSON.parse(value); messages.push(message.type); messageBodies.push(message); } },
    localStorage: {
      getItem: key => storage.get(key) || null,
      setItem: (key, value) => storage.set(key, value)
    },
    showDirectoryPicker: async () => folder
  };
  const random = Object.create(Math);
  random.random = () => 0;
  const source = fs.readFileSync(require('node:path').join(__dirname, '..', 'src', 'local_files.html'), 'utf8');
  const script = source.match(/<script>([\s\S]*?)<\/script>/)[1];
  class BrowserURL extends URL {
    static createObjectURL() { return 'blob:test'; }
    static revokeObjectURL() {}
  }
  vm.runInNewContext(script, {
    window, document, indexedDB, console, Blob, TextDecoder, DataView, Uint8Array,
    crypto: webcrypto, Math: random,
    URL: BrowserURL
  });
  return { element, audio, folder, files, messages, messageBodies, storage, window, document };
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
  p.element('tracks').children[0].children[0].click();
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
  p.element('tracks').children[0].children[0].click();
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
  p.element('tracks').children[0].children[0].click();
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

test('unified library filters, pins and navigates without sending local paths', async () => {
  const p = player();
  await addSongs(p);
  p.window.__zcloudSetPlaylists([
    { title: 'Night mix', url: 'https://soundcloud.com/user/sets/night', artwork: '', pinned: false },
    { title: 'Bad link', url: 'https://example.com/user/sets/bad', artwork: '', pinned: false }
  ]);
  assert.equal(p.element('playlists').children.length, 1);
  assert.equal(p.element('playlists').children[0].children[1].getAttribute('aria-pressed'), 'false');
  p.element('playlists').children[0].children[1].click();
  assert.deepEqual(p.messageBodies.at(-1), {
    type: 'pin-playlist', url: 'https://soundcloud.com/user/sets/night', pinned: true
  });
  p.element('playlists').children[0].children[0].click();
  assert.deepEqual(p.messageBodies.at(-1), {
    type: 'open-playlist', url: 'https://soundcloud.com/user/sets/night'
  });
  p.element('tracks').children[0].children[1].click();
  assert.match(p.storage.get('zcloud.local-pins.v1'), /Alpha\.mp3/);
  assert.equal(p.element('local-pins-section').hidden, false);
  assert.equal(p.element('local-pins').children[0].children[1].getAttribute('aria-pressed'), 'true');
  assert.equal(p.element('local-pins').children[0].children[0].textContent, 'Alpha');
  assert.equal(p.messageBodies.some(message => JSON.stringify(message).includes('Alpha.mp3')), false);
  assert.deepEqual(p.messageBodies.find(message => message.type === 'local-pins'), {
    type: 'local-pins', items: [{ key: 'pin-1', title: 'Alpha' }]
  });
  p.element('filter-local').click();
  assert.equal(p.element('playlists-section').hidden, true);
  assert.equal(p.element('tracks-section').hidden, false);
  p.element('filter-soundcloud').click();
  assert.equal(p.element('tracks-section').hidden, true);
  p.element('search').value = 'night';
  p.element('search').dispatchEvent(new Event('input'));
  assert.equal(p.element('playlists').children.length, 1);
  assert.equal(p.element('playlists').children[0].className, 'tile');
  p.element('go-home').click();
  assert.deepEqual(p.messageBodies.at(-1), { type: 'open-route', route: '/discover' });
  p.element('settings').click();
  assert.deepEqual(p.messageBodies.at(-1), { type: 'open-settings' });
});

test('compact view positions the galaxy against the full window', () => {
  const p = player();
  p.window.__zcloudSetView(true, true, 800, 721);
  assert.equal(p.document.body.dataset.compact, 'true');
  assert.equal(p.document.documentElement.properties['--galaxy-window-height'], '800px');
  assert.equal(p.document.documentElement.properties['--galaxy-view-top'], '721px');
});

test('sidebar follows SoundCloud state and sends only sidebar actions', async () => {
  const p = player();
  await addSongs(p);
  p.window.__zcloudSetPlaylists([
    { title:'Night mix', url:'https://soundcloud.com/user/sets/night', artwork:'', pinned:false, kind:'created' }
  ], { compact:true, query:'night', collapsed:['created'], status:'Ready' });
  assert.equal(p.element('compact-toggle').getAttribute('aria-expanded'), 'false');
  assert.equal(p.element('sidebar-search').value, 'night');
  assert.equal(p.element('sidebar-status').textContent, 'Ready');
  const group = p.element('side-groups').children[0];
  assert.equal(group.children[0].getAttribute('aria-expanded'), 'false');
  assert.equal(group.children.length, 1);
  group.children[0].click();
  assert.deepEqual(p.messageBodies.at(-1), { type:'sidebar-action', action:'group', value:'created' });
  p.element('compact-toggle').click();
  assert.deepEqual(p.messageBodies.at(-1), { type:'sidebar-action', action:'compact', value:'false' });
  p.element('sidebar-search').value = 'mix';
  p.element('sidebar-search').dispatchEvent(new Event('input'));
  assert.deepEqual(p.messageBodies.at(-1), { type:'sidebar-action', action:'search', value:'mix' });
  p.element('search').value = 'Alpha.mp3';
  p.element('search').dispatchEvent(new Event('input'));
  assert.equal(p.messageBodies.some(message => JSON.stringify(message).includes('Alpha.mp3')), false);
});

test('the full player lists the coming songs and plays the one clicked', async () => {
  const p = player();
  await addSongs(p);
  p.element('tracks').children[0].children[0].click();
  await settle();
  p.element('expand').click();
  assert.deepEqual({ ...p.messageBodies.at(-1) }, { type: 'full-player', open: true });
  p.window.__zcloudSetFull(true);
  const rows = p.element('up-next-list').children;
  assert.deepEqual(rows.map(row => row.children[0].textContent), ['Bravo', 'Charlie', 'Delta']);
  rows[1].click();
  await settle();
  assert.equal(p.element('now-title').textContent, 'Charlie');
  p.element('expand').click();
  assert.equal(p.messageBodies.at(-1).open, false);
});

test('crossfade overlaps the ending song with the next one', async () => {
  const p = player();
  await addSongs(p);
  p.window.__zcloudSetCrossfade(5);
  p.element('tracks').children[0].children[0].click();
  await settle();
  const ending = p.audio;
  const incoming = p.element('fade-out');
  ending.currentTime = 16;
  ending.dispatchEvent(new Event('timeupdate'));
  await settle();
  assert.equal(p.element('now-title').textContent, 'Bravo');
  assert.equal(ending.paused, false);
  assert.equal(ending.currentTime, 16);
  assert.equal(ending.playCount, 1);
  assert.equal(incoming.paused, false);
  incoming.currentTime = 2.5;
  incoming.dispatchEvent(new Event('timeupdate'));
  assert.ok(Math.abs(incoming.volume - Math.SQRT1_2) < 1e-9);
  assert.ok(Math.abs(ending.volume - Math.SQRT1_2) < 1e-9);
  incoming.currentTime = 5;
  incoming.dispatchEvent(new Event('timeupdate'));
  assert.equal(incoming.volume, 1);
  assert.equal(ending.paused, true);
});
