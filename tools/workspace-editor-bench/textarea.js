export function mount(parent, { label = 'Code editor', onChange = () => {} } = {}) {
  const view = document.createElement('textarea');
  view.setAttribute('aria-label', label);
  view.spellcheck = false;
  view.wrap = 'off';
  view.className = 'baseline';
  parent.append(view);
  const tabs = new Map();
  let active = null;
  const selection = () => ({ from: view.selectionStart, to: view.selectionEnd });
  view.addEventListener('input', () => onChange(active));
  function activate(id) {
    if (id === active) return;
    if (active !== null) Object.assign(tabs.get(active), {
      text: view.value, ...selection(), top: view.scrollTop, left: view.scrollLeft,
    });
    active = id;
    const { text, from, to, top, left } = tabs.get(id);
    view.value = text;
    view.setSelectionRange(from, to);
    view.scrollTop = top;
    view.scrollLeft = left;
  }
  return {
    open(id, text, { activate: show = true } = {}) {
      tabs.set(id, { text, from: 0, to: 0, top: 0, left: 0 });
      if (show) activate(id);
    },
    activate,
    close(id) {
      tabs.delete(id);
      if (id !== active) return;
      active = null;
      if (tabs.size) activate(tabs.keys().next().value);
      else view.value = '';
    },
    getValue: (id = active) => id === active ? view.value : tabs.get(id).text,
    getSelection: () => selection(),
    setSelection: (from, to = from) => view.setSelectionRange(from, to),
    replaceRange(from, to, text) {
      view.setRangeText(text, from, to, 'end');
      onChange(active);
    },
    setWrap: enabled => { view.wrap = enabled ? 'soft' : 'off'; },
    focus: () => view.focus(),
    findNext(text) {
      const value = view.value;
      let index = value.indexOf(text, view.selectionEnd);
      if (index < 0) index = value.indexOf(text);
      if (index >= 0) {
        view.setSelectionRange(index, index + text.length);
        const y = (value.slice(0, index).split('\n').length - 1) * 20;
        if (y < view.scrollTop || y + 20 > view.scrollTop + view.clientHeight) view.scrollTop = y;
      }
      return index;
    },
    replaceAll(text, replacement) {
      view.value = view.value.replaceAll(text, replacement);
      onChange(active);
      return true;
    },
    destroy: () => view.remove(),
    view,
  };
}
