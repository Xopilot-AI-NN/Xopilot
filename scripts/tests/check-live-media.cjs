const assert = require('node:assert/strict');
const {readFileSync} = require('node:fs');
const {join} = require('node:path');
const {test} = require('node:test');
const {setImmediate: flush} = require('node:timers/promises');

const AsyncFunction = Object.getPrototypeOf(async function () {}).constructor;
const install = new AsyncFunction(
    'document', 'window', 'navigator', 'MutationObserver', 'dioxus',
    readFileSync(join(__dirname, '../../App/app/chat/composer/live_media.js'), 'utf8'),
);

function deferred() {
    let resolve, reject;
    const promise = new Promise((ok, fail) => { resolve = ok; reject = fail; });
    return {promise, resolve, reject};
}

class Target {
    listeners = new Map();
    addEventListener(type, fn, capture = false) {
        if (!this.listeners.has(type)) this.listeners.set(type, new Map());
        this.listeners.get(type).set(fn, capture);
    }
    removeEventListener(type, fn, capture = false) {
        const callbacks = this.listeners.get(type);
        if (callbacks?.get(fn) === capture) callbacks.delete(fn);
        if (callbacks?.size === 0) this.listeners.delete(type);
    }
    emit(type, event) {
        for (const fn of this.listeners.get(type)?.keys() ?? []) fn(event);
    }
}

function stream(id, count = 2) {
    const tracks = Array.from({length: count}, () => Object.assign(new Target(), {
        readyState: 'live', muted: false, stops: 0,
        stop() { this.stops++; this.readyState = 'ended'; },
        end() { this.readyState = 'ended'; this.emit('ended'); },
    }));
    return {id, tracks, getTracks: () => tracks, getVideoTracks: () => tracks};
}

function stopped(media) {
    for (const track of media.tracks) {
        assert.equal(track.stops, 1);
        assert.equal(track.listeners.size, 0);
    }
}

class Preview extends Target {
    #stream = null;
    get srcObject() { return this.#stream; }
    set srcObject(value) {
        this.#stream = value;
        this.readyState = 0;
        this.videoWidth = this.videoHeight = 0;
        this.pixels = null;
    }
    showFrame(width = 1920, height = 1080) {
        this.readyState = 2;
        this.videoWidth = width;
        this.videoHeight = height;
        this.pixels = this.srcObject.id;
    }
    play() { return this.playResult ?? Promise.resolve(); }
}

const sourceEvent = (source, pending = false) => ({kind: 'source', source, pending});
const frameEvent = (source = 'off', data = null) => ({kind: 'frame', source, data});

function setup({camera = true, screen = true, hidden = false} = {}) {
    const sent = [], requests = [], draws = [], encodes = [];
    const video = new Preview();
    const panel = {
        isConnected: true, video, inert: false,
        closest(selector) { return selector === '[inert]' && this.inert ? this : null; },
        querySelector(selector) { return selector === 'video.live-preview' ? this.video : null; },
    };
    const document = Object.assign(new Target(), {hidden,
        querySelector: selector => selector === '.live-panel' && panel.isConnected ? panel : null,
    });
    const window = new Target();
    let gesture = false, inbox, observer;
    const canvas = {
        drawError: null,
        encode: pixels => 'data:image/jpeg;base64,' + Buffer.from(pixels).toString('base64'),
    };
    document.createElement = tag => {
        assert.equal(tag, 'canvas');
        return {
            getContext(type) {
                assert.equal(type, '2d');
                return {drawImage(preview, x, y, width, height) {
                    if (canvas.drawError) throw canvas.drawError;
                    assert.equal(preview, panel.video);
                    assert.equal(x, 0);
                    assert.equal(y, 0);
                    assert.equal(preview.pixels, preview.srcObject.id);
                    draws.push({pixels: preview.pixels, width, height});
                }};
            },
            toDataURL(type, quality) {
                assert.equal(type, 'image/jpeg');
                encodes.push({width: this.width, height: this.height, quality});
                return canvas.encode(draws.at(-1).pixels);
            },
        };
    };
    const request = source => constraints => {
        assert.equal(gesture, true, 'device APIs must run in the native click stack');
        assert.deepEqual(constraints, {video: true, audio: false});
        const result = deferred();
        requests.push({source, ...result});
        return result.promise;
    };
    const mediaDevices = {};
    if (camera) mediaDevices.getUserMedia = request('camera');
    if (screen) mediaDevices.getDisplayMedia = request('screen');
    class Observer {
        constructor(callback) { this.notify = callback; observer = this; }
        observe(target, options) {
            assert.equal(target, document);
            assert.deepEqual(options, {subtree: true, childList: true});
            this.active = true;
        }
        disconnect() { this.active = false; }
    }
    const done = install(document, window, {mediaDevices}, Observer, {
        send: event => sent.push(event),
        recv() { inbox = deferred(); return inbox.promise; },
    });
    const command = async kind => { inbox.resolve({kind}); await flush(); };
    return {
        sent, requests, draws, encodes, video, panel, canvas, document, window, done, command,
        click(source, {trusted = true, inside = true, disabled = false} = {}) {
            const button = {
                dataset: {liveSource: source},
                closest: selector => selector === '.live-panel' && inside ? panel : null,
                matches: selector => selector === ':disabled' && disabled,
            };
            gesture = true;
            try {
                document.emit('click', {
                    isTrusted: trusted,
                    target: {closest: selector => selector === 'button[data-live-source]' ? button : null},
                });
            } finally { gesture = false; }
        },
        visibility(value) { document.hidden = value; document.emit('visibilitychange'); },
        mutate() { if (observer.active) observer.notify(); },
        rejectRecv(error) { inbox.reject(error); },
        async frame(expected) {
            const count = sent.length;
            await command('frame');
            assert.deepEqual(sent.slice(count), [expected]);
        },
        async close() { await command('close'); await done; },
        assertClean() {
            assert.equal(document.listeners.size, 0);
            assert.equal(window.listeners.size, 0);
            assert.equal(observer.active, false);
            assert.equal(video.listeners.size, 0);
            assert.equal(video.srcObject, null);
        },
    };
}

test('Escape dismisses only a visible Live panel and leaves IME input alone', async () => {
    const h = setup();
    let prevented = false;
    const event = {key: 'Escape', preventDefault() { prevented = true; }};
    h.document.emit('keydown', {...event, isComposing: true});
    h.panel.inert = true;
    h.document.emit('keydown', event);
    assert.equal(prevented, false);
    h.panel.inert = false;
    h.document.emit('keydown', event);
    assert.equal(prevented, true);
    assert.deepEqual(h.sent.at(-1), {kind: 'dismiss'});
    await h.close();
    h.assertClean();
});

test('delegated trusted clicks request video only; no frames without commands', async () => {
    const h = setup();
    assert.deepEqual(h.sent, [{kind: 'capabilities', camera: true, screen: true}, sourceEvent('off')]);
    assert.deepEqual([...h.document.listeners.get('click').values()], [true]);
    h.click('camera', {inside: false});
    h.click('camera', {trusted: false});
    h.click('camera', {disabled: true});
    h.click('unknown');
    assert.equal(h.requests.length, 0);
    h.click('camera');
    h.click('camera');
    assert.deepEqual(h.requests.map(r => r.source), ['camera']);
    assert.deepEqual(h.sent.at(-1), sourceEvent('camera', true));
    await h.frame(frameEvent());
    const camera = stream('camera');
    h.requests[0].resolve(camera);
    await flush();
    assert.equal(h.video.srcObject, camera);
    assert.equal(h.video.muted, true);
    assert.equal(h.video.playsInline, true);
    assert.deepEqual(h.sent.at(-1), sourceEvent('camera'));
    await h.frame(frameEvent('camera'));
    h.video.showFrame();
    await flush();
    assert.deepEqual(h.draws, []);
    await h.frame(frameEvent('camera', 'Y2FtZXJh'));
    assert.deepEqual(h.draws, [{pixels: 'camera', width: 1024, height: 576}]);
    await h.close();
    stopped(camera);
    h.assertClean();
});

test('switch discards old pixels and ignores late preview failure', async () => {
    const h = setup();
    const playback = deferred();
    const camera = stream('camera');
    h.video.playResult = playback.promise;
    h.click('camera');
    h.requests[0].resolve(camera);
    await flush();
    h.video.showFrame();
    await h.frame(frameEvent('camera', 'Y2FtZXJh'));
    h.click('screen');
    assert.equal(h.requests[1].source, 'screen');
    assert.equal(h.video.srcObject, null);
    stopped(camera);
    await h.frame(frameEvent());
    const screen = stream('screen');
    h.video.playResult = null;
    h.requests[1].resolve(screen);
    await flush();
    const count = h.sent.length;
    playback.reject(new Error('old video interrupted'));
    await flush();
    assert.equal(h.sent.length, count);
    await h.frame(frameEvent('screen'));
    assert.equal(h.draws.length, 1);
    h.video.showFrame(1080, 1920);
    await h.frame(frameEvent('screen', 'c2NyZWVu'));
    assert.deepEqual(h.draws.at(-1), {pixels: 'screen', width: 576, height: 1024});
    screen.tracks[0].end();
    stopped(screen);
    assert.deepEqual(h.sent.at(-1), sourceEvent('off'));
    await h.frame(frameEvent());
    await h.close();
    h.assertClean();
});

test('late success and rejection from superseded requests cannot change the active stream', async () => {
    const h = setup();
    h.click('camera');
    h.click('screen');
    h.click('camera');
    const active = stream('active');
    h.requests[2].resolve(active);
    await flush();
    const count = h.sent.length;
    const stale = stream('stale');
    h.requests[0].resolve(stale);
    h.requests[1].reject(new Error('late denial'));
    await flush();
    stopped(stale);
    assert.equal(h.video.srcObject, active);
    assert.equal(h.sent.length, count);
    await h.close();
    stopped(active);
});

for (const why of ['off', 'hidden', 'pagehide', 'close', 'unmount']) {
    test(`${why} cancels pending capture and stops its late stream`, async () => {
        const h = setup();
        h.click('screen');
        if (why === 'off') h.click('off');
        if (why === 'hidden') h.visibility(true);
        if (why === 'pagehide') { h.window.emit('pagehide'); await h.done; }
        if (why === 'close') await h.close();
        if (why === 'unmount') { h.panel.isConnected = false; h.mutate(); }
        if (why === 'hidden' || why === 'pagehide') {
            assert.deepEqual(h.sent.slice(-2), [sourceEvent('off'), {kind: 'hidden'}]);
        }
        const count = h.sent.length;
        const late = stream('late');
        h.requests[0].resolve(late);
        await flush();
        stopped(late);
        assert.equal(h.video.srcObject, null);
        assert.equal(h.sent.length, count);
        if (why === 'pagehide') await h.command('frame'); // An already outstanding recv may finish.
        assert.equal(h.sent.length, count);
        if (why !== 'pagehide' && why !== 'close') {
            await h.frame(frameEvent());
            await h.close();
        }
        h.assertClean();
    });
}

test('backgrounding stops active capture, deduplicates hidden and never auto-resumes', async () => {
    const h = setup();
    h.click('camera');
    const camera = stream('camera');
    h.requests[0].resolve(camera);
    await flush();
    h.video.showFrame();
    h.visibility(true);
    h.visibility(true);
    h.click('camera');
    stopped(camera);
    assert.equal(h.requests.length, 1);
    assert.deepEqual(h.sent.slice(-2), [sourceEvent('off'), {kind: 'hidden'}]);
    await h.frame(frameEvent());
    h.visibility(false);
    assert.equal(h.requests.length, 1);
    h.click('screen');
    const screen = stream('screen');
    h.requests[1].resolve(screen);
    await flush();
    assert.equal(h.video.srcObject, screen);
    h.window.emit('pagehide');
    await h.done;
    stopped(screen);
    assert.deepEqual(h.sent.slice(-2), [sourceEvent('off'), {kind: 'hidden'}]);
    h.assertClean();
});

test('changing preview nodes stops an active source instead of capturing detached pixels', async () => {
    const h = setup();
    h.click('screen');
    const screen = stream('screen');
    h.requests[0].resolve(screen);
    await flush();
    h.video.showFrame();
    h.panel.video = new Preview();
    await h.frame(frameEvent());
    h.mutate();
    stopped(screen);
    assert.deepEqual(h.sent.at(-1), sourceEvent('off'));
    await h.close();
    h.assertClean();
});

test('unavailable API, device denial, playback error and empty stream report errors', async () => {
    const h = setup({screen: false});
    assert.deepEqual(h.sent[0], {kind: 'capabilities', camera: true, screen: false});
    h.click('screen');
    assert.equal(h.requests.length, 0);
    assert.deepEqual(h.sent.slice(-2), [sourceEvent('off'), {kind: 'error', message: 'Захват экрана недоступен'}]);
    h.click('camera');
    h.requests[0].reject(new Error('permission denied'));
    await flush();
    assert.deepEqual(h.sent.slice(-2), [sourceEvent('off'), {kind: 'error', message: 'permission denied'}]);
    h.click('camera');
    const empty = stream('empty', 0);
    h.requests[1].resolve(empty);
    await flush();
    assert.deepEqual(h.sent.slice(-2), [sourceEvent('off'), {kind: 'error', message: 'Нет активной видеодорожки'}]);
    h.click('camera');
    const camera = stream('camera');
    const play = deferred();
    h.video.playResult = play.promise;
    h.requests[2].resolve(camera);
    await flush();
    play.reject(new Error('cannot play'));
    await flush();
    stopped(camera);
    assert.deepEqual(h.sent.slice(-2), [sourceEvent('off'), {kind: 'error', message: 'cannot play'}]);
    await h.frame(frameEvent());
    await h.close();
    h.assertClean();
});

test('preview error and recv rejection release resources', async () => {
    const h = setup();
    h.click('camera');
    const camera = stream('camera');
    h.requests[0].resolve(camera);
    await flush();
    h.video.error = {message: 'preview failed'};
    h.video.emit('error');
    stopped(camera);
    assert.deepEqual(h.sent.slice(-2), [sourceEvent('off'), {kind: 'error', message: 'preview failed'}]);
    h.click('screen');
    const screen = stream('screen');
    h.requests[1].resolve(screen);
    await flush();
    h.rejectRecv(new Error('bridge dropped'));
    await assert.rejects(h.done, /bridge dropped/);
    stopped(screen);
    h.assertClean();
});

test('JPEG retries are bounded, accept the exact limit, and return null on failure', async () => {
    const h = setup();
    h.click('screen');
    const screen = stream('screen');
    h.requests[0].resolve(screen);
    await flush();
    h.video.showFrame(3840, 2160);
    const max = 'A'.repeat(1_000_000);
    const jpeg = data => `data:image/jpeg;base64,${data}`;
    h.canvas.encode = () => jpeg(h.encodes.at(-1).width > 640 ? max + 'AAAA' : max);
    await h.frame(frameEvent('screen', max));
    assert.deepEqual(h.encodes, [
        {width: 1024, height: 576, quality: 0.8},
        {width: 1024, height: 576, quality: 0.55},
        {width: 640, height: 360, quality: 0.55},
    ]);
    for (const invalid of [jpeg(max + 'AAAA'), 'data:image/png;base64,AAAA', jpeg('')]) {
        const attempts = h.encodes.length;
        h.canvas.encode = () => invalid;
        await h.frame(frameEvent('screen'));
        assert.equal(h.encodes.length - attempts, 3);
    }
    h.canvas.drawError = new Error('tainted canvas');
    await h.frame(frameEvent('screen'));
    h.canvas.drawError = null;
    screen.tracks.forEach(track => { track.muted = true; });
    const attempts = h.encodes.length;
    await h.frame(frameEvent('screen'));
    assert.equal(h.encodes.length, attempts);
    await h.close();
    stopped(screen);
});
