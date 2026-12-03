// Проверяем геометрию при IME и системные отступы без Android-устройства.
const assert = require('node:assert/strict');
const {readFileSync} = require('node:fs');
const {test} = require('node:test');

const install = new Function('window', 'document', 'requestAnimationFrame',
    readFileSync('App/app/shared/mobile_viewport.js', 'utf8'));

function setup(viewport) {
    const frames = [];
    const styles = new Map();
    const root = {dataset: {}, style: {setProperty: (name, value) => styles.set(name, value)}};
    const window = {
        devicePixelRatio: 2,
        innerHeight: 760,
        visualViewport: viewport,
        addEventListener() {},
        dispatchEvent() {},
    };
    install(window, {documentElement: root}, callback => frames.push(callback));
    const insets = {top: 48, right: 0, bottom: 32, left: 0, gesture_left: 96, ime_visible: null};
    return {root, window, styles, setInsets(latest = {}) {
        window.xopilotSetInsets({...insets, ...latest});
        assert.equal(frames.length, 1);
        frames.shift()();
    }};
}

test('native IME state works when both viewport heights have already resized', () => {
    const viewport = {height: 460, scale: 1, addEventListener() {}};
    const {root, window, styles, setInsets} = setup(viewport);
    window.innerHeight = 460;
    setInsets({ime_visible: true});
    assert.equal(styles.get('--app-viewport-height'), '460px');
    assert.equal(styles.get('--safe-bottom'), '0px');
    assert.equal(styles.get('--system-gesture-left'), '48px');
    assert.equal(root.dataset.xopilotIme, 'true');
    window.innerHeight = viewport.height = 760;
    setInsets({ime_visible: false});
    assert.equal(styles.get('--safe-bottom'), '16px');
    assert.equal(root.dataset.xopilotIme, 'false');
});

test('legacy fallback ignores zoom and works without visualViewport', () => {
    const viewport = {height: 460, scale: 1, addEventListener() {}};
    const {root, window, styles, setInsets} = setup(viewport);
    setInsets();
    assert.equal(root.dataset.xopilotIme, 'true');
    viewport.scale = 1.5;
    setInsets();
    assert.equal(root.dataset.xopilotIme, 'false');
    window.visualViewport = undefined;
    setInsets();
    assert.equal(styles.get('--app-viewport-height'), '760px');
});
