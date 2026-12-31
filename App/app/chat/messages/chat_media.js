// Only the typed Rust bridge supplies bytes; the DOM never supplies a URL or path.
const receive = async () => {
    let timer;
    try {
        return await Promise.race([dioxus.recv(), new Promise((_, reject) => {
            timer = setTimeout(() => reject(new Error('Media bridge timed out')), 10000);
        })]);
    } finally {
        clearTimeout(timer);
    }
};

let release;
try {
    const {id, mime, length} = await receive();
    const card = document.getElementById(id);
    const media = card?.querySelector('audio, video');
    const status = card?.querySelector('[data-chat-media-status]');
    const load = card?.querySelector('[data-chat-media-load]');
    const types = ['audio/mpeg', 'audio/wav', 'audio/ogg', 'audio/flac', 'audio/mp4', 'video/mp4', 'video/webm'];
    if (!media || !status || !load || !types.includes(mime) || !Number.isSafeInteger(length) ||
        length <= 0 || length > 32 * 1024 * 1024) throw new Error('Invalid media transfer');

    let bytes = new Uint8Array(length);
    let offset = 0;
    dioxus.send(true);
    for (;;) {
        const chunk = await receive();
        if (!card.isConnected) throw new Error('Media card was removed');
        if (chunk === null) break;
        if (typeof chunk !== 'string' || !chunk.length || chunk.length > 256 * 1024) {
            throw new Error('Invalid media chunk');
        }
        const raw = atob(chunk);
        if (raw.length > length - offset) throw new Error('Media exceeds declared length');
        for (let i = 0; i < raw.length; i++) bytes[offset++] = raw.charCodeAt(i);
        dioxus.send(true);
    }
    if (offset !== length) throw new Error('Incomplete media');

    // Keep a bounded registry of prepared players so multiple local players can stay visible.
    const registryKey = Symbol.for('xopilot.chat.media');
    const registry = window[registryKey] ?? new Map();
    window[registryKey] = registry;
    registry.get(id)?.release?.();
    const url = URL.createObjectURL(new Blob([bytes], {type: mime}));
    bytes = null;
    const observer = new MutationObserver(() => { if (!card.isConnected) release(); });
    const pauseOthers = () => {
        for (const [otherId, entry] of registry) {
            if (otherId !== id) entry.pause?.();
        }
    };
    const failure = () => {
        release();
        status.textContent = 'Не удалось воспроизвести медиа. Возможно, WebKit не поддерживает кодек.';
    };
    const entry = {
        pause: () => media.pause(),
        release: () => {
            if (registry.get(id) !== entry) return;
            registry.delete(id);
            observer.disconnect();
            window.removeEventListener('pagehide', release);
            media.removeEventListener('error', failure);
            media.removeEventListener('play', pauseOthers);
            media.pause();
            media.removeAttribute('src');
            media.load();
            URL.revokeObjectURL(url);
            media.hidden = true;
            load.hidden = false;
            status.textContent = '';
        },
    };
    release = entry.release;
    registry.set(id, entry);
    observer.observe(document, {childList: true, subtree: true});
    window.addEventListener('pagehide', release);
    media.addEventListener('error', failure);
    media.addEventListener('play', pauseOthers);
    status.textContent = '';
    media.src = url;
    media.hidden = false;
    load.hidden = true;
    dioxus.send(true);
} catch (_) {
    release?.();
    dioxus.send(false);
}
