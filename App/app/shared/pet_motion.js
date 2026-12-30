function createPetMotion(reduced) {
    const duration = { idle: 2200, walk: 3600, sleep: 5400 };
    const pet = { x: 0, y: 0, direction: -1, state: 'idle', age: 0 };
    let maxX = 0, maxY = 0, placed = false, walked = false, drag = null;
    const clamp = (value, limit) => Math.min(limit, Math.max(0, value));
    const enter = state => { pet.state = state; pet.age = 0; };
    return {
        pet,
        resize(width, height) {
            maxX = Math.max(0, width);
            maxY = Math.max(0, height);
            if (!placed && (maxX || maxY)) {
                pet.x = maxX * 0.86;
                pet.y = maxY;
                placed = true;
            }
            pet.x = clamp(pet.x, maxX);
            pet.y = clamp(pet.y, maxY);
        },
        advance(dt) {
            if (drag) return;
            if (pet.state === 'walk' && !reduced && maxX > 0) {
                pet.x += pet.direction * Math.min(dt, 80) * 0.056;
                if (pet.x <= 0 || pet.x >= maxX) {
                    pet.x = clamp(pet.x, maxX);
                    pet.direction = pet.x === 0 ? 1 : -1;
                }
            }
            pet.age += dt;
            if (pet.age < duration[pet.state]) return;
            if (pet.state === 'walk') {
                walked = true;
                enter('idle');
            } else if (pet.state === 'idle' && walked) {
                enter('sleep');
            } else {
                walked = false;
                enter('walk');
            }
        },
        rest(sleeping) {
            walked = false;
            enter(sleeping ? 'sleep' : 'walk');
        },
        activate() {
            walked = false;
            enter(pet.state === 'sleep' ? 'walk' : 'idle');
        },
        grab(id, x, y) {
            if (drag) return false;
            drag = { id, x, y, startX: pet.x, startY: pet.y, moved: false };
            return true;
        },
        move(id, x, y) {
            if (!drag || drag.id !== id) return;
            const dx = x - drag.x, dy = y - drag.y;
            if (!drag.moved && Math.hypot(dx, dy) < 5) return;
            drag.moved = true;
            if (dx) pet.direction = Math.sign(dx);
            pet.x = clamp(drag.startX + dx, maxX);
            pet.y = clamp(drag.startY + dy, maxY);
            enter('idle');
        },
        release(id, cancelled) {
            if (!drag || drag.id !== id) return false;
            const moved = drag.moved;
            drag = null;
            if (moved) enter('idle');
            else if (!cancelled) this.activate();
            return true;
        },
    };
}

function mountPet(layer) {
    if (!layer) return;
    const button = layer.querySelector('button');
    const sprite = button.firstElementChild;
    const preference = matchMedia('(prefers-reduced-motion: reduce)');
    let reduced = preference.matches;
    const motion = createPetMotion(false);
    const { pet } = motion;
    const { columns, width, height, walk, idle, sleep } = JSON.parse(layer.dataset.atlas);
    const states = { walk, idle, sleep };
    let lastPaint;
    function paint() {
        const [fps, frames] = states[pet.state];
        const index = frames[reduced ? 0 : Math.floor(pet.age * fps / 1000) % frames.length];
        const update = [pet.x, pet.y, pet.direction, index, pet.state].join(':');
        if (update === lastPaint) return;
        lastPaint = update;
        button.dataset.state = pet.state;
        button.style.transform = `translate3d(${pet.x}px, ${pet.y}px, 0)`;
        sprite.style.transform = `scaleX(${pet.direction})`;
        sprite.style.backgroundPosition = `${-(index % columns) * width}px ${-Math.floor(index / columns) * height}px`;
    }
    function fit() {
        if (!layer.offsetParent) return;
        const area = (chat.querySelector('.chat-body') || chat).getBoundingClientRect();
        const parent = layer.offsetParent.getBoundingClientRect();
        const top = Math.max(area.top, chat.getBoundingClientRect().top + 96);
        const w = Math.max(0, area.width - 24), h = Math.max(0, area.bottom - top - 12);
        Object.assign(layer.style, {
            left: `${area.left - parent.left + 12}px`, top: `${top - parent.top}px`,
            width: `${w}px`, height: `${h}px`,
            visibility: w >= width && h >= height ? 'visible' : 'hidden',
        });
        motion.resize(w - width, h - height);
        paint();
        schedule();
    }
    const chat = layer.closest('.main');
    const resize = new ResizeObserver(fit);
    resize.observe(chat);
    const visibility = new MutationObserver(fit);
    visibility.observe(layer, { attributes: true, attributeFilter: ['hidden'] });
    const body = chat.querySelector('.chat-body');
    if (body) resize.observe(body);
    const events = new AbortController();
    const on = (name, handler) => button.addEventListener(name, handler, { signal: events.signal });
    let press;
    on('pointerdown', e => {
        press = { x: e.clientX, y: e.clientY };
        if (e.button === 0 && motion.grab(e.pointerId, e.clientX, e.clientY)) {
            button.setPointerCapture(e.pointerId);
            button.dataset.dragging = 'true';
        }
    });
    on('pointermove', e => { motion.move(e.pointerId, e.clientX, e.clientY); paint(); });
    const release = (e, cancelled) => {
        if (motion.release(e.pointerId, cancelled)) {
            delete button.dataset.dragging;
            paint();
        }
    };
    on('pointerup', e => release(e, false));
    on('pointercancel', e => release(e, true));
    on('lostpointercapture', e => release(e, true));
    on('click', e => {
        if (e.detail === 0) { motion.activate(); paint(); }
        else if (press && Math.hypot(e.clientX - press.x, e.clientY - press.y) >= 4) e.stopPropagation();
        press = null;
    });
    layer.addEventListener('pet-sleep', () => { motion.rest(true); paint(); schedule(); }, { signal: events.signal });
    layer.addEventListener('pet-wake', () => { motion.rest(false); paint(); schedule(); }, { signal: events.signal });
    layer.addEventListener('pet-dance', () => {
        motion.activate(); paint();
        if (!reduced) sprite.animate([
            { translate: '0 0', rotate: '-7deg' },
            { translate: '0 -16px', rotate: '7deg' },
            { translate: '0 0', rotate: '-7deg' }
        ], { duration: 500, iterations: 8, easing: 'ease-in-out' });
    }, { signal: events.signal });
    let previous = performance.now();
    let rafId = 0;
    const isActive = () => !reduced && !layer.hidden && !document.hidden && layer.style.visibility !== 'hidden';
    function schedule() {
        if (rafId || !layer.isConnected || !isActive()) return;
        previous = performance.now();
        rafId = requestAnimationFrame(frame);
    }
    document.addEventListener('visibilitychange', schedule, { signal: events.signal });
    preference.addEventListener('change', () => {
        reduced = preference.matches;
        previous = performance.now();
        paint();
        schedule();
    }, { signal: events.signal });
    function frame(now) {
        rafId = 0;
        if (!layer.isConnected) {
            resize.disconnect();
            visibility.disconnect();
            events.abort();
            return;
        }
        if (!isActive()) return;
        motion.advance(Math.max(0, Math.min(now - previous, 1000)));
        paint();
        previous = now;
        rafId = requestAnimationFrame(frame);
    }
    fit();
}
