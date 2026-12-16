const host = document.getElementById('chat-reply-effects');
if (!host?.parentElement || window.xopilotReplyTail?.host === host) return;
window.xopilotReplyTail?.dispose();
const scope = host.parentElement;
const motion = matchMedia('(prefers-reduced-motion: reduce)');
const lifetime = new AbortController();
const signal = lifetime.signal;
const selector = '[data-reply-tail]';
const glyphs = Array.from('✦✧⋆·∗');
const maxParticles = 16;
const pool = [];
const range = document.createRange();
const segmenter = typeof Intl.Segmenter === 'function' ? new Intl.Segmenter() : null;
const flare = document.createElement('span');
flare.className = 'reply-tail-flare';
host.append(flare);

let target = null;
let tailChanged = false;
let frame = 0;
let nextBurst = 0;
let stream = null;

function queue(changed = false) {
    if (motion.matches || signal.aborted) return;
    tailChanged ||= changed;
    if (!frame) frame = requestAnimationFrame(update);
}

// Find the last visible grapheme in the rendered Markdown, not in the source string.
function caretRect(element) {
    const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT);
    let leaf = element;
    while (leaf.lastChild) leaf = leaf.lastChild;
    walker.currentNode = leaf;
    for (let node = leaf.nodeType === Node.TEXT_NODE ? leaf : walker.previousNode(); node; node = walker.previousNode()) {
        let end = node.length;
        let start = Math.max(0, end - 96);
        let tail = node.substringData(start, end - start).trimEnd();
        if (!tail && start) {
            end = node.data.trimEnd().length;
            start = Math.max(0, end - 96);
            tail = node.substringData(start, end - start);
        }
        if (!tail) continue;
        end = start + tail.length;
        const last = segmenter?.segment(tail).containing(tail.length - 1);
        const fallback = tail.codePointAt(tail.length - 2) > 0xffff ? 2 : 1;
        const grapheme = last ? start + last.index : end - fallback;
        range.setStart(node, grapheme);
        range.setEnd(node, end);
        const glyph = [...range.getClientRects()].pop();
        if (!glyph?.height) continue;
        range.collapse(false);
        const caret = range.getClientRects()[0];
        // At a wrapped line boundary a collapsed range may be on the next line.
        const sameLine = caret && caret.bottom > glyph.top && caret.top < glyph.bottom;
        const x = sameLine ? caret.x : getComputedStyle(node.parentElement).direction === 'rtl' ? glyph.left : glyph.right;
        const y = glyph.top + glyph.height * .54;
        const code = node.parentElement.closest('pre');
        if (code) {
            const clip = code.getBoundingClientRect();
            if (x < clip.left || x > clip.right || y < clip.top || y > clip.bottom) return null;
        }
        return { x, y };
    }
    return null;
}

function emit(x, y, direction) {
    if (typeof Element.prototype.animate !== 'function') return;
    let slot = pool.find(item => !item.animation || ['finished', 'idle'].includes(item.animation.playState));
    if (!slot) {
        if (pool.length >= maxParticles) return;
        const node = document.createElement('span');
        node.className = 'reply-tail-particle';
        host.append(node);
        slot = { node, animation: null };
        pool.push(slot);
    }
    slot.animation?.cancel();
    slot.node.textContent = glyphs[Math.floor(Math.random() * glyphs.length)];
    const dx = (Math.random() - .28) * 56;
    const dy = (14 + Math.random() * 22) * direction;
    const angle = (Math.random() - .5) * 140;
    const zoom = .76 + Math.random() * .34;
    const place = (left, top, size, rotation) =>
        `translate3d(${left}px, ${top}px, 0) translate(-50%, -50%) rotate(${rotation}deg) scale(${size})`;
    slot.animation = slot.node.animate([
        { opacity: 0, transform: place(x, y, zoom * .6, angle * .18) },
        { offset: .2, opacity: .98, transform: place(x + dx * .18, y + dy * .2, zoom, angle * .35) },
        { offset: .58, opacity: .78, transform: place(x + dx * .62, y + dy * .72, zoom * .72, angle * .72) },
        { opacity: 0, transform: place(x + dx, y + dy, .16, angle) },
    ], { duration: 400 + Math.random() * 200, easing: 'cubic-bezier(.2, .54, .33, .96)' });
}

function update(now) {
    frame = 0;
    if (!host.isConnected) { dispose(); return; }
    const changed = tailChanged;
    tailChanged = false;
    const next = target?.isConnected && target.matches(selector) ? target : scope.querySelector(selector);
    if (next !== target) {
        if (target) resize?.unobserve(target);
        if (next) resize?.observe(next);
        target = next;
    }
    if (!target) {
        host.removeAttribute('data-live');
        stream = null;
        return;
    }
    const newStream = stream !== target.dataset.replyTail;
    if (newStream) nextBurst = 0;
    stream = target.dataset.replyTail;
    const point = caretRect(target);
    // Do not retain detached text nodes between Markdown patches.
    range.selectNodeContents(flare);
    const bounds = host.getBoundingClientRect();
    if (!point || point.x < bounds.left || point.x > bounds.right || point.y < bounds.top || point.y > bounds.bottom) {
        host.removeAttribute('data-live');
        return;
    }
    const x = point.x - bounds.left + 2;
    const y = point.y - bounds.top;
    flare.style.transform = `translate3d(${x}px, ${y}px, 0)`;
    host.setAttribute('data-live', '');
    if ((changed || newStream) && now >= nextBurst) {
        nextBurst = now + 76;
        emit(x, y, -1);
        emit(x, y, 1);
    }
}

const observer = new MutationObserver(records => {
    const outside = records.filter(record => !host.contains(record.target));
    if (outside.length) queue(!target?.isConnected || outside.some(record => target.contains(record.target)));
});
const resize = typeof ResizeObserver === 'function' ? new ResizeObserver(() => { if (target) queue(); }) : null;

function preferences() {
    if (!motion.matches) {
        observer.observe(scope, { childList: true, subtree: true, characterData: true, attributeFilter: ['data-reply-tail'] });
        queue(true);
        return;
    }
    observer.disconnect();
    if (target) resize?.unobserve(target);
    target = null;
    stream = null;
    if (frame) cancelAnimationFrame(frame);
    frame = 0;
    tailChanged = false;
    host.removeAttribute('data-live');
    for (const slot of pool) slot.animation?.cancel();
}

function dispose() {
    lifetime.abort();
    observer.disconnect();
    resize?.disconnect();
    if (frame) cancelAnimationFrame(frame);
    for (const slot of pool) slot.animation?.cancel();
    host.replaceChildren();
    host.removeAttribute('data-live');
    if (window.xopilotReplyTail?.host === host) delete window.xopilotReplyTail;
}

window.xopilotReplyTail = { host, dispose };
scope.addEventListener('scroll', () => { if (target) queue(); }, { signal, passive: true, capture: true });
window.addEventListener('resize', () => { if (target) queue(); }, { signal, passive: true });
resize?.observe(host);
motion.addEventListener('change', preferences, { signal });
preferences();
