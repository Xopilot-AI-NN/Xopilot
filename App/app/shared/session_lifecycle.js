for (let frame = 0; frame < 60 && !document.querySelector('.app'); frame++) {
    await new Promise(requestAnimationFrame);
}
const scrolls = () => ({
    scrolls: Object.fromEntries(window.xopilotDialogScroll || []),
    chat_scroll: document.querySelector('.messages')?.scrollTop || 0,
});
document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'hidden') dioxus.send({kind: 'background', ...scrolls()});
});
if (document.querySelector('.app')?.dataset.platform === 'android') {
    window.addEventListener('xopilot-back', event => {
        event.preventDefault();
        const scrim = document.querySelector('.floating-scrim');
        if (scrim) return scrim.click();
        const transient = document.querySelector('.chat-edit-dialog, .confirmation[role="alertdialog"]')
            || (!document.querySelector('[aria-modal="true"], .drawer-layer.open')
                && document.querySelector('#chat-message-search'));
        if (transient) {
            transient.dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape', bubbles: true}));
            return;
        }
        dioxus.send({kind: 'back', ...scrolls()});
    });

    installDrawerSwipe(
        () => dioxus.send({kind: 'open_drawer'}),
        edge => dioxus.send({kind: 'drawer_edge', edge}),
        () => dioxus.send({kind: 'close_drawer'}),
    );
}
// Снимок прокрутки применяется после первого пакета DOM с загруженной перепиской.
const restore = () => {
    const messages = document.querySelector('.messages');
    if (messages && typeof window.xopilotChatScroll === 'number') {
        messages.scrollTop = window.xopilotChatScroll;
        delete window.xopilotChatScroll;
    }
};
new MutationObserver(restore).observe(document.getElementById('main') || document.body, {childList: true, subtree: true});
restore();
await new Promise(() => {});
