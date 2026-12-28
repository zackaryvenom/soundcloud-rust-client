const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');

test('the page is cut to the main pane wherever it has scrolled', () => {
    const source = fs.readFileSync(path.join(__dirname, '../src/ui/stage.js'), 'utf8');
    const body = source.match(/const clipPage = (\(\) => \{[\s\S]*?\n        \});/)[1];
    const box = (left, top, right, bottom) => ({ getBoundingClientRect: () => ({ left, top, right, bottom }) });
    const app = Object.assign(box(0, -500, 1280, 1500), { style: {} });
    const clip = new Function('document', 'pane', `return ${body}`)({ getElementById: () => app }, box(230, 20, 1260, 660));
    clip();
    assert.strictEqual(app.style.clipPath, 'inset(520px 20px 840px 230px round 24px)');
});
