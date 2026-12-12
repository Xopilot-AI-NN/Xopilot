import { execFileSync, spawn } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { createRequire } from 'node:module';
import { cpus, release } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';
import { gzipSync } from 'node:zlib';

const source = dirname(fileURLToPath(import.meta.url));
const root = resolve(source, '../..');
const target = join(root, 'target/workspace-editor-bench');
const npm = join(target, 'npm');
const modules = join(npm, 'node_modules');
const assets = join(target, 'assets');
const rust = join(target, 'rust');
const helper = join(rust, 'debug/workspace-editor-bench-webkit');
const { values: args } = parseArgs({ options: {
  trials: { type: 'string', default: '6' }, out: { type: 'string' },
  'build-only': { type: 'boolean' }, 'skip-build': { type: 'boolean' },
} });
const trials = Number(args.trials);
if (!Number.isSafeInteger(trials) || trials < 1) throw new Error('--trials must be a positive integer');
const out = resolve(args.out ?? join(target, 'results.json'));
const text = path => readFileSync(path, 'utf8');
const json = path => JSON.parse(text(path));
const command = (cmd, argv, options = {}) => execFileSync(cmd, argv, { timeout: 240_000, ...options });
const version = (cmd, argv) => command(cmd, argv, { encoding: 'utf8' }).trim();

async function build() {
  mkdirSync(npm, { recursive: true });
  mkdirSync(assets, { recursive: true });
  for (const file of ['package.json', 'package-lock.json']) copyFileSync(join(source, file), join(npm, file));
  command('npm', ['ci', '--ignore-scripts', '--no-audit', '--no-fund'], { cwd: npm, stdio: 'inherit' });
  command('cargo', ['build', '--locked', '--jobs', '2', '--manifest-path', join(source, 'native/Cargo.toml'), '--target-dir', rust],
    { cwd: source, env: { ...process.env, CARGO_PROFILE_DEV_DEBUG: '0' }, stdio: 'inherit' });
  const esbuild = createRequire(join(npm, 'package.json'))('esbuild');
  const bundles = {
    'workspace-codemirror': [join(source, 'codemirror.js'), 'WorkspaceCodeMirror'],
    monaco: [join(source, 'monaco.js'), 'BenchMonaco'],
    'monaco.worker': [join(modules, 'monaco-editor/esm/vs/editor/common/services/editorWebWorkerMain.js')],
    textarea: [join(source, 'textarea.js'), 'BenchTextarea'],
  };
  for (const [name, [entry, globalName]] of Object.entries(bundles)) {
    await esbuild.build({
      entryPoints: [entry], outfile: join(assets, `${name}.js`), bundle: true, minify: true,
      format: 'iife', ...(globalName ? { globalName } : {}), target: 'safari18', nodePaths: [modules],
      loader: { '.ttf': 'dataurl' }, legalComments: 'eof',
      // Monaco's import.meta.url worker fallback is replaced by our explicit getWorker.
      logOverride: { 'empty-import-meta': 'silent' },
    });
  }
  for (const file of ['index.html', 'bench.js', 'probe.html', 'probe.js', 'worker-probe.js']) {
    copyFileSync(join(source, file), join(assets, file));
  }
}
if (!args['skip-build']) await build();
if (args['build-only']) {
  console.log(`Bundles: ${assets}`);
  process.exit(0);
}
if (!existsSync(helper)) throw new Error('GTK helper missing; run without --skip-build');

const names = ['textarea', 'codemirror', 'monaco'];
const orderings = [[0, 1, 2], [1, 2, 0], [2, 0, 1], [0, 2, 1], [2, 1, 0], [1, 0, 2]];
const phases = ['blank', 'small', 'large', 'fiveTabs', 'narrow', 'disposed'];
const files = ['index.html', 'bench.js', 'probe.html', 'probe.js', 'worker-probe.js',
  'workspace-codemirror.js', 'monaco.js', 'monaco.css', 'monaco.worker.js', 'textarea.js'];
const blobs = new Map(files.map(file => [`/${file}`, readFileSync(join(assets, file))]));
const sizes = Object.fromEntries([...blobs].map(([path, bytes]) => [path.slice(1), {
  rawBytes: bytes.length, gzipBytes: gzipSync(bytes, { level: 9 }).length,
}]));

function procFile(pid, file) {
  try { return text(`/proc/${pid}/${file}`); }
  catch { return ''; }
}
const kib = (data, name) => {
  const value = data.match(new RegExp(`^${name}:\\s*(\\d+) kB`, 'm'))?.[1];
  return value === undefined ? null : Number(value);
};
function memory(hostPid) {
  const processTable = readdirSync('/proc').filter(x => /^\d+$/.test(x)).map(pid => {
    const status = procFile(pid, 'status');
    return { pid: Number(pid), ppid: Number(status.match(/^PPid:\s*(\d+)/m)?.[1]), status };
  });
  const pids = new Set([hostPid]);
  let previousSize = -1;
  while (previousSize !== pids.size) {
    previousSize = pids.size;
    for (const row of processTable) if (pids.has(row.ppid)) pids.add(row.pid);
  }
  const rows = processTable.filter(row => pids.has(row.pid)).map(({ pid, ppid, status }) => {
    const name = status.match(/^Name:\s*(.*)$/m)?.[1] ?? '';
    const argv0 = procFile(pid, 'cmdline').split('\0', 1)[0].split('/').at(-1);
    const kind = pid === hostPid ? 'host'
      : /WebKitWebProce/.test(`${argv0} ${name}`) ? 'web'
      : /WebKitNetworkPro/.test(`${argv0} ${name}`) ? 'network'
      : /WebKitGPUProce/.test(`${argv0} ${name}`) ? 'gpu' : 'other';
    if (kind === 'other') return { pid, ppid, name, kind };
    const smaps = procFile(pid, 'smaps_rollup');
    return { pid, ppid, name, kind, rssKiB: kib(smaps, 'Rss') ?? kib(status, 'VmRSS'),
      rssSource: kib(smaps, 'Rss') === null ? 'status:VmRSS' : 'smaps_rollup:Rss', pssKiB: kib(smaps, 'Pss') };
  });
  const web = rows.filter(x => x.kind === 'web');
  const webkit = rows.filter(x => ['web', 'network', 'gpu'].includes(x.kind));
  const sum = (subset, key) => subset.length && subset.every(x => x[key] !== null)
    ? subset.reduce((acc, x) => acc + x[key], 0) : null;
  return { webRssKiB: sum(web, 'rssKiB'), webPssKiB: sum(web, 'pssKiB'),
    webkitRssKiB: web.length ? sum(webkit, 'rssKiB') : null, webkitPssKiB: web.length ? sum(webkit, 'pssKiB') : null, processes: rows };
}

let active;
const server = createServer((req, res) => {
  const path = new URL(req.url, 'http://127.0.0.1').pathname;
  res.setHeader('Cache-Control', 'no-store');
  if (req.method === 'POST' && path.startsWith('/phase/')) {
    const phase = path.slice('/phase/'.length);
    if (!active || !phases.includes(phase) || active.snapshots[phase]) { res.writeHead(400).end(); return; }
    active.snapshots[phase] = memory(active.pid);
    res.writeHead(204).end();
  } else if (req.method === 'GET' && blobs.has(path)) {
    const body = blobs.get(path);
    res.setHeader('Content-Type', path.endsWith('.html') ? 'text/html; charset=utf-8'
      : path.endsWith('.css') ? 'text/css' : 'text/javascript');
    res.setHeader('Content-Length', body.length);
    res.end(body);
  } else {
    res.writeHead(404).end();
  }
});
await new Promise((ok, fail) => { server.once('error', fail); server.listen(0, '127.0.0.1', ok); });
const origin = `http://127.0.0.1:${server.address().port}`;

async function launch(url, extra = []) {
  const begin = performance.now();
  const child = spawn(helper, [url, ...extra], { stdio: ['ignore', 'pipe', 'pipe'] });
  const snapshots = {};
  const stderr = [];
  active = { pid: child.pid, snapshots };
  let host, result, failure;
  const lines = createInterface({ input: child.stdout });
  lines.on('line', line => {
    try {
      if (line.startsWith('HOST ')) host = JSON.parse(line.slice(5));
      if (line.startsWith('RESULT ')) result = JSON.parse(line.slice(7));
    } catch (error) { failure = error.message; }
  });
  child.stderr.setEncoding('utf8').on('data', data => stderr.push(data));
  const timeout = setTimeout(() => { failure = 'visible GTK helper timed out after 35s'; child.kill('SIGKILL'); }, 35_000);
  try {
    const [code, signal] = await new Promise((ok, fail) => {
      child.once('error', fail);
      child.once('close', (code, signal) => ok([code, signal]));
    });
    const nativeStderr = stderr.join('').trim();
    if (failure || !host || !result || code !== 0) {
      return { error: failure || `missing GTK result (exit ${code}, signal ${signal})`, host, snapshots, nativeStderr };
    }
    return { host, ...result, snapshots, nativeStderr, totalHostMs: performance.now() - begin };
  } finally { clearTimeout(timeout); active = null; }
}
const startedAt = new Date().toISOString();
const records = [], protocolProbes = {};
const lock = json(join(source, 'package-lock.json'));
const versions = Object.fromEntries(Object.entries(lock.packages).filter(([key]) => key.startsWith('node_modules/')
  && !key.startsWith('node_modules/@esbuild/')).map(([key, value]) => [key.slice('node_modules/'.length), value.version]));
const summarize = samples => {
  const xs = samples.filter(Number.isFinite).sort((a, b) => a - b);
  if (!xs.length) return null;
  const m = Math.floor(xs.length / 2);
  return { n: xs.length, median: xs.length % 2 ? xs[m] : (xs[m - 1] + xs[m]) / 2, min: xs[0], max: xs.at(-1) };
};
function makeSummary() {
  return Object.fromEntries(names.map(engine => {
    const rs = records.filter(x => x.engine === engine && x.passed);
    const metrics = new Set(rs.flatMap(r => Object.keys(r.metrics)));
    const pick = fn => summarize(rs.map(fn));
    return [engine, { validTrials: rs.length, metrics: Object.fromEntries([...metrics].map(k => [k, pick(r => r.metrics[k])])),
      memory: Object.fromEntries(phases.map(p => [p, Object.fromEntries(['webRssKiB', 'webPssKiB', 'webkitRssKiB', 'webkitPssKiB']
        .map(k => [k, pick(r => r.snapshots[p]?.[k])]))])),
    }];
  }));
}
function saveReport() {
  mkdirSync(dirname(out), { recursive: true });
  writeFileSync(out, JSON.stringify({ schema: 1, startedAt, updatedAt: new Date().toISOString(), trialsPerEngine: trials,
    hostConfig: { cpu: cpus()[0]?.model, kernel: release(), arch: process.arch, node: process.version,
      sessionType: process.env.XDG_SESSION_TYPE ?? null }, versions, sizes, protocolProbes, records, summary: makeSummary(),
  }, null, 2) + '\n');
}
try {
  for (let trial = 0; trial < trials; trial++) {
    for (const name of orderings[trial % orderings.length].map(i => names[i])) {
      const record = await launch(`${origin}/index.html?engine=${name}`);
      const failed = Object.entries(record.checks ?? {}).filter(([, ok]) => !ok).map(([key]) => key);
      const passed = !record.error && record.checks && !failed.length && phases.every(p => record.snapshots[p]);
      records.push({ ...record, engine: name, trial: trial + 1, passed: !!passed, failed });
      console.log(`${trial + 1}/${trials} ${name}: ${passed ? `${record.metrics.coldSmallToTwoRafMs.toFixed(1)} ms` : record.error || failed.join(', ')}`);
      saveReport();
    }
  }
  protocolProbes.http = await launch(`${origin}/probe.html`);
  protocolProbes.dioxus = await launch('dioxus://index.html/', [assets]);
  saveReport();
  console.log(`JSON: ${out}`);
  const standalonePassed = probe => probe.codeMirrorStandalone
    && Object.values(probe.codeMirrorStandalone).every(Boolean);
  if (records.some(r => !r.passed) || Object.values(protocolProbes).some(probe => probe.error || !standalonePassed(probe))
    || !protocolProbes.http.monaco?.rpcObserved) process.exitCode = 1;
} finally { await new Promise(ok => server.close(ok)); }
