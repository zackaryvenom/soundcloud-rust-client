const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const source = fs.readFileSync(path.join(__dirname, '..', 'src', 'galaxy.js'), 'utf8');

function galaxy(now, enabled = true, intensity = 100) {
  class Element {
    constructor() {
      this.children = [];
      this.dataset = {};
      this.properties = {};
      this.style = { setProperty: (name, value) => { this.properties[name] = value; } };
      this.isConnected = false;
      this.animations = [{ cancelCount: 0, playCount: 0,
        cancel() { this.cancelCount++; }, play() { this.playCount++; } }];
    }
    setAttribute() {}
    set innerHTML(value) {
      this.fields = value.includes('galaxy-stars') ? [new Element(), new Element()] : [];
    }
    querySelectorAll() { return this.fields; }
    appendChild(child) { this.children.push(child); }
    prepend(child) { this.children.push(child); child.isConnected = true; }
    getAnimations() { return this.animations; }
  }
  const body = new Element();
  const document = {
    body, head: new Element(), documentElement: new Element(), readyState: 'complete',
    getElementById: () => null, querySelector: () => null,
    createElement: () => new Element()
  };
  const window = { __RUSTCLOUD_SETTINGS__: { galaxy_motion_enabled: enabled, galaxy_intensity: intensity } };
  window.top = window;
  const clock = { now: () => now };
  vm.runInNewContext(source, { window, document, Date: clock, console });
  return { window, sky: body.children[0], setTime: value => { now = value; } };
}

test('views render the same deterministic stars and wall-clock phases', () => {
  const first = galaxy(123456);
  const second = galaxy(123456);
  const stars = sky => sky.fields.flatMap(field => field.children.map(star => star.properties));
  assert.equal(stars(first.sky).length, 120);
  assert.deepEqual(stars(first.sky), stars(second.sky));
  assert.equal(first.sky.properties['--galaxy-drift-phase'], '-3456ms');
  assert.equal(first.sky.properties['--galaxy-shoot-phase'], '-3456ms');
});

test('galaxy intensity initializes and updates without restarting its animation', () => {
  const view = galaxy(123456, true, 35);
  assert.equal(view.sky.properties['--galaxy-intensity'], '0.35');
  view.window.__zcloudGalaxySetIntensity(0);
  assert.equal(view.sky.properties['--galaxy-intensity'], '0');
  view.window.__zcloudGalaxySetIntensity(100);
  assert.equal(view.sky.properties['--galaxy-intensity'], '1');
  view.window.__zcloudGalaxySetMotion(true);
  assert.equal(view.sky.animations[0].cancelCount, 0);
});

test('motion preference survives mounting and resynchronizes when changed', () => {
  const view = galaxy(123456, false);
  assert.equal(view.sky.dataset.motion, 'off');
  view.setTime(125000);
  view.window.__zcloudGalaxySetMotion(true);
  assert.equal(view.sky.dataset.motion, 'on');
  assert.equal(view.sky.properties['--galaxy-drift-phase'], '-5000ms');
  assert.equal(view.sky.animations[0].cancelCount, 1);
  assert.equal(view.sky.animations[0].playCount, 1);
  view.window.__zcloudGalaxySetMotion(false);
  assert.equal(view.sky.dataset.motion, 'off');
});
