// Focused Linux WebKit diagnostics. Use with a --dev-test bundle on Niri:
// node scripts/ui/profile_diagnostics.cjs <checkout> <binary> <new-artifact-dir>
// Optional: PROFILE_DIAG_CASES=nick-390-settings,age-background PROFILE_DIAG_SCREENSHOTS=1
const assert = require('node:assert/strict');
const {spawn, execFileSync} = require('node:child_process');
const fs = require('node:fs');
const net = require('node:net');
const os = require('node:os');
const path = require('node:path');

const [checkoutArg, binaryArg, outputArg] = process.argv.slice(2);
const only = new Set((process.env.PROFILE_DIAG_CASES || '').split(',').filter(Boolean));
const captureScreenshots = process.env.PROFILE_DIAG_SCREENSHOTS === '1';
const expectedCases = ['profile','nick-390-direct','nick-390-settings','nick-1000-offline',
    'nick-390-window-blur','age-blur','age-enter','age-background'];
for (const name of only) assert(expectedCases.includes(name), 'Unknown case: ' + name);
assert(checkoutArg && binaryArg && outputArg && process.env.NIRI_SOCKET,
    'Usage (on Niri): profile_diagnostics.cjs <checkout> <binary> <new-artifact-dir>');
const checkout = path.resolve(checkoutArg);
const binary = fs.realpathSync(binaryArg);
const output = path.resolve(outputArg);
fs.mkdirSync(output, {mode: 0o700});
const root = fs.mkdtempSync(path.join(os.tmpdir(), 'xopilot-profile-'));
const socket = path.join(root, 'ui.sock');
const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
const niri = (...args) => execFileSync('niri', ['msg', ...args], {encoding: 'utf8', timeout: 5000});
const git = (...args) => execFileSync('git', ['--no-pager', ...args], {cwd: checkout, encoding: 'utf8'}).trim();
const report = {checkout, binary, head: git('rev-parse', 'HEAD'),
    status: git('--no-optional-locks', 'status', '--short'), compositorFocus: [], cases: []};
const saveReport = () => fs.writeFileSync(path.join(output, 'report.json'), JSON.stringify(report, null, 2) + '\n');
let child, windowId, current, previousWindow, compositor;
const focusWindow = id => niri('action','focus-window','--id',String(id));

function evaluate(script) {
    return new Promise((resolve, reject) => {
        const connection = net.createConnection(socket, () => connection.write(JSON.stringify(script) + '\n'));
        let buffer = '';
        connection.on('error', reject);
        connection.setTimeout(8000, () => connection.destroy(Error('WebKit timeout: ' + script.slice(0, 100))));
        connection.on('data', chunk => {
            buffer += chunk;
            const end = buffer.indexOf('\n');
            if (end < 0) return;
            connection.end();
            try {
                const response = JSON.parse(buffer.slice(0, end));
                const error = response.error || response.value?.__ui_error;
                if (error) reject(Error(error));
                else resolve(response.value);
            } catch (error) { reject(error); }
        });
    });
}
async function until(script, message, timeout = 7000) {
    const end = Date.now() + timeout;
    do {
        if (await evaluate(script)) return;
        await wait(80);
    } while (Date.now() < end);
    throw Error(message);
}
// Match the desktop helpers' event scheduling, hit test, and delays.
async function click(label) {
    await until(`
        const scope = [...document.querySelectorAll('.floating-menu')].pop()
            || [...document.querySelectorAll('[aria-modal="true"]')].pop() || document;
        const candidates = [...scope.querySelectorAll('button')].filter(x => !x.closest('[inert]')
            && !x.disabled && x.getClientRects().length && getComputedStyle(x).visibility !== 'hidden');
        const label = ${JSON.stringify(label)};
        const button = candidates.find(x => x.title === label || x.getAttribute('aria-label') === label)
            || candidates.find(x => x.innerText.trim() === label) || candidates.find(x => x.innerText.includes(label));
        if (!button) return false;
        button.scrollIntoView({block:'nearest'});
        const r = button.getBoundingClientRect();
        const hit = document.elementFromPoint(r.x + r.width/2, r.y + r.height/2);
        if (!hit || !button.contains(hit)) return false;
        setTimeout(() => button.click(), 0); return true;
    `, 'Button unavailable: ' + label, 2200);
    await wait(170);
}
async function input(selector, value) {
    await evaluate(`const field = document.querySelector(${JSON.stringify(selector)});
        if (!field) throw Error('Missing input: ' + ${JSON.stringify(selector)});
        field.value = ${JSON.stringify(value)};
        setTimeout(() => field.dispatchEvent(new Event('input',{bubbles:true})),0); return true;`);
    await wait(100);
}
const close = () => click('Закрыть окно');
const leave = () => evaluate("setTimeout(()=>document.querySelector('.dialog-account').focus({preventScroll:true}),0);return true;");
const resize = width => niri('action', 'set-window-width', '--id', String(windowId), String(width));
function screenshot(name) {
    current.screenshots ??= [];
    current.screenshots.push({name, epochMs:Date.now()});
    niri('action', 'screenshot-window', '--id', String(windowId), '--path', path.join(output, `${current.name}-${name}.png`));
}

async function installRecorder() {
    await evaluate(`
        const age = '#profile-age-input', nick = '.profile-name-input';
        const controls = age + ',' + nick + ',.profile-name,.profile-age-value';
        const selectors = {dialog:'.dialog-account', body:'.dialog-account .dialog-body',
            card:'.profile-identity', copy:'.profile-identity-copy', avatar:'.profile-avatar-action',
            age, nick, ageError:'#profile-age-error', nickError:'#profile-name-error',
            ageButton:'.profile-age-value', nickButton:'.profile-name'};
        const describe = node => !node ? null : node === window ? 'window'
            : [node.localName, node.id, node.className?.baseVal ?? node.className,
                node.getAttribute?.('data-dioxus-id')].join('|');
        const events = [];
        const record = (kind, meta = {}) => {
            if (events.length < 2000) events.push({ms:performance.now(),kind,active:describe(document.activeElement),
                hasFocus:document.hasFocus(),...meta});
        };
        for (const kind of ['click','focus','blur','input','keydown']) window.addEventListener(kind, e => {
            const target = e.target;
            if (target === window || target.matches?.(controls + ',.dialog-account,#chat-prompt')
                || (kind === 'click' && target.closest?.('.dialog-account button'))) {
                record(kind,{target:describe(target),label:target.title || target.getAttribute?.('aria-label'),
                    value:target.value,key:e.key,related:describe(e.relatedTarget),trusted:e.isTrusted});
            }
        }, true);
        const changes = new MutationObserver(records => {
            const watched = controls + ',#profile-age-error,#profile-name-error';
            for (const {addedNodes,removedNodes} of records) for (const [kind,nodes] of [['add',addedNodes],['remove',removedNodes]]) {
                for (const node of nodes) if (node.nodeType === 1) {
                    const fields = [...(node.matches(watched) ? [node] : []), ...node.querySelectorAll(watched)];
                    for (const field of fields) record(kind,{target:describe(field),value:field.value,text:field.textContent});
                }
            }
        });
        changes.observe(document.body,{subtree:true,childList:true});
        window.profileDiag = {events, state:() => {
            const nodes = Object.fromEntries(Object.entries(selectors).map(([name,s]) => {
                const e = document.querySelector(s);
                if (!e) return [name,null];
                const css = getComputedStyle(e), r = e.getBoundingClientRect();
                const hit = document.elementFromPoint(r.x + r.width/2, r.y + r.height/2);
                return [name,{node:describe(e),rect:r.toJSON(),width:css.width,minWidth:css.minWidth,maxWidth:css.maxWidth,
                    flex:css.flex,display:css.display,overflowX:css.overflowX,clientWidth:e.clientWidth,scrollWidth:e.scrollWidth,
                    value:e.value,ariaInvalid:e.getAttribute('aria-invalid'),describedBy:e.getAttribute('aria-describedby'),
                    text:name.endsWith('Button') || name.endsWith('Error') ? e.textContent.trim() : undefined,
                    hit:describe(hit),hitInside:!!hit && e.contains(hit)}];
            }));
            return {ms:performance.now(),timeOrigin:performance.timeOrigin,viewport:[innerWidth,innerHeight],media449:matchMedia('(max-width:449px)').matches,
                pixelRatio:devicePixelRatio,hasFocus:document.hasFocus(),active:describe(document.activeElement),...nodes};
        }};
        return true;
    `);
}
async function sample(label) {
    const state = await evaluate('return window.profileDiag.state();');
    current.samples.push({label, ...state});
    return state;
}
async function diagnostic(name, run) {
    if (only.size && !only.has(name)) return;
    current = {name, checks:[], samples:[]};
    report.cases.push(current);
    await evaluate('window.profileDiag.events.length=0;return true;');
    try {
        await run();
        current.outcome = 'pass';
    } catch (error) {
        current.outcome = 'fail';
        current.error = error.message;
        await sample('failure').catch(() => {});
        try { screenshot('failure'); } catch (_) {}
    }
    saveReport();
    current.events = await evaluate('return window.profileDiag.events;');
    saveReport();
    console.log(name + ': ' + current.outcome + (current.error ? ' — ' + current.error : ''));
}
async function viewport(width) {
    focusWindow(windowId);
    await until('return document.hasFocus();', 'Test window did not gain focus');
    if (await evaluate("return !!document.querySelector('.dialog');")) await close();
    resize(width);
    await until(`return innerWidth===${width};`, `Requested viewport ${width} CSS px was not reached`);
    await wait(400);
}
async function fromSettings(width, client) {
    if (width === 390) await client.click('Открыть меню');
    await client.click('Настройки');
    await client.click('Профиль и аккаунт');
}
async function nick(width, offline, settings = true, loseFocus = false) {
    await viewport(settings ? width : 1000);
    const client = offline || {click,input};
    if (settings) await fromSettings(width, client);
    else {
        await click('Аккаунт');
        resize(width);
        await until(`return innerWidth===${width};`, 'Direct profile resize did not settle');
        await wait(400);
    }
    await sample('before click');
    await client.click('Изменить имя');
    const state = await sample('after click');
    assert(state.nick, 'Nickname editor missing after click');
    const fits = state.nick.rect.left >= state.card.rect.left && state.nick.rect.right <= state.card.rect.right;
    const value = width === 390 ? 'Имя на узком экране' : 'UI Test';
    // Use a distinct value if another case already saved the same fixture.
    const next = state.nick.value === value ? value + ' 2' : value;
    if (loseFocus) {
        assert(state.hasFocus && state.active === state.nick.node, 'Nickname was not initially focused');
        focusWindow(previousWindow);
        await until('return !document.hasFocus();', 'Expected background window');
        await until("return !document.querySelector('.profile-name-input');", 'Window blur did not close nickname editor');
        const lost = await sample('after window focus loss');
        assert(!lost.hasFocus && lost.nickButton, 'Expected original nickname button after window blur');
        assert(await evaluate(`return window.profileDiag.events.some(e => e.kind==='blur' && e.target===${JSON.stringify(state.nick.node)} && !e.hasFocus);`), 'No field blur on window focus loss');
        await assert.rejects(() => client.input('.profile-name-input', next), /Missing input|Нет поля/);
        focusWindow(windowId);
        await until('return document.hasFocus();', 'Failed to regain edit window');
        await client.click('Изменить имя');
        await sample('after retry with focus');
    }
    await client.input('.profile-name-input', next);
    await sample('before blur');
    await leave();
    await until(`return document.querySelector('.profile-name span:first-child')?.textContent===${JSON.stringify(next)};`, 'Nickname not saved after blur');
    await sample('after save');
    await close();
    if (settings) await fromSettings(width, client);
    else {
        await viewport(1000);
        await click('Аккаунт');
    }
    const reopened = await sample('reopened');
    assert(reopened.nickButton?.text.startsWith(next), 'Nickname not restored');
    assert(fits, `Nickname outside card: input right=${state.nick.rect.right}, card right=${state.card.rect.right}`);
    if (captureScreenshots && width === 390 && settings) {
        await client.click('Изменить имя');
        screenshot('editor');
    }
}
async function age(mode) {
    await viewport(1000);
    await click('Аккаунт');
    if (mode === 'background') {
        focusWindow(previousWindow);
        await until('return !document.hasFocus();', 'Expected background window');
    }
    await click('Изменить возраст');
    const start = await sample('after click');
    assert(start.age, 'Age editor missing after click');
    await input('.profile-age-input', '131');
    await sample('before validation');
    if (mode === 'enter') {
        await evaluate("const f=document.querySelector('#profile-age-input');setTimeout(()=>f.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',bubbles:true,cancelable:true})),0);return true;");
    } else await leave();
    await wait(170);
    const after = await sample('after validation');
    if (mode === 'background') {
        assert(!start.hasFocus && start.active === start.age.node, 'Expected DOM focus without window focus');
        assert(!after.hasFocus && after.age?.value === '131' && !after.ageError, 'Expected pending invalid draft without window focus');
        await assert.rejects(() => until("return !!document.querySelector('#profile-age-error');", 'Подсказка о неверном возрасте не появилась'), /Подсказка о неверном возрасте не появилась/);
        await sample('after full alert wait');
        assert(await evaluate("return !window.profileDiag.events.some(e=>e.kind==='blur' && e.target?.includes('|profile-age-input|'));"), 'Unexpected age blur while backgrounded');
        focusWindow(windowId);
        await until('return document.hasFocus();', 'Failed to regain edit window');
        await evaluate("document.querySelector('#profile-age-input').focus();return true;");
        await leave();
    }
    await until("return !!document.querySelector('#profile-age-error');", 'Подсказка о неверном возрасте не появилась');
    const state = await sample('alert');
    if (captureScreenshots && mode === 'enter') screenshot('alert');
    assert.equal(state.age?.value, '131');
    assert.equal(state.age.ariaInvalid, 'true');
    assert.equal(state.age.describedBy, 'profile-age-error');
    assert.match(state.ageError.text, /от 0 до 130/);
    await evaluate("document.querySelector('#profile-age-input').focus();return true;");
    await input('.profile-age-input', '42');
    await leave();
    await until("return document.querySelector('.profile-age-value')?.innerText.includes('42') && !document.querySelector('#profile-age-input');", 'Valid age not saved after blur');
    await sample('after correction');
}

async function main() {
    previousWindow = JSON.parse(niri('--json','focused-window'))?.id;
    compositor = spawn('niri',['msg','--json','event-stream'],{stdio:['ignore','pipe','ignore']});
    const lines = require('node:readline').createInterface({input:compositor.stdout});
    lines.on('line', line => {
        const event = JSON.parse(line).WindowFocusChanged;
        if (event) report.compositorFocus.push({epochMs:Date.now(),windowId:event.id});
    });
    const fd = fs.openSync(path.join(output, 'app.log'), 'w');
    child = spawn(binary, [], {cwd:checkout, stdio:['ignore',fd,fd], env:{...process.env,
        XOPILOT_UI_SOCKET:socket, XOPILOT_DATA_DIR:path.join(root,'data'),
        XOPILOT_MODELS_DIR:path.join(root,'models'), GSETTINGS_BACKEND:'memory'}});
    fs.closeSync(fd);
    child.on('error', error => {report.launchError = error.message;});
    for (let i=0;;i++) {
        try { await evaluate('return document.readyState;'); break; }
        catch (error) {
            if (i>=100 || report.launchError || child.exitCode!==null || !['ENOENT','ECONNREFUSED'].includes(error.code)) throw error;
            await wait(80);
        }
    }
    await until("return !!document.querySelector('.app[data-ready=true] #chat-prompt');", 'App not ready');

    for (let i=0; i<30 && !windowId; i++) {
        windowId = JSON.parse(niri('--json','windows')).find(w => w.pid === child.pid)?.id;
        if (!windowId) await wait(100);
    }
    assert(windowId, 'Test window not found');
    report.windowId = windowId;
    report.previousWindow = previousWindow;
    if (!previousWindow) assert(!only.has('age-background') && !only.has('nick-390-window-blur'),
        'A second compositor window is required for focus-loss diagnostics');
    niri('action','move-window-to-floating','--id',String(windowId));
    niri('action','set-window-height','--id',String(windowId),'767');
    await viewport(1000);
    await installRecorder();
    const profile = require(path.join(checkout,'scripts/check-ui-features.cjs')).profile;
    const offline = require(path.join(checkout,'scripts/ui/client.cjs'))(evaluate);
    await diagnostic('profile', () => profile({evaluate,wait,click,input,close,until,resize,requests:[],
        screenshot:captureScreenshots ? screenshot : () => {},
        check:async (name, script) => {
            current.checks.push(name);
            if (/возраст|ник|ширин/i.test(name)) await sample(name);
            assert(await evaluate(script), name);
        }}));
    await diagnostic('nick-390-direct', () => nick(390, null, false));
    await diagnostic('nick-390-settings', () => nick(390));
    await diagnostic('nick-1000-offline', () => nick(1000, offline));
    if (previousWindow) await diagnostic('nick-390-window-blur', () => nick(390, null, true, true));
    for (const mode of ['blur','enter',...(previousWindow ? ['background'] : [])]) {
        await diagnostic('age-'+mode, () => age(mode));
    }
}
main().catch(error => {report.fatal = error.stack; console.error(error);}).finally(async () => {
    if (child?.pid && child.exitCode === null && child.signalCode === null) {
        const ended = new Promise(resolve => child.once('exit', resolve));
        child.kill('SIGTERM');
        await Promise.race([ended, wait(1500)]);
        if (child.exitCode === null && child.signalCode === null) { child.kill('SIGKILL'); await ended; }
    }
    compositor?.kill();
    fs.rmSync(root, {recursive:true,force:true});
    saveReport();
    console.log('Artifacts: ' + output);
    process.exitCode = Number(!!report.fatal || report.cases.some(test => test.outcome !== 'pass'));
});
