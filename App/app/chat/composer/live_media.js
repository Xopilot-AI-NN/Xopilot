// Поток принадлежит одному document::eval. В Rust отправляются только снимки по запросу.
const devices = navigator.mediaDevices;
const methods = {camera: 'getUserMedia', screen: 'getDisplayMedia'};
const capabilities = {
    camera: typeof devices?.getUserMedia === 'function',
    screen: typeof devices?.getDisplayMedia === 'function',
};
const send = event => dioxus.send(event);
const reportSource = (source, pending = false) => send({kind: 'source', source, pending});
const stopTracks = stream => stream.getTracks().forEach(track => track.stop());
let selection = null;
let closed = false;
let reportedHidden = false;

function clearSource() {
    const previous = selection;
    selection = null;
    if (!previous?.stream) return;
    previous.unlisten();
    stopTracks(previous.stream);
    if (previous.video.srcObject === previous.stream) previous.video.srcObject = null;
}

function stopSource() {
    clearSource();
    reportSource('off');
}

function stillMounted({panel, video}) {
    return panel.isConnected && panel.querySelector('video.live-preview') === video;
}

function usable(request) {
    return !closed && !document.hidden && selection === request && stillMounted(request);
}

function fail(request, error) {
    if (!usable(request)) return;
    stopSource();
    send({kind: 'error', message: error?.message || String(error)});
}

async function selectSource(source, panel, video) {
    const request = {source, panel, video, stream: null};
    selection = request;
    try {
        reportSource(source, true);
        if (!capabilities[source]) {
            throw new Error(source === 'camera' ? 'Камера недоступна' : 'Захват экрана недоступен');
        }
        // Вызов до первого await: getDisplayMedia требует активацию от этого click.
        const stream = await devices[methods[source]]({video: true, audio: false});
        if (!usable(request)) {
            // Браузерный диалог нельзя отменить из JS; поздний поток нельзя присоединять.
            stopTracks(stream);
            if (selection === request) stopSource();
            return;
        }
        const tracks = stream.getVideoTracks();
        const ended = () => { if (selection === request) stopSource(); };
        const failed = () => fail(request, video.error || new Error('Ошибка предпросмотра'));
        request.stream = stream;
        request.tracks = tracks;
        request.unlisten = () => {
            tracks.forEach(track => track.removeEventListener('ended', ended));
            video.removeEventListener('error', failed);
        };
        if (!tracks.length || tracks.some(track => track.readyState !== 'live')) {
            throw new Error('Нет активной видеодорожки');
        }
        tracks.forEach(track => track.addEventListener('ended', ended));
        video.addEventListener('error', failed);
        video.muted = true;
        video.playsInline = true;
        video.srcObject = stream;
        reportSource(source);
        await video.play();
    } catch (error) {
        fail(request, error);
    }
}

function onClick(event) {
    if (closed || document.hidden || !event.isTrusted) return;
    const button = event.target?.closest?.('button[data-live-source]');
    const panel = button?.closest('.live-panel');
    if (!panel || button.matches(':disabled')) return;
    const source = button.dataset.liveSource;
    if (source === 'off') {
        stopSource();
    } else if (source === 'camera' || source === 'screen') {
        const video = panel.querySelector('video.live-preview');
        if (!video) return;
        if (selection?.source === source && selection.video === video) return;
        clearSource();
        void selectSource(source, panel, video);
    }
}

function onKeydown(event) {
    if (closed || event.defaultPrevented || event.isComposing || event.key !== 'Escape') return;
    const panel = document.querySelector('.live-panel');
    if (!panel || panel.closest('[inert]')) return;
    event.preventDefault();
    send({kind: 'dismiss'});
}

function onHidden() {
    if (selection) stopSource();
    if (!reportedHidden) {
        reportedHidden = true;
        send({kind: 'hidden'});
    }
}

function onVisibility() {
    if (document.hidden) onHidden();
    else reportedHidden = false;
}

function snapshot() {
    const request = selection;
    const frame = {kind: 'frame', source: 'off', data: null};
    if (!request?.stream || !usable(request)) return frame;
    const {video, stream, tracks} = request;
    if (video.srcObject !== stream || !tracks.some(track => track.readyState === 'live')) return frame;
    frame.source = request.source;
    if (video.readyState < 2 || !video.videoWidth || !video.videoHeight ||
        !tracks.some(track => track.readyState === 'live' && !track.muted)) return frame;
    try {
        // srcObject сбрасывает readyState. Рисуем только текущий кадр и без await,
        // чтобы смена источника не могла обогнать кодирование и отправку.
        const canvas = document.createElement('canvas');
        const context = canvas.getContext('2d');
        const prefix = 'data:image/jpeg;base64,';
        const longest = Math.max(video.videoWidth, video.videoHeight);
        for (const [limit, quality] of [[1024, 0.8], [1024, 0.55], [640, 0.55]]) {
            const scale = Math.min(1, limit / longest);
            canvas.width = Math.max(1, Math.round(video.videoWidth * scale));
            canvas.height = Math.max(1, Math.round(video.videoHeight * scale));
            context.drawImage(video, 0, 0, canvas.width, canvas.height);
            const jpeg = canvas.toDataURL('image/jpeg', quality);
            if (jpeg.startsWith(prefix) && jpeg.length > prefix.length &&
                jpeg.length <= prefix.length + 1_000_000) {
                frame.data = jpeg.slice(prefix.length);
                break;
            }
        }
    } catch (_) {
        // Нет доступного кадра (например, захват защищённого содержимого).
    }
    return frame;
}

async function receive() {
    while (!closed) {
        const command = await dioxus.recv();
        if (closed || command == null || command.kind === 'close') return;
        if (command.kind === 'off') stopSource();
        if (command.kind === 'frame') {
            const frame = snapshot();
            if (command.id != null) frame.id = command.id;
            send(frame);
        }
    }
}

let finishPage;
const pageEnd = new Promise(resolve => { finishPage = resolve; });
function onPageHide() {
    closed = true;
    try {
        onHidden();
    } finally {
        finishPage();
    }
}

const observer = new MutationObserver(() => {
    if (selection && !stillMounted(selection)) stopSource();
});
try {
    document.addEventListener('click', onClick, true);
    document.addEventListener('visibilitychange', onVisibility);
    document.addEventListener('keydown', onKeydown);
    window.addEventListener('pagehide', onPageHide);
    observer.observe(document, {childList: true, subtree: true});
    send({kind: 'capabilities', ...capabilities});
    reportSource('off');
    onVisibility();
    await Promise.race([receive(), pageEnd]);
} finally {
    closed = true;
    observer.disconnect();
    document.removeEventListener('click', onClick, true);
    document.removeEventListener('visibilitychange', onVisibility);
    document.removeEventListener('keydown', onKeydown);
    window.removeEventListener('pagehide', onPageHide);
    clearSource();
}
