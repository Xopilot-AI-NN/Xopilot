// Отменяем действие WebView синхронно и используем те же кнопки, что и мышь.
const dialog = document.querySelector('.dialog-canvas');
if (!dialog || dialog.dataset.canvasShortcuts) return;
dialog.dataset.canvasShortcuts = 'true';

dialog.addEventListener('keydown', event => {
    if (event.defaultPrevented || event.isComposing || event.shiftKey || event.altKey ||
        event.ctrlKey === event.metaKey) return;

    const workbench = dialog.querySelector('.canvas-workbench');
    if (!workbench || workbench.closest('[inert]')) return;

    // В русской раскладке key может быть кириллическим, а code остаётся KeyS и т. п.
    const key = /^[а-яё]$/i.test(event.key) ? event.code.slice(3).toLowerCase() : event.key.toLowerCase();
    let button;
    if (key === 's') {
        button = workbench.querySelector('.canvas-save');
    } else if ((key === 'b' || key === 'i') && event.target === workbench.querySelector('#canvas-content')) {
        button = workbench.querySelector(`[data-canvas-shortcut="${key}"]`);
    }
    if (!button || button.closest('[hidden]')) return;
    event.preventDefault();
    if (!event.repeat && !button.disabled) button.click();
});
