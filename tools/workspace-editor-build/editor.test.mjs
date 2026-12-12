import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';
import { JSDOM } from 'jsdom';
import { cases, epoch, hostile, open } from './fixtures.mjs';

const source = await readFile(new URL('../../App/app/workspace/code_editor_bridge.js', import.meta.url), 'utf8');
const bundle = await readFile(new URL('../../App/assets/workspace-editor/workspace-editor.js', import.meta.url), 'utf8');
const tick = () => new Promise(setImmediate);
const utf8 = (text) => Buffer.byteLength(text);
const apply = (before, { beforeBytes, changes }) => {
  assert.equal(utf8(before), beforeBytes);
  return changes.reduceRight((text, { from, to, insert }) => text.slice(0, from) + insert + text.slice(to), before);
};

function dom() {
  const instance = new JSDOM('<main><div id="host" data-ready="false"></div></main>', {
    url: 'http://dioxus.localhost', runScripts: 'outside-only', pretendToBeVisual: true,
  });
  instance.window.TextEncoder = TextEncoder;
  return instance;
}

async function bridge(t) {
  const instance = dom();
  const { window } = instance;
  const { document } = window;
  const root = document.getElementById('host');
  const pending = [], events = [];
  let waiter;
  const fixtures = {
    recv: () => pending.length ? Promise.resolve(pending.shift()) : new Promise((resolve) => { waiter = resolve; }),
    send: (msg) => events.push(JSON.parse(JSON.stringify(msg))),
  };
  const send = async (msg) => {
    if (waiter) { const resolve = waiter; waiter = undefined; resolve(msg); }
    else pending.push(msg);
    await tick();
  };
  const AsyncFunction = window.eval('(async function () {}).constructor');
  const running = new AsyncFunction('dioxus', source)(fixtures);
  t.after(async () => { await send({ kind: 'stop' }); await running; window.close(); });
  await send({ kind: 'start', id: 'host', bundle: '/xopilot-static/test/workspace-editor.js' });
  assert.deepEqual(events.shift(), { kind: 'started' });
  assert.equal(document.querySelector('script'), null);
  return { window, document, root, events, send, running };
}

function input(field, value) {
  field.value = value;
  field.dispatchEvent(new field.ownerDocument.defaultView.Event('input', { bubbles: true }));
}

function verifyEdit(event, path) {
  assert.equal(event.kind, 'edit');
  assert.equal(event.path, path);
  assert.equal(event.epoch, epoch);
  assert.deepEqual(Object.keys(event).sort(), ['beforeBytes', 'changes', 'epoch', 'kind', 'path']);
}

test('loads the checked-in bundle lazily and treats path and text as data', async (t) => {
  const { window, document, root, events, send } = await bridge(t);
  await send(open(hostile.path, hostile.text, { readonly: true }));
  assert.equal(root.dataset.ready, 'false');
  const script = document.querySelector('script');
  assert.equal(script.getAttribute('src'), '/xopilot-static/test/workspace-editor.js');
  window.eval(bundle);
  script.dispatchEvent(new window.Event('load'));
  await tick();
  assert.equal(root.dataset.editorMode, 'codemirror');
  assert.equal(root.dataset.ready, 'true');
  const content = root.querySelector('.cm-content');
  assert.equal(content.getAttribute('aria-label'), `Текст файла ${hostile.path}`);
  assert.equal(content.getAttribute('aria-readonly'), 'true');
  assert.deepEqual([...content.querySelectorAll('.cm-line')].map((line) => line.textContent), hostile.text.split('\n'));
  assert.equal(root.querySelector('img'), null);
  assert.equal(window.injected, undefined);
  assert.deepEqual(events, []);
  await send({ kind: 'readonly', readonly: false });
  assert.equal(root.querySelector('.cm-content'), content);
  assert.equal(content.getAttribute('contenteditable'), 'true');
  const paste = new window.Event('paste', { bubbles: true, cancelable: true });
  Object.defineProperty(paste, 'clipboardData', { value: { getData: () => '😎' } });
  content.dispatchEvent(paste);
  verifyEdit(events[0], hostile.path);
  assert.equal(apply(hostile.text, events[0]), `😎${hostile.text}`);
});

test('failed load leaves an editable textarea that sends UTF-16 deltas', async (t) => {
  const { document, window, root, events, send, running } = await bridge(t);
  const { before, after, path } = cases.lf;
  await send(open(path, before));
  document.querySelector('script').dispatchEvent(new window.Event('error'));
  await tick();
  assert.equal(root.dataset.editorMode, 'textarea');
  assert.match(root.querySelector('[role=status]').textContent, /Не удалось запустить/);
  const field = root.querySelector('textarea');
  input(field, after);
  verifyEdit(events[0], path);
  assert.equal(apply(before, events[0]), after);
  assert.equal(events[0].changes[0].from, 1);
  await send({ kind: 'readonly', readonly: true });
  input(field, 'blocked');
  assert.equal(field.value, after);
  assert.equal(events.length, 1);
  root.parentElement.remove();
  await running; // An ancestor removal also shuts down the bridge without Stop.
  assert.equal(root.childElementCount, 0);
});

test('preserves CRLF through replacement, insertion and deletion; mixed breaks stay read-only', async (t) => {
  const { document, root, events, send } = await bridge(t);
  const { path, before, after, disk, edit } = cases.crlf;
  await send(open(path, before));
  assert.equal(root.dataset.editorMode, 'textarea');
  assert.match(root.querySelector('[role=status]').textContent, /CRLF сохраняются/);
  const field = root.querySelector('textarea');
  assert.equal(field.value, before.replaceAll('\r\n', '\n'));
  input(field, after);
  verifyEdit(events[0], path);
  assert.deepEqual(events[0].changes, [edit]);
  assert.equal(apply(before, events[0]), disk);
  input(field, `${after}\n`);
  assert.deepEqual(events[1].changes, [{ from: disk.length, to: disk.length, insert: '\r\n' }]);
  input(field, 'abc');
  assert.equal(apply(`${disk}\r\n`, events[2]), 'abc');
  await send(open(cases.mixed.path, cases.mixed.before));
  assert.equal(root.querySelector('textarea').readOnly, true);
  await send({ kind: 'readonly', readonly: false });
  assert.equal(root.querySelector('textarea').readOnly, true);
  assert.equal(document.querySelector('script'), null);
});

test('CodeMirror keeps selection and undo by epoch, bounds cache and updates readonly in place', async (t) => {
  const instance = dom();
  const { window } = instance;
  const globals = ['window', 'document', 'MutationObserver', 'requestAnimationFrame', 'cancelAnimationFrame'];
  for (const name of globals) globalThis[name] = typeof window[name] === 'function' && name.endsWith('AnimationFrame')
    ? window[name].bind(window) : window[name];
  let editor;
  t.after(() => { editor?.destroy(); window.close(); for (const name of globals) delete globalThis[name]; });
  const { createEditor } = await import('./editor.mjs');
  const { EditorView } = await import('@codemirror/view');
  const { undo } = await import('@codemirror/commands');
  const { syntaxTree } = await import('@codemirror/language');
  const root = document.getElementById('host');
  const edits = [];
  let message;
  editor = createEditor(root, { onEdit: (beforeBytes, changes) => edits.push({ beforeBytes, changes }), onNotice: (value) => { message = value; } });
  const activate = (path, text, version = epoch, readonly = false) => editor.open({ ...open(path, text, { version, readonly }), label: path, bytes: utf8(text) });
  const view = () => EditorView.findFromDOM(root.querySelector('.cm-editor'));

  const first = 'let smile = "😀";\nlet b = 1;';
  activate('a.ts', first);
  assert.match(syntaxTree(view().state).toString(), /VariableDeclaration/);
  assert.ok(root.querySelector('.cm-lineNumbers'));
  const from = first.indexOf('😀');
  view().dispatch({ changes: { from, to: from + 2, insert: '😃' }, selection: { anchor: from + 2 } });
  const edited = first.replace('😀', '😃');
  assert.equal(apply(first, edits[0]), edited);
  activate('b.rs', 'fn main() {}');
  assert.match(syntaxTree(view().state).toString(), /Function/);
  activate('c.py', 'def f(): pass');
  assert.match(syntaxTree(view().state).toString(), /FunctionDefinition/);
  activate('a.ts', first); // IPC snapshot can lag an edit on a retained tab.
  assert.equal(view().state.selection.main.anchor, from + 2);
  assert.equal(view().state.doc.toString(), edited);
  editor.setReadonly(true);
  view().dispatch({ changes: { from: 0, insert: 'blocked' } });
  assert.equal(edits.length, 1);
  assert.equal(view().state.doc.toString(), edited);
  editor.setReadonly(false);
  assert.equal(view().state.selection.main.anchor, from + 2);
  assert.equal(undo(view()), true);
  assert.equal(apply(edited, edits[1]), first);

  root.querySelector('.workspace-code-editor-tools button').click();
  const query = root.querySelector('input[name=search]');
  query.value = 'let';
  root.querySelector('input[name=replace]').value = 'const';
  query.dispatchEvent(new window.Event('change'));
  root.querySelector('button[name=replaceAll]').click();
  assert.equal(edits[2].changes.length, 2);
  assert.equal(apply(first, edits[2]), first.replaceAll('let', 'const'));
  view().dispatch({ changes: { from: 0, insert: 'x'.repeat(1024 * 1024) } });
  assert.equal(edits.length, 3);
  assert.match(message, /1 МиБ/);

  activate('b.rs', 'fn main() {}');
  activate('a.ts', 'let fresh = true;', '42');
  assert.equal(view().state.doc.toString(), 'let fresh = true;');
  assert.equal(undo(view()), false);
  for (let i = 0; i < 5; i++) activate(`tab-${i}`, 'content');
  activate('a.ts', 'from parent after eviction', '42');
  assert.equal(view().state.doc.toString(), 'from parent after eviction');
});
