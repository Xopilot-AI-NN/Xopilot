import { basicSetup, EditorView } from 'codemirror';
import { Compartment, EditorState } from '@codemirror/state';
import { javascript } from '@codemirror/lang-javascript';
import { redo, undo } from '@codemirror/commands';
import {
  SearchQuery, closeSearchPanel, findNext, openSearchPanel, replaceAll, search, setSearchQuery,
} from '@codemirror/search';

// Standalone IIFE entry point. One view, retained per-document state/history/selection.
export function mount(parent, { label = 'Code editor', onChange = () => {} } = {}) {
  const tabs = new Map();
  const wrapping = new Compartment();
  const language = new Compartment();
  let active = null;
  let wrap = false;
  const extensions = [
    basicSetup,
    search(),
    wrapping.of([]),
    language.of([]),
    EditorView.contentAttributes.of({ 'aria-label': label, spellcheck: 'false' }),
    EditorView.updateListener.of(update => {
      if (active !== null && update.docChanged) onChange(active);
    }),
  ];
  const blank = () => EditorState.create({ extensions });
  const view = new EditorView({ parent, state: blank() });
  const mode = name => name === 'javascript' ? javascript() : [];
  const tab = id => {
    if (!tabs.has(id)) throw new Error(`Unknown tab: ${id}`);
    return tabs.get(id);
  };
  const pick = id => id === active ? view.state : tab(id).state;
  function activate(id) {
    if (active === id) return;
    if (active !== null) {
      Object.assign(tab(active), { state: view.state, scroll: view.scrollSnapshot() });
    }
    const next = tab(id);
    active = id;
    view.setState(next.state);
    view.dispatch({ effects: [
      wrapping.reconfigure(wrap ? EditorView.lineWrapping : []),
      ...(next.scroll ? [next.scroll] : []),
    ] });
  }
  function query(search, replacement = '') {
    view.dispatch({ effects: setSearchQuery.of(new SearchQuery({
      search, replace: replacement, caseSensitive: true, literal: true,
    })) });
  }
  return {
    open(id, text, { language: name = 'plain', activate: show = true } = {}) {
      if (tabs.has(id) || id === null) throw new Error(`Invalid or duplicate tab: ${id}`);
      let state = EditorState.create({ doc: text, extensions });
      state = state.update({ effects: language.reconfigure(mode(name)) }).state;
      tabs.set(id, { state });
      if (show) activate(id);
    },
    activate,
    close(id) {
      if (!tabs.delete(id) || active !== id) return;
      active = null;
      if (tabs.size) activate(tabs.keys().next().value);
      else view.setState(blank());
    },
    getValue: (id = active) => pick(id).doc.toString(),
    getSelection: (id = active) => {
      const { from, to } = pick(id).selection.main;
      return { from, to };
    },
    setSelection(from, to = from) {
      view.dispatch({ selection: { anchor: from, head: to }, scrollIntoView: true });
    },
    replaceRange(from, to, insert) {
      view.dispatch({ changes: { from, to, insert } });
    },
    setWrap(enabled) {
      wrap = enabled;
      view.dispatch({ effects: wrapping.reconfigure(wrap ? EditorView.lineWrapping : []) });
    },
    focus: () => view.focus(),
    undo: () => undo(view),
    redo: () => redo(view),
    openSearch: () => openSearchPanel(view),
    closeSearch: () => closeSearchPanel(view),
    findNext(text) {
      query(text);
      return findNext(view) ? view.state.selection.main.from : -1;
    },
    replaceAll(text, replacement) {
      query(text, replacement);
      return replaceAll(view);
    },
    destroy() {
      tabs.clear();
      view.destroy();
    },
    // Testing/layout escape hatch; callers don't need any CodeMirror npm imports.
    view,
  };
}
