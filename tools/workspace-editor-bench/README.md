# Workspace editor benchmark — Linux WebKitGTK

Opt-in runner: no Xopilot startup, app database, production npm dependencies, or browser driver. The isolated Rust helper uses the desktop app's `gtk` and `webkit2gtk` crate versions. Each sample opens a real GTK 3 window with a new ephemeral WebKit context. Run in a visible GTK session; don't cover/minimize the benchmark window or run GUI-heavy work in parallel if you want comparable frame timings.

From the repository root, with Node/npm, Cargo/Rust, GTK 3 and WebKitGTK 4.1 development headers (`gtk+-3.0`, `webkit2gtk-4.1`):

```sh
node tools/workspace-editor-bench/run.mjs
```

This builds with locked npm/Cargo dependencies (registry access on first use), then runs all six permutations of the three variants. Default output: `target/workspace-editor-bench/results.json`. Use `--trials 1 --out target/workspace-editor-bench/smoke.json` for a quick check, `--build-only` to produce the bundles without opening windows, or `--skip-build` to reuse the existing helper and assets. The runner exits nonzero on functional failures and saves the observations even then. Timed assets come from an allowlisted loopback HTTP server with `Cache-Control: no-store`; no third-party service or real workspace file is used.

## What the numbers mean

- **Cold small:** from requesting the editor bundle (and Monaco CSS) to two `requestAnimationFrame` callbacks after mount/open/focus, with a fresh process/context and no prior editor evaluation. Excludes GTK startup, fixture generation and the blank RSS checkpoint. This isn't a disk-cache-cold system boot. Two rAFs are a consistent rendering proxy, not a compositor paint timestamp; WebKit's page clock was quantized to milliseconds in this run.
- **Files and tabs:** deterministic ASCII JavaScript, 180 lines / 18,363 B and 25,000 lines / 2,614,527 B, including occasional long lines; five tabs have two large and three small files. A single visible editor is reused per engine. CodeMirror retains `EditorState`s, Monaco retains models/view state, and textarea swaps strings and restores selection/scroll. The test checks edited content, selection and scroll on return to a tab. No filesystem/watcher/bridge latency is included.
- **Scroll:** a deep jump, then two passes over the same region programmatically scrolling 120 px per rAF, 90 frame intervals per pass. JSON includes frame intervals, p95, max and count above 1.5× idle median. Not an OS wheel, input-to-paint or compositor tracing test.
- **Find/replace:** next literal case-sensitive match (selection + reveal) and replace all 221 matches, timed synchronously. These use each engine's relevant APIs, not timing a simulated series of keystrokes in its search widget. The 320 px probe separately opens and focuses the search field for both editors and enables wrapping for all three. CodeMirror uses its search extension, Monaco uses model search and an undoable batch, and textarea uses `indexOf`/`replaceAll` without per-document undo or highlighting. This is not a regex, multiline or arbitrary-language study.
- **Functional checks:** actual computed colors for a JS keyword and string; a focused, labelled input and edit callback; a separate plain chat `textarea` that inserts and sends a multiline message at 320 px. See `index.html` and `bench.js` for the working mock chat. Text entry uses WebKit's DOM edit command (Monaco uses its editor `type` command); no IME, clipboard, screen reader or OS keyboard coverage. Only the local JS tokenizer/parser is used here—not TS services, LSP, or semantic highlighting. The Monaco build uses the standalone editor API, find contribution and JS Monarch tokenizer, not the full language suite.
- **Memory:** samples after 220 ms at each checkpoint. JSON includes the identified WebContent, Network and any GPU subprocesses descended from the helper, with separate totals and process IDs. `Rss`/`Pss` from `/proc/<pid>/smaps_rollup` are preferred; otherwise `VmRSS` with PSS unavailable. Missing memory is `null`, never zero. These are process measurements (not JS heap); the sum of RSS can double count shared pages. The blank page has the same chat and generated fixture strings but no editor. Cache/allocator/GC can retain pages after destroy, so `disposed` is not a leak test.
- **Workers:** a separate disposable window per protocol checks classic and module external workers, a blob classic worker, a blob module importing a URL, and an actual Monaco diff with worker RPC messages. The `dioxus://index.html/` probe reproduces Wry's secure scheme registration in the helper, not the app's complete resource handler or CSP. Worker probe costs are not mixed into editor timings or RSS. Unhandled Monaco `Canceled: Canceled` rejections are counted separately from other errors; see the raw stack/count in JSON.

## Measured run (2026-12-06)

Linux x86_64, Intel Core 5 210H, GTK 3.24.52 / WebKitGTK 2.54.3, Wayland. All 18 samples passed (six fresh WebViews per engine). Medians across trials, in ms unless noted; brackets show min–max when useful. Raw observations and the complete summary are in `target/workspace-editor-bench/results.json`.

| Scenario | textarea | CodeMirror 6.0.2 | Monaco 0.58.0 |
| --- | ---: | ---: | ---: |
| Cold small → two rAF | 33.5 [32–38] | 71 [69–73] | 202 [195–213] |
| Large → two rAF | 291 [287–313] | 25.5 [19–37] | 81 [76–86] |
| First scroll, p95 / max frame interval | 17 / 17 | 17.5 / 111.5 | 17 / 17 |
| Repeat scroll, p95 / max frame interval | 17 / 17 | 18 / 18 | 17 / 17 |
| Find next / replace all, large | 0.5 / 6 | 8 / 84.5 | 2 / 10 |
| Tab switch, handler p50 / two-rAF p95 | 45.5 / 233.5 | 7 / 50 | 11 / 62 |
| Narrow 320 px + wrap → two rAF | 27 | 33.5 | 32.5 |
| WebContent RSS, blank / small / large / five tabs (MiB) | 230.0 / 237.3 / 307.1 / 305.0 | 230.2 / 265.1 / 266.7 / 342.2 | 230.0 / 328.5 / 380.5 / 405.6 |
| WebContent PSS, five tabs (MiB) | 221.6 | 258.6 | 321.6 |
| Editor assets loaded on cold open, raw / gzip (KiB) | 1.7 / 0.9 | 496.8 / 166.1 | 2927.9 / 742.6 |

**Recommendation:** use CodeMirror for workspace files; keep the chat composer a native textarea. CodeMirror opened the large file and switched tabs faster than Monaco, used less WebContent memory, and has a smaller single-file integration. Don't ignore the trade-off: CodeMirror hit a 104–119 ms max frame interval on the first deep pass in every trial (17–18 ms on the repeat), and Monaco's 10 ms large replace-all was substantially faster. If huge-file scrolling or frequent bulk edits dominate, test those on representative project files before locking in the choice. Monaco emitted 16 `Canceled: Canceled` rejections per sample; no other uncaught errors were recorded.

All four worker probe variants passed on both origins, and Monaco completed the diff with five worker replies and no fallback warning in each probe. The separate Monaco worker weighs another ~337 KiB raw (~99 KiB gzip) when loaded. No worker was started during the JS-only workspace trials. The 320 px chat, focused search widget (where present) and tab state checks passed on all applicable trials.

## Standalone CodeMirror handoff

The artifact is `target/workspace-editor-bench/assets/workspace-codemirror.js`, built from `codemirror.js`. It's a classic minified IIFE with a `window.WorkspaceCodeMirror` global; no runtime npm imports, external editor CSS or worker. It needs a parent with a height and an editor height rule such as `#editor .cm-editor { height: 100%; }`. Use a normal asset URL, not a string of inline code. Example API:

```js
// After loading workspace-codemirror.js as a classic <script>:
const dirty = new Set();
const editor = window.WorkspaceCodeMirror.mount(document.querySelector('#editor'), {
  label: 'Workspace file editor',
  onChange(id) { dirty.add(id); },
});
editor.open('main.js', "const value = 'demo';\n", { language: 'javascript' });
editor.open('notes.txt', 'Workspace notes', { activate: false }); // Defaults to plain text.
editor.activate('main.js');
editor.focus();
editor.setWrap(true);
editor.openSearch();  // Or findNext(text), replaceAll(text, replacement), closeSearch().
const textForSave = editor.getValue('main.js');
// When unmounting: editor.destroy();
```

`onChange(id)` reports changed documents without materializing the full text on every keystroke. `getSelection(id)`, `setSelection(from, to)`, `replaceRange(from, to, text)` (UTF-16 offsets), `undo()`, `redo()`, and `close(id)` are also available. Keep one controller per mounted editor area, pass stable tab IDs and destroy on unmount. Language support in this artifact is plain text and JavaScript. The same standalone bundle is tested by `probe.html`/`probe.js` on both origins, including two tab states, edits, undo/redo, change callback, search/replace, focus, wrapping and disposal.
