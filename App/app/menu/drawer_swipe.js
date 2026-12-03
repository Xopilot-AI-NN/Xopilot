// Полоса жеста идёт вдоль всей левой стороны окна. Нативное исключение ограничено Android.
function installDrawerSwipe(onOpen, onEdgeChange) {
    const swipeBandWidth = 160;
    const exclusionHeight = 160;
    const minimumDistance = 72;
    const directionThreshold = 16;
    const verticalLimit = 44;
    const blocked = 'input, textarea, select, button, a, summary, pre, table, canvas, [contenteditable]:not([contenteditable="false"])';
    const root = document.documentElement;
    const canOpen = () => !document.hidden &&
        (window.visualViewport?.scale ?? 1) === 1 &&
        document.querySelector('.app')?.dataset.ready === 'true' &&
        !document.querySelector('.drawer-layer.open, .modal-backdrop, .floating-menu, [aria-modal="true"]') &&
        (window.getSelection()?.isCollapsed ?? true);
    const passive = {passive: true};
    let swipe;
    const reset = () => { swipe = undefined; };

    const systemInset = () => Number.parseFloat(window.getComputedStyle(root).getPropertyValue('--system-gesture-left')) || 0;
    let lastEdge;
    let scheduled = false;

    function updateEdge() {
        scheduled = false;
        const main = canOpen() && document.querySelector('.app main.main');
        const inset = systemInset();
        let edge;
        if (main) {
            const rect = main.getBoundingClientRect();
            const start = Math.max(0, rect.top);
            // При открытой клавиатуре метка и системная зона остаются в видимой части чата.
            const end = Math.min(window.innerHeight, window.visualViewport?.height ?? window.innerHeight, rect.bottom);
            if (end > start) {
                const height = Math.min(exclusionHeight, end - start);
                const top = (start + end - height) / 2;
                edge = {top, bottom: top + height};
            }
        }
        const scale = window.devicePixelRatio || 1;
        const nativeEdge = edge && inset > 0 ? {
            top: Math.round(edge.top * scale),
            bottom: Math.round(edge.bottom * scale),
            // Внутри экрана свайп и так получает WebView. Системное исключение нужно только на краю.
            width: Math.ceil((inset + 4) * scale),
        } : null;
        const key = JSON.stringify([edge, nativeEdge]);
        if (key === lastEdge) return;
        lastEdge = key;
        root.dataset.xopilotDrawerEdge = String(!!edge);
        if (edge) root.style.setProperty('--drawer-edge-mid', `${(edge.top + edge.bottom) / 2}px`);
        onEdgeChange(nativeEdge);
    }

    function scheduleEdge() {
        if (scheduled) return;
        scheduled = true;
        window.requestAnimationFrame(updateEdge);
    }

    document.addEventListener('touchstart', event => {
        reset();
        if (event.touches.length !== 1 || !canOpen()) return;
        const touch = event.touches[0];
        const target = event.target;
        const app = target.closest?.('.app');
        if (!app || target.closest(blocked)) return;
        const rect = app.getBoundingClientRect();
        // Разметка чата может иметь отступы. Считаем полосу от края всего приложения.
        if (touch.clientX < rect.left || touch.clientX >= Math.min(rect.right, rect.left + swipeBandWidth)
            || touch.clientY < rect.top || touch.clientY >= rect.bottom) return;
        swipe = {id: touch.identifier, x: touch.clientX, y: touch.clientY, horizontal: false};
    }, passive);

    document.addEventListener('touchmove', event => {
        if (!swipe) return;
        const touch = event.touches[0];
        if (event.touches.length !== 1 || touch.identifier !== swipe.id) {
            reset();
            return;
        }
        const dx = touch.clientX - swipe.x;
        const dy = Math.abs(touch.clientY - swipe.y);
        if (dy > verticalLimit) {
            reset();
            return;
        }
        // После первых пикселей запоминаем направление. Прокрутку нельзя довести до свайпа.
        if (!swipe.horizontal && Math.max(Math.abs(dx), dy) >= directionThreshold) {
            if (dx <= dy * 1.25) reset();
            else swipe.horizontal = true;
        }
    }, passive);

    document.addEventListener('touchend', event => {
        const start = swipe;
        reset();
        if (!start || event.touches.length || !canOpen()) return;
        const touch = Array.from(event.changedTouches).find(item => item.identifier === start.id);
        if (!touch) return;
        const dx = touch.clientX - start.x;
        const dy = Math.abs(touch.clientY - start.y);
        if (dx >= minimumDistance && dy <= Math.min(verticalLimit, dx / 2)) onOpen();
    }, passive);

    document.addEventListener('touchcancel', reset, passive);
    document.addEventListener('visibilitychange', () => { reset(); scheduleEdge(); });
    document.addEventListener('selectionchange', scheduleEdge);
    window.addEventListener('xopilot-insets', scheduleEdge);
    window.addEventListener('resize', scheduleEdge);
    new MutationObserver(scheduleEdge).observe(document.getElementById('main') || document.body, {
        childList: true, subtree: true, attributes: true, attributeFilter: ['class', 'data-ready', 'aria-modal'],
    });
    updateEdge();
}
