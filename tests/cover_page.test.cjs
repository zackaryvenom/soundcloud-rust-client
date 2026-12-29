const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');

test('the cover spans the window with a hole for each visible outline', () => {
    const source = fs.readFileSync(path.join(__dirname, '../src/ui/stage.js'), 'utf8');
    const coverPath = new Function(`return ${source.match(/const coverPath = ([\s\S]*?\.join\(''\));/)[1]}`)();
    const d = coverPath(1280, 800, [{ left: 230, top: 20, right: 1260, bottom: 660 }, { left: 0, top: 0, right: 0, bottom: 0 }]);
    assert.match(d, /^M0 0H1280V800H0zM254 22h982a[^M]*z$/);
});
