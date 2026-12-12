// Dioxus eval body. Only this constant source is evaluated; paths, text and epochs arrive via recv().
const { id, bundle } = await dioxus.recv();
const root = document.getElementById(id);
if (!root?.isConnected) return;

const MAX_BYTES = 1024 * 1024;
const encoder = new TextEncoder();
const size = (text) => encoder.encode(text).length;
const label = (path) => `Текст файла ${path}`;
const status = document.createElement('p');
status.className = 'workspace-code-editor-status';
status.setAttribute('role', 'status');
status.hidden = true;
const stage = document.createElement('div');
stage.className = 'workspace-code-editor-stage';
root.append(status, stage);

let editor, field, current;
let baseNotice = '';
let loadState = 'idle';
let disposed = false;

function notice(message = '') {
  status.textContent = message || baseNotice;
  status.hidden = !status.textContent;
}

function emit(beforeBytes, changes) {
  dioxus.send({ kind: 'edit', path: current.path, epoch: current.epoch, beforeBytes, changes });
}

function mode(name, message = '') {
  root.dataset.editorMode = name;
  root.dataset.ready = String(name !== 'loading');
  baseNotice = message;
  notice();
}

function lineEndings(text) {
  if (!text.includes('\r')) return 'lf';
  return /[\r\n]/.test(text.replace(/\r\n/g, '')) ? 'mixed' : 'crlf';
}

const high = (unit) => unit >= 0xd800 && unit <= 0xdbff;
const low = (unit) => unit >= 0xdc00 && unit <= 0xdfff;
const boundary = (text, pos) => !(high(text.charCodeAt(pos - 1)) && low(text.charCodeAt(pos)));

// A textarea always exposes LF, even for CRLF files. Keep the delta in original file coordinates.
function textareaChange(before, after, crlf) {
  let from = 0, to = before.length, end = after.length;
  while (from < to && from < end && before.charCodeAt(from) === after.charCodeAt(from)) from++;
  while (!boundary(before, from) || !boundary(after, from)) from--;
  while (to > from && end > from && before.charCodeAt(to - 1) === after.charCodeAt(end - 1)) {
    to--;
    end--;
  }
  while (!boundary(before, to) || !boundary(after, end)) {
    to++;
    end++;
  }
  let insert = after.slice(from, end);
  let removed = before.slice(from, to);
  if (crlf) {
    let beforeFrom = 0, beforeTo = 0;
    for (let i = 0; i < to; i++) {
      if (before.charCodeAt(i) !== 10) continue;
      if (i < from) beforeFrom++;
      beforeTo++;
    }
    from += beforeFrom;
    to += beforeTo;
    insert = insert.replace(/\n/g, '\r\n');
    removed = removed.replace(/\n/g, '\r\n');
  }
  return { change: { from, to, insert }, removed };
}

function setReadonly(readonly) {
  current.readonly = readonly;
  if (field) field.readOnly = readonly || !!current.blocked || root.dataset.editorMode === 'loading';
  else editor?.setReadonly(readonly);
}

function textarea(name, message) {
  editor?.suspend();
  field?.remove();
  field = document.createElement('textarea');
  field.className = 'workbench-input';
  field.setAttribute('aria-label', label(current.path));
  field.spellcheck = false;
  field.wrap = 'off';
  field.value = current.text;
  let before = field.value;
  let beforeBytes = current.bytes;
  const crlf = current.eol === 'crlf';
  field.addEventListener('input', ({ currentTarget: input }) => {
    if (input !== field || disposed) return;
    const after = input.value;
    if (before === after) return;
    if (input.readOnly) { input.value = before; return; }
    if (after.length > MAX_BYTES) {
      input.value = before;
      notice('Правка отклонена: текст превысил 1 МиБ.');
      return;
    }
    const { change, removed } = textareaChange(before, after, crlf);
    // Lone surrogates can't travel through the Rust UTF-8/JSON boundary.
    if (/[\uD800-\uDFFF]/u.test(change.insert)) {
      input.value = before;
      notice('Правка отклонена: некорректный Unicode.');
      return;
    }
    const nextBytes = beforeBytes - size(removed) + size(change.insert);
    if (nextBytes > MAX_BYTES) {
      input.value = before;
      notice('Правка отклонена: текст превысил 1 МиБ.');
      return;
    }
    emit(beforeBytes, [change]);
    before = after;
    beforeBytes = nextBytes;
    notice();
  });
  stage.append(field);
  mode(name, message);
  setReadonly(current.readonly);
}

function loadBundle() {
  // One trusted local script request per WebView, shared by both panes.
  const key = '__xopilotWorkspaceCodeMirrorLoad';
  if (!window[key]) {
    window[key] = new Promise((resolve, reject) => {
      const script = document.createElement('script');
      const finish = (api) => {
        clearTimeout(timeout);
        script.remove();
        if (typeof api?.createEditor === 'function') resolve(api);
        else reject(new Error('CodeMirror bundle unavailable'));
      };
      const timeout = setTimeout(() => finish(), 5000);
      script.onload = () => finish(window.XopilotWorkspaceCodeMirror);
      script.onerror = () => finish();
      script.src = bundle;
      document.head.append(script);
    }).catch((error) => {
      delete window[key];
      throw error;
    });
  }
  return window[key];
}

function render() {
  if (current.blocked) {
    textarea('textarea', current.blocked);
  } else if (current.eol === 'crlf') {
    textarea('textarea', 'Режим без подсветки: окончания строк CRLF сохраняются.');
  } else if (loadState === 'failed') {
    textarea('textarea', 'Не удалось запустить локальный CodeMirror. Доступен текстовый редактор без подсветки; для повторной попытки откройте панель заново.');
  } else if (loadState === 'ready') {
    try {
      field?.remove();
      field = undefined;
      editor.open(current);
      mode('codemirror');
    } catch (error) {
      console.warn('Workspace editor could not open CodeMirror', error);
      editor.destroy();
      editor = undefined;
      stage.replaceChildren();
      loadState = 'failed';
      render();
    }
  } else {
    textarea('loading', 'Загрузка редактора…');
    if (loadState === 'idle') {
      loadState = 'loading';
      loadBundle().then((api) => {
        if (disposed || !root.isConnected) return;
        editor = api.createEditor(stage, { onEdit: emit, onNotice: notice });
        loadState = 'ready';
      }).catch(() => {
        loadState = 'failed';
      }).then(() => {
        if (disposed || !root.isConnected || root.dataset.editorMode !== 'loading') return;
        render();
        current.text = undefined;
      });
    }
  }
}

// Also end the eval if its host (or any ancestor) is removed before Rust can send Stop.
let detached;
const untilDetached = new Promise((resolve) => { detached = resolve; });
const observer = new MutationObserver(() => { if (!root.isConnected) detached(); });
for (let node = root.parentNode; node; node = node.parentNode) {
  observer.observe(node, { childList: true });
}
async function serve() {
  dioxus.send({ kind: 'started' });
  while (!disposed && root.isConnected) {
    const command = await dioxus.recv();
    if (disposed || !root.isConnected || !command || command.kind === 'stop') break;
    if (command.kind === 'open') {
      const bytes = command.text.length > MAX_BYTES ? Infinity : size(command.text);
      const eol = lineEndings(command.text);
      const blocked = bytes > MAX_BYTES ? 'Файл больше 1 МиБ: доступен только просмотр.'
        : eol === 'mixed' ? 'Смешанные окончания строк или одиночный CR: только просмотр, чтобы не переписать файл.'
        : '';
      current = { ...command, bytes, eol, blocked, label: label(command.path) };
      render();
      // Neither CodeMirror nor the textarea needs the activation snapshot after its initial setup.
      if (root.dataset.editorMode !== 'loading') current.text = undefined;
    } else if (command.kind === 'readonly' && current) {
      setReadonly(command.readonly);
    }
  }
}
try {
  await Promise.race([serve(), untilDetached]);
} finally {
  disposed = true;
  observer.disconnect();
  editor?.destroy();
  stage.remove();
  status.remove();
}
