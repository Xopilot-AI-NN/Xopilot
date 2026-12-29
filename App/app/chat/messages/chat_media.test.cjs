const {test} = require('node:test');
const assert = require('node:assert/strict');
const {readFileSync} = require('node:fs');
const {join} = require('node:path');
const {runInNewContext} = require('node:vm');
const script = readFileSync(join(__dirname, 'chat_media.js'), 'utf8');

function webView() {
    const window = new EventTarget();
    const cards = new Map();
    const watchers = new Set();
    const blobs = new Map();
    let nextUrl = 0;
    function card(id) {
        const media = Object.assign(new EventTarget(), {
            hidden: true, pauses: 0, resets: 0,
            play() { assert.fail('Must never autoplay'); },
            pause() { this.pauses++; },
            load() { this.resets++; },
            removeAttribute(attr) { delete this[attr]; },
        });
        const load = {hidden: false};
        const status = {textContent: ''};
        const view = {isConnected: true, querySelector(sel) {
            return {'audio, video': media, '[data-chat-media-status]': status, '[data-chat-media-load]': load}[sel];
        }};
        cards.set(id, view);
        return {media, load, status, detach() {
            view.isConnected = false;
            for (const watcher of watchers) watcher();
        }};
    }
    async function send(messages) {
        const acks = [];
        await runInNewContext(`(async () => {\n${script}\n})()`, {
            window, document: {getElementById: id => cards.get(id)},
            Blob, atob, setTimeout, clearTimeout,
            URL: {
                createObjectURL(blob) { const url = `blob:test/${++nextUrl}`; blobs.set(url, blob); return url; },
                revokeObjectURL(url) { assert.ok(blobs.delete(url)); },
            },
            MutationObserver: class {
                constructor(callback) { this.callback = callback; }
                observe() { watchers.add(this.callback); }
                disconnect() { watchers.delete(this.callback); }
            },
            dioxus: {recv: async () => messages.shift(), send: value => acks.push(value)},
        });
        return acks;
    }
    return {window, blobs, card, send, watchers};
}

const init = (id, mime = 'audio/wav', length = 3) => ({id, mime, length});

test('loads bounded blobs without autoplay, pauses other players on play, and frees detached players', async () => {
    const {card, send, blobs, watchers} = webView();
    const first = card('first');
    const second = card('second');
    assert.deepEqual(await send([init('first'), 'AQI=', 'Aw==', null]), [true, true, true, true]);
    assert.equal(first.media.hidden, false);
    assert.equal(first.load.hidden, true);
    const blob = blobs.get(first.media.src);
    assert.equal(blob.type, 'audio/wav');
    assert.deepEqual([...new Uint8Array(await blob.arrayBuffer())], [1, 2, 3]);
    assert.deepEqual(await send([init('second', 'video/mp4'), 'AQID', null]), [true, true, true]);
    assert.equal(first.media.hidden, false);
    assert.equal(second.media.hidden, false);
    assert.equal(blobs.size, 2);
    second.media.dispatchEvent(new Event('play'));
    assert.equal(first.media.pauses, 1);
    assert.equal(second.media.pauses, 0);
    first.detach();
    assert.equal(first.media.src, undefined);
    assert.equal(first.load.hidden, false);
    assert.equal(blobs.size, 1);
    second.detach();
    assert.equal(second.media.pauses, 1);
    assert.equal(blobs.size, 0);
    assert.equal(watchers.size, 0);
});

test('reports decoder error and revokes the blob on error or pagehide', async () => {
    const {window, card, send, blobs} = webView();
    const player = card('player');
    await send([init('player'), 'AQID', null]);
    player.media.dispatchEvent(new Event('error'));
    assert.match(player.status.textContent, /WebKit/);
    assert.equal(player.media.hidden, true);
    assert.equal(player.load.hidden, false);
    assert.equal(blobs.size, 0);
    await send([init('player'), 'AQID', null]);
    assert.equal(player.status.textContent, '');
    window.dispatchEvent(new Event('pagehide'));
    assert.equal(blobs.size, 0);
    assert.equal(player.media.src, undefined);
});

test('refuses non-media MIME, oversized, truncated and invalid chunks before creating URLs', async () => {
    const {card, send, blobs} = webView();
    const player = card('player');
    for (const [messages, expected] of [
        [[init('player', 'text/html')], [false]],
        [[init('player', 'video/mp4', 32 * 1024 * 1024 + 1)], [false]],
        [[init('player'), 'AQI=', null], [true, true, false]],
        [[init('player'), 'AQIDBA=='], [true, false]],
        [[init('player'), 'file:///etc/passwd'], [true, false]],
    ]) {
        assert.deepEqual(await send(messages), expected);
        assert.equal(blobs.size, 0);
        assert.equal(player.media.src, undefined);
    }
});
