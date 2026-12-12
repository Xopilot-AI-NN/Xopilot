import { editor, languages, Selection, Uri } from 'monaco-editor/editor/editor.api';
import 'monaco-editor/editor/contrib/find/browser/findController';
import { conf, language } from 'monaco-editor/languages/definitions/javascript/javascript';

languages.register({ id: 'javascript' });
languages.setLanguageConfiguration('javascript', conf);
languages.setMonarchTokensProvider('javascript', language);

export { editor };
export const workerEvents = [];
globalThis.MonacoEnvironment = {
  getWorker(_id, label) {
    const event = { label, received: 0, error: null };
    workerEvents.push(event);
    try {
      const worker = new Worker(new URL('monaco.worker.js', document.baseURI), { name: label });
      worker.addEventListener('message', () => event.received++);
      worker.addEventListener('error', e => { event.error = e.message || 'worker error event'; });
      return worker;
    } catch (error) {
      event.error = `${error.name}: ${error.message}`;
      throw error;
    }
  },
};

export function mount(parent, { label = 'Code editor', onChange = () => {} } = {}) {
  const tabs = new Map();
  let active = null;
  const view = editor.create(parent, {
    model: null, automaticLayout: true, ariaLabel: label,
    fontFamily: 'monospace', fontSize: 13, lineHeight: 20,
    minimap: { enabled: false }, scrollBeyondLastLine: false,
    wordWrap: 'off', links: false, wordBasedSuggestions: 'off',
    renderLineHighlight: 'none', folding: false, glyphMargin: false,
    quickSuggestions: false, occurrencesHighlight: 'off', selectionHighlight: false,
    unicodeHighlight: { nonBasicASCII: false, invisibleCharacters: false, ambiguousCharacters: false },
  });
  view.onDidChangeModelContent(() => onChange(active));
  const model = id => tabs.get(id).model;
  const offset = (m, position) => m.getOffsetAt(position);
  function select(selection, reveal = true) {
    view.setSelection(selection);
    if (reveal) view.revealRangeInCenterIfOutsideViewport(selection);
  }
  function activate(id) {
    if (active === id) return;
    if (active !== null) tabs.get(active).state = view.saveViewState();
    const entry = tabs.get(id);
    active = id;
    view.setModel(entry.model);
    if (entry.state) view.restoreViewState(entry.state);
  }
  return {
    open(id, text, { language = 'plain', activate: show = true } = {}) {
      tabs.set(id, { model: editor.createModel(text, language, Uri.parse(`inmemory://bench/${id}`)) });
      if (show) activate(id);
    },
    activate,
    close(id) {
      const entry = tabs.get(id);
      if (active === id) {
        view.setModel(null);
        active = null;
      }
      tabs.delete(id);
      entry.model.dispose();
      if (active === null && tabs.size) activate(tabs.keys().next().value);
    },
    getValue: (id = active) => model(id).getValue(),
    getSelection() {
      const selection = view.getSelection();
      return {
        from: offset(model(active), selection.getStartPosition()),
        to: offset(model(active), selection.getEndPosition()),
      };
    },
    setSelection(from, to = from) {
      select(Selection.fromPositions(model(active).getPositionAt(from), model(active).getPositionAt(to)));
    },
    replaceRange(from, to, text) {
      const range = Selection.fromPositions(model(active).getPositionAt(from), model(active).getPositionAt(to));
      view.pushUndoStop();
      view.executeEdits('bench', [{ range, text }]);
      view.pushUndoStop();
    },
    setWrap: enabled => view.updateOptions({ wordWrap: enabled ? 'on' : 'off' }),
    focus: () => view.focus(),
    openSearch: () => view.getAction('actions.find').run(),
    closeSearch: () => view.trigger('bench', 'closeFindWidget', null),
    findNext(text) {
      const m = model(active);
      const match = m.findNextMatch(text, view.getSelection().getEndPosition(), false, true, null, false);
      if (!match) return -1;
      select(match.range);
      return offset(m, match.range.getStartPosition());
    },
    replaceAll(search, text) {
      const m = model(active);
      const edits = m.findMatches(search, false, false, true, null, false, Number.MAX_SAFE_INTEGER)
        .map(({ range }) => ({ range, text }));
      if (!edits.length) return false;
      view.pushUndoStop();
      view.executeEdits('bench', edits);
      view.pushUndoStop();
      return true;
    },
    destroy() {
      view.dispose();
      for (const { model } of tabs.values()) model.dispose();
      tabs.clear();
    },
    view,
  };
}
