// Проверяем распознавание жеста и его конфликты без подключения телефона.
const assert = require('node:assert/strict');
const {readFileSync} = require('node:fs');
const {test} = require('node:test');

const AsyncFunction = Object.getPrototypeOf(async function () {}).constructor;
const install = new AsyncFunction(
    'document', 'window', 'history', 'location', 'MutationObserver', 'dioxus',
    readFileSync('App/app/menu/drawer_swipe.js', 'utf8') + '\n' +
        readFileSync('App/app/shared/session_lifecycle.js', 'utf8'),
);

function setup(platform = 'android') {
    const listeners = new Map();
    const windowListeners = new Map();
    const sent = [];
    const zones = [];
    const app = {
        dataset: {platform, ready: 'true'},
        getBoundingClientRect: () => ({left: 0, right: 400, top: 0, bottom: 760}),
    };
    const options = {overlay: false, control: false, selected: false, systemLeft: 0};
    const main = {getBoundingClientRect: () => ({left: 12, top: 80, bottom: 720})};
    const document = {
        documentElement: {dataset: {}, style: {setProperty() {}}},
        querySelector(selector) {
            if (selector === '.floating-scrim') return options.scrim;
            if (selector === '.drawer-layer') return options.layer;
            if (selector === '.app') return app;
            if (selector === '.app main.main') return main;
            if (selector.startsWith('.drawer-layer') && options.overlay) return {};
            return null;
        },
        addEventListener(type, callback) {
            if (!listeners.has(type)) listeners.set(type, []);
            listeners.get(type).push(callback);
        },
        getElementById() { return null; },
    };
    const window = {
        addEventListener(type, callback) { windowListeners.set(type, callback); },
        requestAnimationFrame(callback) { callback(); },
        innerHeight: 760,
        visualViewport: {height: 760, scale: 1},
        devicePixelRatio: 2,
        getSelection: () => ({isCollapsed: !options.selected}),
        getComputedStyle: () => ({getPropertyValue: () => `${options.systemLeft}px`}),
    };
    void install(document, window, {pushState() {}}, {}, class { observe() {} }, {
        send: event => (event.kind === 'drawer_edge' ? zones : sent).push(event),
    });
    const target = {closest: selector => {
        if (selector === '.app') return app;
        return options.control;
    }};
    const finger = (clientX, clientY, identifier = 1) => ({clientX, clientY, identifier});
    return {
        sent, zones, options, listeners, finger, root: document.documentElement, window,
        windowListeners,
        updateInsets() { windowListeners.get('xopilot-insets')(); },
        event(type, touches, changedTouches = []) {
            for (const callback of listeners.get(type) ?? []) callback({target, touches, changedTouches});
        },
    };
}

test('menu opens at the end of a rightward swipe from the left side of chat', () => {
    const {event, finger, sent} = setup();
    event('touchstart', [finger(42, 200)]);
    event('touchmove', [finger(135, 215)]);
    assert.deepEqual(sent, []);
    event('touchend', [], [finger(170, 216)]);
    assert.deepEqual(sent, [{kind: 'open_drawer'}]);
});

test('scrolls, touches in controls, overlays and cancelled gestures leave the menu closed', () => {
    for (const reason of ['vertical', 'early vertical', 'reverse', 'short', 'middle', 'overlay', 'control', 'selected', 'cancel', 'two fingers', 'different finger', 'visibility']) {
        const {event, finger, sent, options} = setup();
        options.overlay = reason === 'overlay';
        options.control = reason === 'control';
        options.selected = reason === 'selected';
        event('touchstart', [finger(reason === 'middle' ? 180 : 42, 200)]);
        if (reason === 'vertical') event('touchmove', [finger(45, 260)]);
        if (reason === 'early vertical') event('touchmove', [finger(45, 221)]);
        if (reason === 'cancel') event('touchcancel', []);
        if (reason === 'two fingers') event('touchstart', [finger(42, 200), finger(140, 200, 2)]);
        if (reason === 'visibility') event('visibilitychange');
        const end = {reverse: 12, short: 70}[reason] ?? 225;
        event('touchend', [], [finger(end, 200, reason === 'different finger' ? 2 : 1)]);
        assert.deepEqual(sent, [], reason);
    }
    assert.equal(setup('desktop').listeners.has('touchstart'), false);
});

test('the Android exclusion follows system gesture insets without shrinking the swipe zone', () => {
    const {event, finger, sent, zones, options, updateInsets} = setup();
    options.systemLeft = 72;
    updateInsets();
    assert.deepEqual(zones.at(-1), {kind: 'drawer_edge', edge: {top: 640, bottom: 960, width: 152}});
    event('touchstart', [finger(60, 200)]);
    event('touchend', [], [finger(200, 200)]);
    assert.deepEqual(sent, [{kind: 'open_drawer'}]);
    event('touchstart', [finger(96, 200)]);
    event('touchend', [], [finger(210, 200)]);
    assert.deepEqual(sent, [{kind: 'open_drawer'}, {kind: 'open_drawer'}]);
});

test('the left edge opens the drawer with the keyboard visible', () => {
    const {event, finger, sent, options, zones, root, window, updateInsets} = setup();
    options.systemLeft = 48;
    root.dataset.xopilotIme = 'true';
    window.visualViewport.height = 360;
    updateInsets();
    assert.deepEqual(zones.at(-1), {kind: 'drawer_edge', edge: {top: 280, bottom: 600, width: 104}});
    assert.equal(root.dataset.xopilotDrawerEdge, 'true');
    event('touchstart', [finger(1, 220)]);
    event('touchmove', [finger(90, 224)]);
    event('touchend', [], [finger(150, 224)]);
    assert.deepEqual(sent, [{kind: 'open_drawer'}]);

    options.overlay = true;
    updateInsets();
    assert.deepEqual(zones.at(-1), {kind: 'drawer_edge', edge: null});
    assert.equal(root.dataset.xopilotDrawerEdge, 'false');
});

test('the swipe band is 160 pixels wide from the top to the bottom of the app', () => {
    const {event, finger, sent, options, zones, updateInsets} = setup();
    options.systemLeft = 48;
    updateInsets();
    assert.deepEqual(zones.at(-1).edge, {top: 640, bottom: 960, width: 104});
    for (const y of [1, 400, 759]) {
        event('touchstart', [finger(159, y)]);
        event('touchend', [], [finger(290, y)]);
    }
    for (const [x, y] of [[160, 400], [120, -1], [120, 760]]) {
        event('touchstart', [finger(x, y)]);
        event('touchend', [], [finger(290, y)]);
    }
    assert.deepEqual(sent, Array.from({length: 3}, () => ({kind: 'open_drawer'})));
});

test('Android back closes a popup before navigating and consumes the native event', () => {
    const {windowListeners, sent, options} = setup();
    const back = windowListeners.get('xopilot-back');
    const event = new Event('xopilot-back', {cancelable: true});
    options.scrim = {click() { options.scrim = null; }};
    back(event);
    assert.equal(event.defaultPrevented, true);
    assert.equal(options.scrim, null);
    assert.deepEqual(sent, []);
    back(new Event('xopilot-back', {cancelable: true}));
    assert.deepEqual(sent, [{kind: 'back', scrolls: {}, chat_scroll: 0}]);
    assert.equal(setup('desktop').windowListeners.has('xopilot-back'), false);
});

test('resume cancels a stale finger and restores the gesture zone', () => {
    const {event, finger, sent, zones, windowListeners} = setup();
    event('touchstart', [finger(42, 200)]);
    event('touchmove', [finger(135, 215)]);
    const before = zones.length;
    windowListeners.get('xopilot-resume')();
    assert.equal(zones.length, before + 1);
    event('touchend', [], [finger(170, 216)]);
    assert.deepEqual(sent, []);
    event('touchstart', [finger(42, 200)]);
    event('touchend', [], [finger(170, 216)]);
    assert.deepEqual(sent, [{kind: 'open_drawer'}]);
});

test('drawer coalesces touch samples, measures once and drops pending frames on cancel', () => {
    const {window, options, event, finger} = setup();
    const frames = [];
    window.requestAnimationFrame = fn => frames.push(fn);
    let measures = 0;
    const drawer = {style: {}, getBoundingClientRect() { measures++; return {width: 280}; }};
    const scrim = {style: {}};
    options.layer = {style: {}, dataset: {}, querySelector: name => name === '.drawer' ? drawer : scrim};
    event('touchstart', [finger(20, 200)]);
    for (const x of [40, 65, 90]) event('touchmove', [finger(x, 200)]);
    assert.equal(frames.length, 1);
    frames.shift()();
    assert.equal(drawer.style.transform, 'translate3d(-210px, 0, 0)');
    assert.equal(scrim.style.opacity, '0.25');
    assert.equal(options.layer.dataset.dragging, 'open');
    event('touchmove', [finger(120, 200)]);
    frames.shift()();
    assert.equal(measures, 1);
    event('touchmove', [finger(150, 200)]);
    event('touchcancel', []);
    frames.shift()();
    assert.equal(drawer.style.transform, '');
    assert.equal(scrim.style.opacity, '');
    assert.equal(options.layer.dataset.dragging, undefined);
});
