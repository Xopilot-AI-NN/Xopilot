await new Promise(resolve => requestAnimationFrame(resolve));
const menu = document.getElementById(menuId);
const findAnchor = () => document.getElementById(anchorId);
if (menu && findAnchor()) {
    window.__xopilotPopovers ??= {};
    window.__xopilotPopovers[menuId]?.abort();
    const controller = new AbortController();
    window.__xopilotPopovers[menuId] = controller;
    const position = () => {
        const anchor=findAnchor(); if (!anchor) return;
        const viewport = window.visualViewport;
        const width = viewport?.width ?? innerWidth, height = viewport?.height ?? innerHeight;
        const top = viewport?.offsetTop ?? 0, left = viewport?.offsetLeft ?? 0;
        const rect = anchor.getBoundingClientRect(), margin = 8;
        menu.style.maxWidth = Math.max(0,width-2*margin)+'px';
        const below = top+height-rect.bottom-margin, above = rect.top-top-margin;
        const upward = below < 180 && above > below;
        menu.dataset.placement = upward ? 'top' : 'bottom';
        menu.style.maxHeight = Math.max(48,(upward?above:below)-margin)+'px';
        const size = menu.getBoundingClientRect();
        menu.style.left = Math.max(left+margin, Math.min(rect.left,left+width-size.width-margin))+'px';
        menu.style.top = (upward?Math.max(top+margin,rect.top-size.height-margin):Math.max(top+margin,rect.bottom+margin))+'px';
    };
    position();
    menu.dataset.positioned = '';
    addEventListener('resize',position,{signal:controller.signal});
    addEventListener('scroll',position,{capture:true,signal:controller.signal});
    window.visualViewport?.addEventListener('resize',position,{signal:controller.signal});
    const visible = element => element.getClientRects().length;
    const availableControls = () => [...menu.querySelectorAll('button:not(:disabled)')].filter(visible);
    const search = menu.dataset.searchable === 'true' ? menu.querySelector('[data-popover-search]') : null;
    const coarse = matchMedia('(pointer: coarse)').matches;
    (search && !coarse ? search : availableControls()[0])?.focus({preventScroll:true});
    if (search && typeof ResizeObserver !== 'undefined') {
        // Результаты поиска меняют высоту меню, открытого над полем ввода.
        const observer = new ResizeObserver(position);
        observer.observe(menu);
        controller.signal.addEventListener('abort', () => observer.disconnect(), {once: true});
    }
    menu.addEventListener('keydown', event => {
        if ((search || menu.getAttribute('role') === 'dialog') && event.key === 'Tab') {
            const controls = availableControls();
            if (search) controls.unshift(search);
            if (!controls.length) return;
            const current = controls.indexOf(document.activeElement);
            if ((current === 0 && event.shiftKey) || (current === controls.length - 1 && !event.shiftKey)) {
                event.preventDefault();
                controls[event.shiftKey ? controls.length - 1 : 0].focus();
            }
            return;
        }
        if (event.isComposing || !['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) return;
        if (event.target === search && ['Home', 'End'].includes(event.key)) return;
        event.preventDefault();
        const controls = availableControls();
        if (!controls.length) return;
        const current = controls.indexOf(document.activeElement);
        let next;
        if (event.key === 'Home') next = 0;
        else if (event.key === 'End') next = controls.length - 1;
        else if (event.key === 'ArrowDown') next = (current + 1) % controls.length;
        else next = (current <= 0 ? controls.length : current) - 1;
        controls[next].focus();
    }, {signal: controller.signal});
}
