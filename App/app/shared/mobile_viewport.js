// WebView оставляет layout viewport высоким при открытии IME: используем видимую область.
if (!window.xopilotSetInsets) {
    let edges = {top: 0, right: 0, bottom: 0, left: 0, gesture_left: 0, ime_visible: null};
    let frame = 0;
    const update = () => {
        frame = 0;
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
        // Android иногда прокручивает layout viewport к прежней позиции поля после показа IME.
        if (window.scrollY) window.scrollTo(0, 0);
        window.dispatchEvent(new Event('xopilot-insets'));
    };
    const schedule = () => {
        if (!frame) frame = requestAnimationFrame(update);
    };
    window.xopilotSetInsets = value => { edges = value; schedule(); };
    window.visualViewport?.addEventListener('resize', schedule);
    window.visualViewport?.addEventListener('scroll', schedule);
    window.addEventListener('resize', schedule);
    schedule();
}
