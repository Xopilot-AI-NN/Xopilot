// Фокус остаётся в открытом диалоге. Не регистрируем обработчик повторно.
// WebKit должен сначала применить пакет Dioxus: особенно удаление inert у меню.
await new Promise(resolve => requestAnimationFrame(resolve));
// Подтверждение поверх редактора получает фокус раньше нижнего диалога.
const topDialog = () => [...document.querySelectorAll('[aria-modal="true"]')].pop();
const dialog = topDialog();
if (!dialog) return false;
const ticket = {};
dialog.xopilotFocusTicket = ticket;
const drawer = dialog.classList.contains('drawer');
if ((drawer || dialog.matches('.dialog, .confirmation')) && !matchMedia('(prefers-reduced-motion: reduce)').matches) {
    // Let the surface settle before focus (and the mobile keyboard) can invalidate its layout.
    const eventType = drawer ? 'transitionend' : 'animationend';
    const earlyTab = await new Promise(resolve => {
        const finish = (tab = false) => {
            clearTimeout(timeout);
            dialog.removeEventListener(eventType, onEnd);
            document.removeEventListener('keydown', onKey, true);
            resolve(tab);
        };
        const onEnd = event => {
            if (event.target === dialog && (drawer ? event.propertyName === 'transform' : (event.animationName === 'dialog-spring-in' || event.animationName === 'surface-enter'))) finish();
        };
        const onKey = event => {
            if (topDialog() !== dialog || dialog.xopilotFocusTicket !== ticket || dialog.contains(event.target) || event.isComposing) return;
            if (event.key !== 'Escape' && event.key !== 'Tab') return;
            event.preventDefault();
            event.stopPropagation();
            if (event.key === 'Escape') dialog.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
            finish(event.key === 'Tab');
        };
        const timeout = setTimeout(finish, drawer ? 320 : 280);
        dialog.addEventListener(eventType, onEnd);
        document.addEventListener('keydown', onKey, true);
    });
    if (!earlyTab) {
        await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    }
}
if (topDialog() !== dialog || dialog.xopilotFocusTicket !== ticket) return false;
if (!dialog.contains(document.activeElement)) {
    const target = dialog.querySelector('[data-dialog-focus]') ?? dialog;
    target.focus({ preventScroll: true });
}
if (!dialog.dataset.focusReady) {
    dialog.dataset.focusReady = 'true';
    dialog.addEventListener('keydown', event => {
        if (dialog !== topDialog()) return;
        if (event.key !== 'Tab') return;
        const controls = Array.from(dialog.querySelectorAll('button:not(:disabled),input:not(:disabled),select:not(:disabled),textarea:not(:disabled),[tabindex="0"]')).filter(el => el.getClientRects().length);
        if (!controls.length) { event.preventDefault(); return; }
        const first = controls[0], last = controls[controls.length - 1];
        if (event.shiftKey && (document.activeElement === first || document.activeElement === dialog)) {
            event.preventDefault(); last.focus({ preventScroll: true });
        } else if (!event.shiftKey && (document.activeElement === last || document.activeElement === dialog)) {
            event.preventDefault(); first.focus({ preventScroll: true });
        }
    });
}
return drawer && document.activeElement === dialog;
