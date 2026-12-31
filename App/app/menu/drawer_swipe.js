// Полоса жеста идёт вдоль всей левой стороны окна, а закрытие работает свайпом справа налево.
function installDrawerSwipe(onOpen, onEdgeChange, onClose) {
    const swipeBandWidth = 160;
    const exclusionHeight = 160;
    const openDistance = 64;
    const closeDistance = 56;
    const flickVelocity = 0.35;
    const directionThreshold = 14;
    const verticalLimit = 48;
    const blocked = 'input, textarea, select, button, a, summary, pre, table, canvas, [contenteditable]:not([contenteditable="false"])';
    const root = document.documentElement;
    const hasModal = () => Boolean(document.querySelector('.modal-backdrop, .floating-menu, [aria-modal="true"]:not(.drawer)'));
    const isDrawerOpen = () => Boolean(document.querySelector('.drawer-layer.open'));
    const canOpen = () => !document.hidden &&
        (window.visualViewport?.scale ?? 1) === 1 &&
        document.querySelector('.app')?.dataset.ready === 'true' &&
        !document.querySelector('.drawer-layer.open, .modal-backdrop, .floating-menu, [aria-modal="true"]') &&
        (window.getSelection()?.isCollapsed ?? true);
    const canClose = () => !document.hidden &&
        (window.visualViewport?.scale ?? 1) === 1 &&
        isDrawerOpen() &&
        !hasModal();
    const passive = {passive: true};
    let swipe;
    let commitTimer = 0;

    const drawerElements = () => {
        const layer = document.querySelector('.drawer-layer');
        const drawer = layer?.querySelector('.drawer');
        const scrim = layer?.querySelector('.drawer-scrim');
        return {layer, drawer, scrim};
    };

    const clearDragStyles = () => {
        if (commitTimer) {
            clearTimeout(commitTimer);
            commitTimer = 0;
        }
        const {layer, drawer, scrim} = drawerElements();
        if (layer) {
            delete layer.dataset.dragging;
            layer.style.visibility = '';
            layer.style.transition = '';
        }
        if (drawer) {
            drawer.style.transition = '';
            drawer.style.transform = '';
        }
        if (scrim) {
            scrim.style.transition = '';
            scrim.style.opacity = '';
        }
    };

    const commitDrag = (mode) => {
        const {layer, drawer, scrim} = drawerElements();
        if (!layer || !drawer) {
            clearDragStyles();
            return;
        }
        const width = Math.max(220, drawer.getBoundingClientRect().width || 280);
        const targetX = mode === 'open' ? '0px' : `${-width}px`;
        const targetOpacity = mode === 'open' ? '1' : '0';
        layer.dataset.dragging = mode;
        layer.style.visibility = 'visible';
        layer.style.transition = '';
        drawer.style.transition = '';
        drawer.style.transform = `translate3d(${targetX}, 0, 0)`;
        if (scrim) {
            scrim.style.transition = '';
            scrim.style.opacity = targetOpacity;
        }
        if (commitTimer) clearTimeout(commitTimer);
        commitTimer = setTimeout(clearDragStyles, 260);
    };

    // Coalesce touch samples. Never measure layout after writing the previous offset.
    const scheduleDrag = (gesture, dx) => {
        gesture.dx = dx;
        if (gesture.queued) return;
        gesture.queued = true;
        window.requestAnimationFrame(() => {
            gesture.queued = false;
            if (gesture !== swipe) return;
            if (!gesture.elements) {
                if (commitTimer) clearDragStyles();
                const {layer, drawer, scrim} = drawerElements();
                if (!layer || !drawer) return;
                const width = Math.max(220, drawer.getBoundingClientRect().width || 280);
                gesture.elements = {drawer, scrim, width};
                layer.dataset.dragging = gesture.mode;
                layer.style.visibility = 'visible';
                layer.style.transition = 'none';
                drawer.style.transition = 'none';
                if (scrim) scrim.style.transition = 'none';
            }
            const {drawer, scrim, width} = gesture.elements;
            const start = gesture.mode === 'open' ? -width : 0;
            const offset = Math.min(0, Math.max(-width, start + gesture.dx));
            drawer.style.transform = `translate3d(${offset}px, 0, 0)`;
            if (scrim) scrim.style.opacity = String(1 + offset / width);
        });
    };

    const reset = () => {
        if (swipe?.dragging) clearDragStyles();
        swipe = undefined;
    };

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
        if (event.touches.length !== 1) return;
        const touch = event.touches[0];
        const target = event.target;
        if (canClose() && target.closest?.('.drawer-layer.open')) {
            if (target.closest('input, textarea, select')) return;
            swipe = {
                mode: 'close',
                id: touch.identifier,
                x: touch.clientX,
                y: touch.clientY,
                t: performance.now(),
                horizontal: false,
                dragging: false,
            };
            return;
        }
        if (!canOpen()) return;
        const app = target.closest?.('.app');
        if (!app || target.closest(blocked)) return;
        const rect = app.getBoundingClientRect();
        // Разметка чата может иметь отступы. Считаем полосу от края всего приложения.
        if (touch.clientX < rect.left || touch.clientX >= Math.min(rect.right, rect.left + swipeBandWidth)
            || touch.clientY < rect.top || touch.clientY >= rect.bottom) return;
        swipe = {
            mode: 'open',
            id: touch.identifier,
            x: touch.clientX,
            y: touch.clientY,
            t: performance.now(),
            horizontal: false,
            dragging: false,
        };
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
        if (!swipe.horizontal) {
            if (dy > verticalLimit) {
                reset();
                return;
            }
            if (Math.max(Math.abs(dx), dy) >= directionThreshold) {
                const validDir = swipe.mode === 'open' ? dx > dy * 1.2 : -dx > dy * 1.2;
                if (!validDir) {
                    reset();
                    return;
                }
                swipe.horizontal = true;
                swipe.dragging = true;
            }
        }
        if (swipe.horizontal) {
            scheduleDrag(swipe, dx);
        }
    }, passive);

    document.addEventListener('touchend', event => {
        const start = swipe;
        if (!start) return;
        const touch = Array.from(event.changedTouches).find(item => item.identifier === start.id);
        swipe = undefined;
        if (!touch || event.touches.length) {
            if (start.dragging) clearDragStyles();
            return;
        }
        const dx = touch.clientX - start.x;
        const dy = Math.abs(touch.clientY - start.y);
        const dt = Math.max(1, performance.now() - start.t);
        if (start.mode === 'open' && canOpen()) {
            const vel = dx / dt;
            if ((dx >= openDistance || (dx >= 32 && vel >= flickVelocity)) && dy <= Math.max(verticalLimit, Math.abs(dx) * 0.65)) {
                if (start.dragging) commitDrag('open');
                onOpen();
                return;
            }
        } else if (start.mode === 'close' && canClose() && typeof onClose === 'function') {
            const dist = -dx;
            const vel = dist / dt;
            if ((dist >= closeDistance || (dist >= 28 && vel >= flickVelocity)) && dy <= Math.max(verticalLimit, dist * 0.65)) {
                if (start.dragging) commitDrag('close');
                onClose();
                return;
            }
        }
        if (start.dragging) clearDragStyles();
    }, passive);

    document.addEventListener('touchcancel', reset, passive);
    document.addEventListener('visibilitychange', () => { reset(); scheduleEdge(); });
    window.addEventListener('xopilot-resume', () => {
        swipe = undefined;
        clearDragStyles();
        lastEdge = undefined;
        updateEdge();
    });
    document.addEventListener('selectionchange', scheduleEdge);
    window.addEventListener('xopilot-insets', scheduleEdge);
    window.addEventListener('resize', scheduleEdge);
    new MutationObserver(scheduleEdge).observe(document.getElementById('main') || document.body, {
        childList: true, subtree: true, attributes: true, attributeFilter: ['class', 'data-ready', 'aria-modal'],
    });
    updateEdge();
}
