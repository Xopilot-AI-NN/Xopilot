// WebView оставляет layout viewport высоким при открытии IME: используем видимую область.
if (!window.xopilotSetInsets) {
    let edges = {top: 0, right: 0, bottom: 0, left: 0, gesture_left: 0, ime_visible: null};
    let frame = 0;
    let lastHeight = null;
    let composerTimer = 0;

    const resetScroll = () => {
        if (window.scrollX || window.scrollY) {
            window.scrollTo?.(0, 0);
        }
    };

    const animateComposer = (delta) => {
        if (window.matchMedia?.('(prefers-reduced-motion: reduce)').matches) return;
        const composer = document.querySelector?.('.app[data-platform=android] .composer-area');
        if (!composer) return;
        if (composerTimer) {
            clearTimeout(composerTimer);
            composerTimer = 0;
        }
        // delta < 0: клавиатура открылась (экран сжался); delta > 0: клавиатура скрылась.
        const startY = delta < 0
            ? Math.min(24, Math.max(12, Math.round(-delta * 0.08)))
            : -Math.min(Math.round(delta * 0.65), 240);
        const duration = delta < 0 ? 200 : 240;
        composer.style.transition = 'none';
        composer.style.willChange = 'transform';
        composer.style.transform = `translate3d(0, ${startY}px, 0)`;
        void composer.offsetHeight;
        requestAnimationFrame(() => {
            composer.style.transition = `transform ${duration}ms cubic-bezier(0.22, 1, 0.36, 1)`;
            composer.style.transform = 'translate3d(0, 0, 0)';
            resetScroll();
        });
        const cleanup = () => {
            composer.style.transition = '';
            composer.style.transform = '';
            composer.style.willChange = '';
            composerTimer = 0;
            resetScroll();
        };
        composerTimer = setTimeout(cleanup, duration + 40);
    };

    const update = () => {
        frame = 0;
        resetScroll();
        const viewport = window.visualViewport;
        const height = Math.min(window.innerHeight, viewport?.height ?? window.innerHeight);
        // При adjustResize Android уменьшает и innerHeight, и visualViewport на одну высоту.
        const keyboard = edges.ime_visible ?? ((viewport?.scale ?? 1) === 1 && window.innerHeight - height > 100);
        const scale = window.devicePixelRatio || 1;
        const root = document.documentElement;
        const style = root.style;
        root.dataset.xopilotIme = String(keyboard);
        style.setProperty('--system-gesture-left', `${Math.max(0, edges.gesture_left / scale)}px`);
        style.setProperty('--app-viewport-height', `${height}px`);
        for (const side of ['top', 'right', 'bottom', 'left']) {
            // IME уже уменьшила видимую область; отступ навигации второй раз не прибавляем.
            const value = side === 'bottom' && keyboard ? 0 : edges[side] / scale;
            style.setProperty(`--safe-${side}`, `${Math.max(0, value)}px`);
        }
        if (lastHeight !== null && Math.abs(height - lastHeight) > 80) {
            animateComposer(height - lastHeight);
        }
        lastHeight = height;
        resetScroll();
        window.dispatchEvent(new Event('xopilot-insets'));
    };
    const schedule = () => {
        if (!frame) frame = requestAnimationFrame(update);
    };
    window.xopilotSetInsets = value => { edges = value; schedule(); };
    window.visualViewport?.addEventListener('resize', schedule);
    window.visualViewport?.addEventListener('scroll', () => { resetScroll(); schedule(); });
    window.addEventListener('resize', schedule);
    window.addEventListener('xopilot-resume', schedule);
    window.addEventListener('scroll', resetScroll, {passive: true});
    document.addEventListener?.('focusin', () => requestAnimationFrame(resetScroll), {passive: true});
    schedule();
}
