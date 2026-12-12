(() => {
  const engine = new URLSearchParams(location.search).get('engine');
  const report = result => window.webkit.messageHandlers.bench.postMessage(JSON.stringify(result));
  const raf = () => new Promise(requestAnimationFrame);
  const painted = async () => { await raf(); await raf(); };
  const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
  const require = (condition, message) => { if (!condition) throw new Error(message); };
  const asset = (url, css = false) => new Promise((resolve, reject) => {
    const node = document.createElement(css ? 'link' : 'script');
    node.onload = resolve;
    node.onerror = () => reject(new Error(`Unable to load ${url}`));
    if (css) { node.rel = 'stylesheet'; node.href = url; }
    else node.src = url;
    document.head.append(node);
  });
  async function checkpoint(phase) {
    // Let asynchronous paint/layout finish before the host snapshots /proc.
    await sleep(220);
    const response = await fetch(`/phase/${phase}`, { method: 'POST', cache: 'no-store' });
    require(response.ok, `RSS checkpoint failed: ${phase}`);
  }
  function fixture(lines, variant) {
    return Array.from({ length: lines }, (_, i) => {
      const marker = i % 113 === 56 ? 'BENCH_NEEDLE' : 'ordinary';
      const long = i % 79 === 0 ? ' long_identifier'.repeat(12) : '';
      return `const item_${variant}_${i} = calculate(${i}, '${marker}'); // workspace example: cached row of project data${long}`;
    }).join('\n');
  }
  const percentile = (samples, p) => [...samples].sort((a, b) => a - b)[Math.ceil(samples.length * p) - 1];
  function syntax(parent) {
    const spans = [...parent.querySelectorAll('.cm-line span, .view-line span')];
    const token = text => spans.find(el => el.children.length === 0 && el.textContent.trim() === text);
    const keyword = token('const');
    const literal = token("'ordinary'");
    const colors = [keyword, literal].map(el => el ? getComputedStyle(el).color : null);
    return { distinctKeywordAndStringColors: !!keyword && !!literal && colors[0] !== colors[1], colors };
  }
  async function run() {
    const metrics = {}, checks = {}, details = {};
    const capturedErrors = [];
    const cancellations = { count: 0, firstStack: null };
    window.addEventListener('error', event => { if (event.message) capturedErrors.push(event.message); });
    window.addEventListener('unhandledrejection', event => {
      if (engine === 'monaco' && event.reason?.name === 'Canceled' && event.reason?.message === 'Canceled') {
        cancellations.count++;
        cancellations.firstStack ??= event.reason.stack;
      } else capturedErrors.push(String(event.reason));
    });
    const pane = document.querySelector('#editor');
    const tabbar = document.querySelector('#tabs');
    const chat = document.querySelector('#chat');
    const composer = document.querySelector('#composer');
    const history = document.querySelector('#history');
    const message = composer.querySelector('textarea');
    document.querySelector('#engine').textContent = engine;
    const small = fixture(180, 'small');
    const large = fixture(25000, 'main');
    const siblings = [fixture(25000, 'other'), fixture(180, 'a'), fixture(180, 'b')];
    await painted();
    require(document.visibilityState === 'visible', 'WebView not visible');
    await checkpoint('blank');
    details.files = { small: { bytes: small.length, lines: 180 }, large: { bytes: large.length, lines: 25000 },
      siblingBytes: siblings.map(doc => doc.length) };
    const options = { language: 'javascript' };
    const changes = [];
    const timed = (name, f) => {
      const t = performance.now();
      const result = f();
      metrics[name] = performance.now() - t;
      return result;
    };
    const globals = { codemirror: 'WorkspaceCodeMirror', monaco: 'BenchMonaco', textarea: 'BenchTextarea' };
    const scripts = { codemirror: 'workspace-codemirror.js', monaco: 'monaco.js', textarea: 'textarea.js' };
    const cold = performance.now();
    await Promise.all([asset(scripts[engine]), ...(engine === 'monaco' ? [asset('monaco.css', true)] : [])]);
    metrics.bundleLoadEvalMs = performance.now() - cold;
    const adapter = window[globals[engine]];
    let ed;
    timed('mountMs', () => { ed = adapter.mount(pane, { onChange: id => changes.push(id) }); });
    timed('smallOpenMs', () => ed.open('small', small, options));
    ed.focus();
    await painted();
    metrics.coldSmallToTwoRafMs = performance.now() - cold;
    details.navToSmallTwoRafMs = performance.now(); // Includes the pre-test blank RSS wait, not a by-product latency.
    checks.smallContent = ed.getValue() === small;
    for (let i = 0; i < 10; i++) {
      details.syntax = syntax(pane);
      if (details.syntax.distinctKeywordAndStringColors || engine === 'textarea') break;
      await painted();
    }
    checks.syntax = details.syntax.distinctKeywordAndStringColors === (engine !== 'textarea');
    await checkpoint('small');

    ed.close('small');
    const startLarge = performance.now();
    timed('largeOpenMs', () => ed.open('large', large, options));
    await painted();
    metrics.largeToTwoRafMs = performance.now() - startLarge;
    await checkpoint('large');
    const scroller = engine === 'codemirror' ? ed.view.scrollDOM : ed.view;
    const scroll = engine === 'monaco' ? y => scroller.setScrollTop(y, 1) : y => { scroller.scrollTop = y; };
    const scrollTop = () => engine === 'monaco' ? scroller.getScrollTop() : scroller.scrollTop;
    const jump = performance.now();
    scroll(360000);
    await painted();
    metrics.jumpToTwoRafMs = performance.now() - jump;
    checks.deepScroll = Math.abs(scrollTop() - 360000) <= 100;
    const idle = [];
    let previous = await raf();
    for (let i = 0; i < 32; i++) {
      const frame = await raf();
      idle.push(frame - previous);
      previous = frame;
    }
    metrics.idleFrameP50Ms = percentile(idle, 0.5);
    async function scrollPass(prefix) {
      const frames = [];
      let previous = await raf();
      for (let i = 0; i < 90; i++) {
        scroll(360000 + (i + 1) * 120);
        const frame = await raf();
        frames.push(frame - previous);
        previous = frame;
      }
      metrics[`${prefix}FrameP95Ms`] = percentile(frames, 0.95);
      metrics[`${prefix}FrameMaxMs`] = Math.max(...frames);
      metrics[`${prefix}FramesGt1p5Idle`] = frames.filter(ms => ms > 1.5 * metrics.idleFrameP50Ms).length;
      return { frames, finalY: scrollTop() };
    }
    const first = await scrollPass('scroll');
    scroll(360000);
    await sleep(220);
    await painted();
    const repeat = await scrollPass('repeatScroll');
    details.scroll = { idle, first, repeat };
    checks.scrollReached = [first, repeat].every(pass => Math.abs(pass.finalY - 370800) <= 100);

    const needle = 'BENCH_NEEDLE';
    const replacement = 'BENCH_FOUND!';
    ed.setSelection(0);
    await painted();
    const found = timed('findNextLargeMs', () => ed.findNext(needle));
    checks.findLarge = found === large.indexOf(needle) && ed.getSelection().to === found + needle.length;
    checks.replaceLarge = timed('replaceAllLargeMs', () => ed.replaceAll(needle, replacement));
    const expected = large.replaceAll(needle, replacement);
    checks.replaceLarge &&= ed.getValue() === expected;
    details.replacementCount = large.split(needle).length - 1;
    await painted();

    const ids = ['large', 'small', 'other', 'a', 'b'];
    timed('openFourInactiveMs', () => {
      [small, ...siblings].forEach((doc, i) => ed.open(ids[i + 1], doc, { ...options, activate: false }));
    });
    const tabs = ids.map(id => {
      const button = document.createElement('button');
      button.role = 'tab';
      button.textContent = `${id}.js`;
      button.setAttribute('aria-selected', String(id === 'large'));
      button.addEventListener('click', () => {
        ed.activate(id);
        for (const other of tabbar.children) other.setAttribute('aria-selected', String(other === button));
      });
      tabbar.append(button);
      return button;
    });
    ed.setSelection(71, 74);
    await painted();
    scroll(15000);
    await painted();
    const savedScroll = scrollTop();
    await checkpoint('fiveTabs');
    details.tabSwitches = [];
    for (const index of [1, 2, 3, 4, 0, 2, 1, 0, 4, 3, 0, 2, 0, 1, 0]) {
      const t = performance.now();
      tabs[index].click();
      const handlerMs = performance.now() - t;
      await painted();
      details.tabSwitches.push({ handlerMs, twoRafMs: performance.now() - t });
    }
    metrics.tabSwitchP50Ms = percentile(details.tabSwitches.map(x => x.handlerMs), 0.5);
    metrics.tabSwitchTwoRafP95Ms = percentile(details.tabSwitches.map(x => x.twoRafMs), 0.95);
    checks.tabsRetainEditsAndSelection = ed.getSelection().from === 71 && ed.getSelection().to === 74
      && ed.getValue() === expected && ed.getValue('other') === siblings[0];
    details.tabScroll = { before: savedScroll, after: scrollTop() };
    checks.tabsRetainScroll = savedScroll > 14000 && Math.abs(scrollTop() - savedScroll) <= 40;

    tabs[1].click();
    ed.focus();
    const narrow = performance.now();
    pane.classList.add('narrow');
    chat.classList.add('narrow');
    ed.setWrap(true);
    await painted();
    metrics.narrowSmallWrapTwoRafMs = performance.now() - narrow;
    const accessibleInput = document.activeElement;
    details.narrow = { paneWidth: pane.getBoundingClientRect().width, chatWidth: chat.getBoundingClientRect().width,
      editorWidth: ed.view.dom?.getBoundingClientRect().width ?? ed.view.getLayoutInfo?.().width ?? ed.view.clientWidth,
      inputTag: accessibleInput.tagName, inputLabel: accessibleInput.getAttribute('aria-label') };
    checks.narrow = details.narrow.paneWidth === 320 && details.narrow.editorWidth <= 320
      && details.narrow.editorWidth >= 300 && pane.contains(accessibleInput) && !!details.narrow.inputLabel;
    if (engine !== 'textarea') {
      await ed.openSearch();
      if (engine === 'monaco') await sleep(220); // Find widget uses a 200 ms CSS transition.
      await painted();
      const panel = pane.querySelector('.cm-search, .find-widget');
      const input = panel?.querySelector('.find-part .input, input[name="search"]') ?? panel?.querySelector('input');
      const rect = input?.getBoundingClientRect();
      details.narrow.search = { panelClass: panel?.className, focused: document.activeElement === input,
        inputRect: rect?.toJSON(), paneRect: pane.getBoundingClientRect().toJSON() };
      const bounds = pane.getBoundingClientRect();
      checks.narrowSearchPanel = !!rect && rect.width > 0 && rect.left >= bounds.left - 1
        && rect.right <= bounds.right + 1 && rect.top >= bounds.top - 1 && rect.bottom <= bounds.bottom + 1
        && document.activeElement === input && (engine === 'codemirror' || panel.classList.contains('visible'));
      ed.closeSearch();
    }
    ed.setSelection(0);
    ed.focus();
    // WebKit's DOM edit command, not simulated OS keys, clipboard, or IME input.
    const typed = engine === 'monaco' ? (ed.view.trigger('bench', 'type', { text: '// typed\n' }), true)
      : document.execCommand('insertText', false, '// typed\n');
    await painted();
    checks.editAndChangeCallback = typed && ed.getValue() === `// typed\n${small}` && changes.includes('small');

    composer.addEventListener('submit', event => {
      event.preventDefault();
      const row = document.createElement('li');
      row.textContent = message.value;
      history.append(row);
      message.value = '';
    });
    message.focus();
    const chatText = 'Review the current file, please.\nСпасибо!';
    const entered = document.execCommand('insertText', false, chatText);
    composer.querySelector('button').click();
    checks.chatTextarea = entered && message.value === '' && history.lastElementChild.textContent === chatText
      && composer.scrollWidth <= chat.clientWidth;
    await checkpoint('narrow');
    details.workerEventsDuringEditorTest = adapter.workerEvents ?? [];
    details.monacoCanceledRejections = cancellations;
    ed.destroy();
    tabbar.replaceChildren();
    await checkpoint('disposed');
    checks.disposedEditorDom = pane.childElementCount === 0;
    checks.noUnhandledErrors = capturedErrors.length === 0;
    checks.webViewVisibleAtEnd = document.visibilityState === 'visible';
    report({ engine, environment: { userAgent: navigator.userAgent, width: innerWidth, height: innerHeight,
      devicePixelRatio, origin: location.origin }, metrics, checks, details, capturedErrors });
  }
  run().catch(error => report({ engine, error: String(error.stack || error) }));
})();
