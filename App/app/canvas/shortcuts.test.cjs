const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const { join } = require('node:path');
const { test } = require('node:test');
const vm = require('node:vm');

const source = readFileSync(join(__dirname, 'shortcuts.js'), 'utf8');

function fixture() {
    const button = () => ({ clicks: 0, hidden: false, disabled: false,
        closest(selector) { return selector === '[hidden]' && this.hidden; },
        click() { this.clicks++; },
    });
    // Use real selector names so that a routing change is covered by these tests.
    const field = {};
    const controls = {
        '.canvas-save': button(),
        '#canvas-content': field,
        '[data-canvas-shortcut="b"]': button(),
        '[data-canvas-shortcut="i"]': button(),
    };
    const save = controls['.canvas-save'];
    const bold = controls['[data-canvas-shortcut="b"]'];
    const italic = controls['[data-canvas-shortcut="i"]'];
    const handlers = [];
    const workbench = {
        inert: false,
        closest(selector) { return selector === '[inert]' && this.inert; },
        querySelector: selector => controls[selector],
    };
    const dialog = {
        dataset: {},
        querySelector: selector => selector === '.canvas-workbench' && workbench,
        addEventListener(type, handler) {
            assert.equal(type, 'keydown');
            handlers.push(handler);
        },
    };
    const mount = () => {
        vm.runInNewContext(`(function () {${source}\n})()`, {
            document: { querySelector: selector => selector === '.dialog-canvas' && dialog },
        });
        assert.equal(handlers.length, 1);
    };
    mount();
    return {
        field, save, bold, italic, workbench, mount,
        removeBold() { delete controls['[data-canvas-shortcut="b"]']; },
        press(key, overrides) {
            const event = {
                key, code: '', ctrlKey: true, metaKey: false, target: field,
                preventDefault() { this.defaultPrevented = true; },
                ...overrides,
            };
            for (const handle of handlers) handle(event);
            return !!event.defaultPrevented;
        },
    };
}

test('save uses the same button from the editor or dialog header, including Russian layout', () => {
    const ui = fixture();
    ui.mount();
    assert.equal(ui.press('S'), true);
    assert.equal(ui.press('s', { ctrlKey: false, metaKey: true, target: {} }), true);
    assert.equal(ui.press('ы', { code: 'KeyS' }), true);
    assert.equal(ui.save.clicks, 3);
});

test('save suppresses the WebView default without repeating or bypassing the busy button', () => {
    const ui = fixture();
    assert.equal(ui.press('s', { repeat: true }), true);
    ui.save.disabled = true;
    assert.equal(ui.press('s'), true);
    assert.equal(ui.save.clicks, 0);
    ui.workbench.inert = true;
    assert.equal(ui.press('s'), false);
});

test('formatting is local to the visible Markdown source and uses its toolbar', () => {
    const ui = fixture();
    assert.equal(ui.press('b'), true);
    assert.equal(ui.press('i'), true);
    assert.equal(ui.press('b', { target: {} }), false);
    ui.italic.hidden = true;
    assert.equal(ui.press('i'), false);
    ui.removeBold();
    assert.equal(ui.press('b'), false);
    assert.equal(ui.bold.clicks, 1);
    assert.equal(ui.italic.clicks, 1);
});

test('native undo, focus traversal, composition and other modifier combinations are untouched', () => {
    const ui = fixture();
    assert.equal(ui.press('z'), false);
    assert.equal(ui.press('Tab', { ctrlKey: false }), false);
    assert.equal(ui.press('s', { ctrlKey: false }), false);
    assert.equal(ui.press('s', { isComposing: true }), false);
    assert.equal(ui.press('s', { altKey: true }), false);
    assert.equal(ui.press('s', { shiftKey: true }), false);
    assert.equal(ui.press('s', { metaKey: true }), false);
    assert.equal(ui.save.clicks, 0);
});
