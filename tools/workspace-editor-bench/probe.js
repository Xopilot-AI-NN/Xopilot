(() => {
  const raf = () => new Promise(requestAnimationFrame);
  const report = result => window.webkit.messageHandlers.bench.postMessage(JSON.stringify(result));
  async function ping(url, options) {
    let worker;
    try {
      worker = new Worker(url, options);
      return await new Promise(resolve => {
        const finish = result => { clearTimeout(timeout); resolve(result); };
        const timeout = setTimeout(() => finish({ ok: false, error: 'timeout waiting for pong' }), 2000);
        worker.onmessage = ({ data }) => finish({ ok: data === 'pong:webkit', data });
        worker.onerror = event => finish({ ok: false, error: event.message || 'worker error event' });
        worker.postMessage('webkit');
      });
    } catch (error) {
      return { ok: false, error: `${error.name}: ${error.message}` };
    } finally {
      worker?.terminate();
    }
  }
  async function blobPing(source, options) {
    const url = URL.createObjectURL(new Blob([source], { type: 'text/javascript' }));
    try { return await ping(url, options); }
    finally { URL.revokeObjectURL(url); }
  }
  async function codeMirrorAPI() {
    const mount = window.WorkspaceCodeMirror?.mount;
    if (!mount) return { loaded: false };
    const host = document.querySelector('#cm');
    const changes = [];
    const cm = mount(host, { label: 'Standalone editor probe', onChange: id => changes.push(id) });
    const text = "const banana = 'banana';\n";
    cm.open('a', text, { language: 'javascript' });
    cm.open('b', 'ordinary text', { activate: false });
    cm.setSelection(6, 12);
    cm.replaceRange(6, 12, 'apple');
    const edited = cm.getValue() === "const apple = 'banana';\n";
    cm.setSelection(6, 11);
    cm.activate('b');
    const plain = cm.getValue() === 'ordinary text';
    cm.activate('a');
    const perTab = cm.getSelection().from === 6 && cm.getSelection().to === 11 && cm.getValue('b') === 'ordinary text';
    const undo = cm.undo() && cm.getValue() === text;
    const redo = cm.redo() && cm.getValue() === "const apple = 'banana';\n";
    cm.setSelection(0);
    cm.setWrap(true);
    cm.focus();
    const focus = document.activeElement.getAttribute('aria-label') === 'Standalone editor probe';
    const find = cm.findNext('banana') === 15;
    const replace = cm.replaceAll('banana', 'pear') && cm.getValue() === "const apple = 'pear';\n";
    cm.openSearch();
    await raf(); await raf();
    const panel = !!host.querySelector('.cm-search input');
    const wrap = host.querySelector('.cm-content').classList.contains('cm-lineWrapping');
    cm.closeSearch();
    const searchClosed = !host.querySelector('.cm-search');
    cm.close('a');
    const close = cm.getValue() === 'ordinary text';
    cm.destroy();
    return { loaded: true, edited, plain, perTab, undo, redo, focus, find, replace, panel, wrap,
      searchClosed, close, changeCallback: changes.length >= 4 && changes.every(id => id === 'a'), destroyed: !host.firstChild };
  }
  async function monacoDiff() {
    const api = window.BenchMonaco;
    if (!api) return { loaded: false };
    const { editor, workerEvents } = api;
    const warnings = [];
    const warn = console.warn;
    console.warn = (...args) => { warnings.push(args.map(String).join(' ')); warn.apply(console, args); };
    const diff = editor.createDiffEditor(document.querySelector('#diff'), {
      diffAlgorithm: 'advanced', originalEditable: false, renderSideBySide: false,
      minimap: { enabled: false }, links: false,
    });
    const original = editor.createModel('const value = 1;\n', 'javascript');
    const modified = editor.createModel('const value = 2;\n', 'javascript');
    let diffObserved = false;
    try {
      diff.setModel({ original, modified });
      const limit = performance.now() + 4000;
      while (performance.now() < limit) {
        diffObserved = diff.getLineChanges()?.length === 1;
        if (diffObserved) break;
        await new Promise(resolve => setTimeout(resolve, 25));
      }
      return { loaded: true, diffObserved, rpcObserved: diffObserved && workerEvents.some(x => x.received > 0 && !x.error),
        workerEvents: structuredClone(workerEvents), warnings };
    } finally {
      console.warn = warn;
      diff.dispose();
      original.dispose();
      modified.dispose();
    }
  }
  async function run() {
    const url = new URL('worker-probe.js', document.baseURI).href;
    const source = "self.onmessage = ({ data }) => self.postMessage(`pong:${data}`);";
    const [externalClassic, externalModule, blobClassic, blobModuleImport, monaco] = await Promise.all([
      ping(url), ping(url, { type: 'module' }), blobPing(source),
      blobPing(`import ${JSON.stringify(url)};`, { type: 'module' }), monacoDiff(),
    ]);
    report({ href: location.href, origin: location.origin, secureContext: isSecureContext,
      workers: { externalClassic, externalModule, blobClassic, blobModuleImport }, monaco,
      codeMirrorStandalone: await codeMirrorAPI() });
  }
  run().catch(error => report({ error: String(error.stack || error) }));
})();
