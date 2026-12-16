const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const source = fs.readFileSync(path.join(__dirname, '..', 'src', 'page_transition.js'), 'utf8');
const mainSource = fs.readFileSync(path.join(__dirname, '..', 'src', 'main.rs'), 'utf8');

function transitions() {
  const motion = {
    matches: false,
    addEventListener(type, handler) { this.handler = handler; }
  };
  const window = { matchMedia: () => motion };
  window.top = window;
  vm.runInNewContext(source, { window });
  const animations = [];
  const element = {
    isConnected: true,
    animate(frames, options) {
      const animation = { frames, options, cancelled: false, cancel() { this.cancelled = true; } };
      animations.push(animation);
      return animation;
    }
  };
  return { window, element, animations, motion };
}

test('new page transitions replace a previous transition without affecting other content', () => {
  const { window, element, animations } = transitions();
  window.__zcloudAnimatePage(element);
  assert.equal(animations.length, 1);
  assert.equal(animations[0].options.duration, 200);
  assert.equal(animations[0].frames[0].transform, 'translateY(5px)');
  window.__zcloudAnimatePage(element);
  assert.equal(animations[0].cancelled, true);
  assert.equal(animations.length, 2);
  animations[0].onfinish();
  window.__zcloudAnimatePage(element);
  assert.equal(animations[1].cancelled, true);
});

test('reduced motion cancels active transitions and prevents new ones', () => {
  const { window, element, animations, motion } = transitions();
  window.__zcloudAnimatePage(element);
  motion.matches = true;
  motion.handler({ matches:true });
  assert.equal(animations[0].cancelled, true);
  window.__zcloudAnimatePage(element);
  assert.equal(animations.length, 1);
  motion.matches = false;
  element.isConnected = false;
  window.__zcloudAnimatePage(element);
  assert.equal(animations.length, 1);
});

function routeTransitions(reduced = false) {
  const start = mainSource.indexOf('        let lastSoundCloudRoute =');
  const end = mainSource.indexOf('        window.__RUSTCLOUD_RENDER_BLOCKED_COUNT__', start);
  assert.ok(start >= 0 && end > start);
  const observers = [];
  const frames = [];
  const animations = [];
  const timers = new Map();
  let timerId = 0;
  let updates = 0;
  let main = { firstElementChild: {}, isConnected:true };
  const container = { querySelector: () => main };
  const window = {
    location: { href:'https://soundcloud.com/discover' },
    matchMedia: () => ({ matches:reduced }),
    __zcloudAnimatePage: element => animations.push(element),
    addEventListener() {}
  };
  window.history = {
    pushState(_state, _title, url) { window.location.href = url; },
    replaceState(_state, _title, url) { window.location.href = url; }
  };
  class Observer {
    constructor(callback) { this.callback = callback; this.connected = false; observers.push(this); }
    observe() { this.connected = true; }
    disconnect() { this.connected = false; }
  }
  vm.runInNewContext(mainSource.slice(start, end), {
    window, MutationObserver:Observer,
    document: { querySelector: () => container },
    updateStationNavigation: () => updates++,
    setTimeout: callback => { const id = ++timerId; timers.set(id, callback); return id; },
    clearTimeout: id => timers.delete(id),
    requestAnimationFrame: callback => frames.push(callback)
  });
  return {
    window, observers, frames, animations, timers,
    updates: () => updates,
    replaceMain() { main = { firstElementChild:{}, isConnected:true }; return main; },
    mutate() { for (const observer of observers) if (observer.connected) observer.callback(); }
  };
}

test('route transition waits for incoming content and ignores stale rapid navigation', () => {
  const route = routeTransitions();
  route.window.history.pushState(null, '', 'https://soundcloud.com/you/stream');
  route.mutate();
  assert.equal(route.frames.length, 0);
  route.replaceMain();
  route.mutate();
  assert.equal(route.frames.length, 1);
  route.window.history.pushState(null, '', 'https://soundcloud.com/you/likes');
  route.frames.shift()();
  assert.equal(route.animations.length, 0);
  const arriving = route.replaceMain();
  route.mutate();
  route.frames.shift()();
  assert.equal(route.animations[0], arriving);
  assert.equal(route.updates(), 2);
  assert.equal(route.timers.size, 0);
});

test('unchanged routes and reduced motion do not start route observers', () => {
  const same = routeTransitions();
  same.window.history.pushState(null, '', 'https://soundcloud.com/discover');
  assert.equal(same.observers.length, 0);
  assert.equal(same.updates(), 0);
  const reduced = routeTransitions(true);
  reduced.window.history.pushState(null, '', 'https://soundcloud.com/you/stream');
  assert.equal(reduced.observers.length, 0);
  assert.equal(reduced.updates(), 1);
});

test('returning to an earlier route does not revive its stale animation', () => {
  const route = routeTransitions();
  route.window.history.pushState(null, '', 'https://soundcloud.com/you/stream');
  route.replaceMain();
  route.mutate();
  route.window.history.pushState(null, '', 'https://soundcloud.com/you/likes');
  route.window.history.pushState(null, '', 'https://soundcloud.com/you/stream');
  route.frames.shift()();
  assert.equal(route.animations.length, 0);
});
