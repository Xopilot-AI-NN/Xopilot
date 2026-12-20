const host = document.getElementById('chat-reply-effects');
if (!host?.parentElement || window.xopilotReplyTail?.host === host) return;
window.xopilotReplyTail?.dispose();
const scope = host.parentElement;
const motion = matchMedia('(prefers-reduced-motion: reduce)');
const lifetime = new AbortController();
const signal = lifetime.signal;
const selector = '[data-reply-tail]';
const range = document.createRange();
const segmenter = typeof Intl.Segmenter === 'function' ? new Intl.Segmenter() : null;
const flare = document.createElement('span');
flare.className = 'reply-tail-flare';
host.append(flare);

let target = null;
let tailChanged = false;
let frame = 0;
let previous = null;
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

function hideFlare() {
    previous = null;
    host.removeAttribute('data-live');
}

function update() {
    frame = 0;
    if (!host.isConnected) { dispose(); return; }
    const writing = tailChanged;
    tailChanged = false;
    const next = target?.isConnected && target.matches(selector) ? target : scope.querySelector(selector);
    if (next !== target) {
        if (target) resize?.unobserve(target);
        if (next) resize?.observe(next);
        target = next;
    }
    if (!target) {
        hideFlare();
        stream = null;
        return;
    }
    const newStream = stream !== target.dataset.replyTail;
    if (newStream) hideFlare();
    stream = target.dataset.replyTail;
    const point = caretRect(target);
    // Do not retain detached text nodes between Markdown patches.
    range.selectNodeContents(flare);
    const bounds = host.getBoundingClientRect();
    if (!point || point.x < bounds.left || point.x > bounds.right || point.y < bounds.top || point.y > bounds.bottom) {
        hideFlare();
        return;
    }
    const direction = getComputedStyle(target).direction === 'rtl' ? -1 : 1;
    const x = point.x - bounds.left + direction * 6;
    const y = point.y - bounds.top;
    const position = `translate3d(${x}px, ${y}px, 0)`;
    if (!previous || Math.abs(x - previous.x) > 0.5 || Math.abs(y - previous.y) > 0.5) {
        // Ease short advances only. Wraps and scrolls must snap to the new line.
        const glide = writing && previous && Math.abs(y-previous.y)<2 && Math.abs(x-previous.x)<100;
        flare.style.transition = glide ? 'transform 85ms cubic-bezier(.16,.76,.27,1)' : 'none';
        flare.style.transform = position;
        previous = { x, y };
    }
    host.setAttribute('data-live', '');
}

const observer = new MutationObserver(records => {
    let relevant = false;
    let inTarget = false;
    for (const record of records) {
        const node = record.target;
        if (host.contains(node)) continue;
        const el = node.nodeType === Node.ELEMENT_NODE ? node : node.parentElement;
        if (el?.closest?.('.message-duration')) continue;
        if (!target?.isConnected) {
            relevant = true;
            inTarget = true;
            break;
        }
        if (target.contains(node)) {
            relevant = true;
            inTarget = true;
            break;
        }
        if (record.type === 'attributes' || (record.type === 'childList' && (record.addedNodes.length || record.removedNodes.length))) {
            relevant = true;
        }
    }
    if (relevant) queue(inTarget);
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
    hideFlare();
}

function dispose() {
    lifetime.abort();
    observer.disconnect();
    resize?.disconnect();
    if (frame) cancelAnimationFrame(frame);
    hideFlare();
    host.replaceChildren();
    if (window.xopilotReplyTail?.host === host) delete window.xopilotReplyTail;
}

window.xopilotReplyTail = { host, dispose };
scope.addEventListener('scroll', () => { if (target) queue(); }, { signal, passive: true, capture: true });
window.addEventListener('resize', () => { if (target) queue(); }, { signal, passive: true });
resize?.observe(host);
motion.addEventListener('change', preferences, { signal });
preferences();
