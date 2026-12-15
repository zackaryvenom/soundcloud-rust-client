const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const source = fs.readFileSync(path.join(__dirname, '..', 'src', 'main.rs'), 'utf8');

function fragment(start, end) {
  const first = source.indexOf(start);
  const last = source.indexOf(end, first + start.length);
  assert.ok(first >= 0 && last > first, 'search handler must exist');
  return source.slice(first, last);
}

class Element {
  constructor() { this.listeners = {}; this.value = ''; this.focused = false; }
  addEventListener(type, handler) { this.listeners[type] = handler; }
  focus() { this.focused = true; }
}

test('both search fields isolate keyboard events without cancelling text input', () => {
  const fields = { 'station-search': new Element(), 'library-search': new Element() };
  vm.runInNewContext(fragment(
    "        const librarySearch = root.getElementById('library-search');",
    "        const libraryStatus ="
  ), { root: { getElementById: id => fields[id] } });

  for (const field of Object.values(fields)) {
    for (const type of ['keydown', 'keypress', 'keyup']) {
      let stopped = false;
      field.listeners[type]({
        stopPropagation() { stopped = true; },
        preventDefault() { assert.fail('text editing must not be cancelled'); }
      });
      assert.equal(stopped, true);
    }
  }
});

test('search submits an encoded in-page route and ignores blank queries', () => {
  const stationSearch = new Element();
  const form = new Element();
  const routes = [];
  vm.runInNewContext(fragment(
    "        root.getElementById('station-search-form').addEventListener('submit'",
    '        stationNavLinks.forEach'
  ), {
    root: { getElementById: () => form },
    stationSearch,
    URLSearchParams,
    navigateSoundCloud: route => routes.push(route)
  });

  let prevented = false;
  const submit = () => form.listeners.submit({ preventDefault() { prevented = true; } });
  stationSearch.value = '  mix & beats  ';
  submit();
  assert.equal(prevented, true);
  assert.equal(routes[0], '/search?q=mix+%26+beats');
  stationSearch.value = '  ';
  submit();
  assert.equal(routes.length, 1);
  assert.equal(stationSearch.focused, true);
});
