import { defaultKeymap, history, historyKeymap } from '@codemirror/commands';
import { javascript } from '@codemirror/lang-javascript';
import { python } from '@codemirror/lang-python';
import { rust } from '@codemirror/lang-rust';
import { HighlightStyle, bracketMatching, indentOnInput, syntaxHighlighting } from '@codemirror/language';
import { closeSearchPanel, openSearchPanel, search, searchKeymap } from '@codemirror/search';
import { Compartment, EditorState } from '@codemirror/state';
import { EditorView, highlightActiveLine, highlightActiveLineGutter, keymap, lineNumbers } from '@codemirror/view';
import { tags } from '@lezer/highlight';

const MAX_BYTES = 1024 * 1024, MAX_CHANGES = 4096;
const MAX_INACTIVE = 4, MAX_CACHED_HISTORY = 512 * 1024;
const encoder = new TextEncoder();
const size = (text) => encoder.encode(text).length;

const paint = syntaxHighlighting(HighlightStyle.define([
  { tag: [tags.keyword, tags.bool, tags.null], color: 'var(--accent)', fontWeight: '600' },
  { tag: [tags.comment, tags.meta], color: 'var(--muted)', fontStyle: 'italic' },
  { tag: [tags.string, tags.regexp], color: 'var(--text)', fontStyle: 'italic' },
  { tag: [tags.number, tags.atom], color: 'var(--accent)' },
  { tag: [tags.typeName, tags.className, tags.definition(tags.function(tags.variableName))], color: 'var(--accent)' },
]));
const theme = EditorView.theme({
  '&': { backgroundColor: 'var(--surface)', color: 'var(--text)', fontSize: '13px' },
  '&.cm-focused': { outline: 'none' },
  '.cm-scroller': { fontFamily: 'ui-monospace, monospace', lineHeight: '1.5' },
  '.cm-content': { caretColor: 'var(--text)' },
  '.cm-gutters': { backgroundColor: 'var(--raised)', color: 'var(--muted)', borderColor: 'var(--line)' },
  '.cm-activeLine, .cm-activeLineGutter': { backgroundColor: 'var(--selection)' },
  '.cm-panels': { backgroundColor: 'var(--surface)', color: 'var(--text)', borderColor: 'var(--line)' },
  '.cm-search input, .cm-search button': { font: 'inherit' },
  '.cm-searchMatch, .cm-matchingBracket': { backgroundColor: 'var(--selection)', outline: '1px solid var(--accent)' },
  '.cm-searchMatch.cm-searchMatch-selected': { outline: '2px solid var(--accent)' },
});
const phrases = EditorState.phrases.of({
  Find: 'Найти', Replace: 'Заменить на', next: 'Далее', previous: 'Назад', all: 'Выбрать все',
  'match case': 'Регистр', regexp: 'Рег. выражение', 'by word': 'Целое слово',
  replace: 'Заменить', 'replace all': 'Заменить всё', close: 'Закрыть поиск',
});
const common = [lineNumbers(), highlightActiveLineGutter(), highlightActiveLine(), bracketMatching(),
  indentOnInput(), history({ minDepth: 40 }), search({ top: true }),
  keymap.of([...searchKeymap, ...historyKeymap, ...defaultKeymap]), paint, theme, phrases,
  EditorState.tabSize.of(4)];

function language(path) {
  switch (path.split('.').pop().toLowerCase()) {
    case 'js': case 'mjs': case 'cjs': return javascript();
    case 'jsx': return javascript({ jsx: true });
    case 'ts': case 'mts': case 'cts': return javascript({ typescript: true });
    case 'tsx': return javascript({ typescript: true, jsx: true });
    case 'rs': return rust();
    case 'py': case 'pyw': case 'pyi': return python();
    default: return [];
  }
}

function collect(tr, beforeBytes) {
  const doc = tr.startState.doc;
  const changes = [];
  let removed = 0, inserted = 0, error;
  const split = (pos) => pos > 0 && pos < doc.length && /[\uD800-\uDBFF][\uDC00-\uDFFF]/.test(doc.sliceString(pos - 1, pos + 1));
  tr.changes.iterChanges((from, to, _newFrom, _newTo, text) => {
    if (error) return;
    if (changes.length === MAX_CHANGES) {
      error = 'Правка содержит больше 4096 изменений; замените текст частями.';
      return;
    }
    if (text.length > MAX_BYTES - inserted) {
      error = 'Правка отклонена: текст превысил 1 МиБ.';
      return;
    }
    const insert = text.toString();
    if (split(from) || split(to) || /[\uD800-\uDFFF]/u.test(insert)) {
      error = 'Правка отклонена: некорректный Unicode.';
      return;
    }
    inserted += size(insert);
    removed += size(doc.sliceString(from, to));
    changes.push({ from, to, insert });
  });
  const bytes = beforeBytes - removed + inserted;
  if (error || inserted > MAX_BYTES || bytes > MAX_BYTES) {
    return { error: error ?? 'Правка отклонена: текст превысил 1 МиБ.' };
  }
  return { beforeBytes, changes, bytes, cost: removed + inserted + changes.length * 64 };
}

export function createEditor(parent, { onEdit, onNotice }) {
  const lock = new Compartment();
  const inactive = new Map();
  const tools = document.createElement('div');
  tools.className = 'workspace-code-editor-tools';
  const find = document.createElement('button');
  find.type = 'button';
  find.textContent = 'Поиск';
  find.title = 'Поиск и замена (Ctrl/⌘+F)';
  tools.append(find);

  let view, active;
  find.addEventListener('click', () => { if (view) openSearchPanel(view); });
  const locked = (readonly) => [EditorState.readOnly.of(readonly), EditorView.editable.of(!readonly)];
  const makeState = ({ label, path, readonly }, doc, selection) => EditorState.create({
    doc, selection,
    extensions: [common, language(path), lock.of(locked(readonly)),
      EditorView.contentAttributes.of({ 'aria-label': label, tabindex: '0' })],
  });

  function dispatchTransactions(transactions, target) {
    const edits = [];
    let bytes = active.bytes;
    for (const tr of transactions) {
      if (!tr.docChanged) continue;
      if (active.readonly) return;
      const edit = collect(tr, bytes);
      if (edit.error) { onNotice(edit.error); return; }
      edits.push(edit);
      bytes = edit.bytes;
    }
    target.update(transactions);
    active.bytes = bytes;
    for (const edit of edits) {
      active.cost = Math.min(MAX_CACHED_HISTORY + 1, active.cost + edit.cost);
      onEdit(edit.beforeBytes, edit.changes);
    }
    if (edits.length) onNotice();
  }

  function park() {
    if (!view) return;
    const { state } = view;
    const keepHistory = active.cost <= MAX_CACHED_HISTORY;
    const saved = {
      ...active,
      state: keepHistory ? state : makeState(active, state.doc, state.selection),
      scroll: view.scrollSnapshot(),
      cost: keepHistory ? active.cost : 0,
    };
    inactive.set(active.path, saved);
    if (inactive.size > MAX_INACTIVE) inactive.delete(inactive.keys().next().value);
    active = undefined;
  }

  function setReadonly(readonly) {
    if (!active || active.readonly === readonly) return;
    closeSearchPanel(view); // Recreate replacement controls with the new permissions when reopened.
    active.readonly = readonly;
    view.dispatch({ effects: lock.reconfigure(locked(readonly)) });
  }

  return {
    open({ path, epoch, text, label, readonly, bytes }) {
      park();
      const saved = inactive.get(path);
      inactive.delete(path);
      let state, scroll;
      // Same epoch means the draft is the one we already edited, including edits still in IPC.
      // A reopened/reloaded/merged buffer must use a new epoch even when its text hasn't changed.
      if (saved?.epoch === epoch) {
        ({ state, scroll } = saved);
        active = { path, epoch, label, readonly: saved.readonly, bytes: saved.bytes, cost: saved.cost };
      } else {
        active = { path, epoch, label, readonly, bytes, cost: 0 };
        state = makeState(active, text);
      }
      if (view) view.setState(state);
      else {
        parent.append(tools);
        view = new EditorView({ parent, state, dispatchTransactions });
      }
      setReadonly(readonly);
      if (scroll) view.dispatch({ effects: scroll });
    },
    setReadonly,
    suspend() {
      park();
      view?.destroy();
      view = undefined;
      tools.remove();
    },
    destroy() {
      view?.destroy();
      tools.remove();
      inactive.clear();
      view = active = undefined;
    },
  };
}
