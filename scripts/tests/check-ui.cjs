// Описание: Пользовательские сценарии в настоящем Linux WebKit, на отдельной базе.
// Node нужен только разработчику. В установленное приложение мост и стенд не входят.
// dx build --desktop -p xopilot --features dev-test
// node scripts/tests/check-ui.cjs
// Без Niri: GDK_BACKEND=x11 XOPILOT_UI_X11=1 xvfb-run -a node scripts/tests/check-ui.cjs
const fs = require('node:fs');
const path = require('node:path');
const net = require('node:net');
const http = require('node:http');
const assert = require('node:assert/strict');
const replySeries = require('./ui/reply_series.cjs');
const {spawn, execFileSync} = require('node:child_process');
const repository = path.resolve(__dirname, '../..');
const root = fs.mkdtempSync('/tmp/xopilot-ui-check-');
// В /tmp часто tmpfs: настоящие веса держим на диске, не занимая гигабайты RAM.
const modelDirectory=process.env.XOPILOT_TEST_MODEL?path.join(repository,'target/ui-models',path.basename(root)):path.join(root,'data/models');
fs.chmodSync(root, 0o700);
const socket = path.join(root, 'ui.sock');
const binary = process.env.XOPILOT_APP_BINARY || path.join(repository, 'target/dx/xopilot/debug/linux/app/xopilot');
const x11 = process.env.XOPILOT_UI_X11 === '1';
const xdotool = (...args) => execFileSync('xdotool', args.map(String), {encoding:'utf8', timeout:5000}).trim();
const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
let child, windowId;
const results = [];
const requests = [];
let agentRequests = 0;

async function evaluate(script) {
    return new Promise((resolve, reject) => {
        const connection = net.createConnection(socket);
        let buffer = '';
        connection.on('connect', () => connection.write(JSON.stringify(script) + '\n'));
        connection.on('error', reject);
        connection.on('data', chunk => {
            buffer += chunk;
            if (!buffer.includes('\n')) return;
            connection.end();
            const response = JSON.parse(buffer.split('\n')[0]);
            if (response.error || response.value?.__ui_error) reject(Error(response.error || response.value.__ui_error));
            else resolve(response.value);
        });
        connection.setTimeout(10000, () => { connection.destroy(); reject(Error(`Нет ответа WebKit: ${script.trim().slice(0, 180)}`)); });
    });
}
async function until(script, message, timeout = 7000) {
    const start = Date.now();
    while (Date.now() - start < timeout) {
        if (await evaluate(script)) return;
        await wait(80);
    }
    throw Error(message);
}
async function click(label) {
    const script=`
        const scope = [...document.querySelectorAll('.floating-menu')].pop() || [...document.querySelectorAll('[aria-modal="true"]')].pop() || document;
        const candidates = [...scope.querySelectorAll('button')].filter(x => !x.closest('[inert]') && !x.disabled && x.getClientRects().length && getComputedStyle(x).visibility !== 'hidden');
        const label = ${JSON.stringify(label)};
        const button = candidates.find(x => x.title === label || x.getAttribute('aria-label') === label)
            || candidates.find(x => x.innerText.trim() === label) || candidates.find(x => x.innerText.includes(label));
        if (!button) throw Error('Не найдена кнопка: ' + label);
        button.scrollIntoView({block:'nearest'});
        const rect = button.getBoundingClientRect(), hit = document.elementFromPoint(rect.x + rect.width/2, rect.y + rect.height/2);
        if (!hit || !button.contains(hit)) throw Error('Кнопка перекрыта: ' + label);
        // Событие идёт отдельным оборотом, после ответа диагностического eval.
        setTimeout(() => button.click(), 0); return true;
    `;
    for(let attempt=0;;attempt++){
        try{await evaluate(script);break;}
        catch(error){if(attempt>=20||!(/Не найдена кнопка|Кнопка перекрыта/.test(error.message)))throw error;await wait(100);}
    }
    await wait(170);
}
async function input(selector, value) {
    await evaluate(`
        const field = document.querySelector(${JSON.stringify(selector)});
        if (!field) throw Error('Не найдено поле: ' + ${JSON.stringify(selector)});
        field.value = ${JSON.stringify(value)};
        setTimeout(() => field.dispatchEvent(new Event(field.tagName === 'SELECT' ? 'change' : 'input', {bubbles:true})), 0);
        return true;
    `);
    await wait(100);
}
async function check(name, script) {
    assert(await evaluate(script), name);
    results.push(name);
    console.log('✓ ' + name);
}
const close = () => click('Закрыть окно');
// Снимки снимаются только с окна запущенного стенда.
function screenshot(name, dir = root) {
    if (!windowId) return;
    const file = path.join(dir, name + '.png');
    if (x11) execFileSync('import', ['-window', String(windowId), file], {timeout:5000});
    else execFileSync('niri', ['msg','action','screenshot-window','--id',String(windowId),'--path',file]);
}
function preview(name) {
    if (process.env.XOPILOT_SAVE_PREVIEWS === '1') screenshot(name, path.join(repository,'previews'));
}
const menu = () => click('Действия чата');
async function openModelCatalog() {
    await click('Выбор модели'); await click('Каталог моделей');
}
async function connectApi(url, {key = '', manual = null} = {}) {
    await input('.api-settings input[type=url]', url);
    if (key) await input('.api-key-wrap input', key);
    await click('Подключить провайдера');
    if (manual) {
        await until("return !!document.querySelector('.api-settings input[placeholder=\"Идентификатор модели\"]');", 'Ручной режим не появился для API без каталога');
        await input('.api-settings input[placeholder="Идентификатор модели"]', manual);
        await click('Добавить модель');
    }
    await until("return document.querySelector('.api-settings [role=status]')?.textContent.includes('Провайдер подключён');", 'Провайдер не подключился');
}
async function selectCatalogModel(model) {
    await close();
    await input('#model-search', model);
    await click('Выбрать');
    await until("return document.querySelector('.model-api-card .button.primary')?.textContent==='Выбрана';", 'Модель не выбрана из каталога');
    await close();
}
const catalogLoads = new Map();
async function checkChatControls() {
    await click('Поиск в чате');
    await check('Поиск доступен напрямую и сразу получает фокус', "return document.activeElement?.id==='chat-search-input';");
    await evaluate("setTimeout(()=>document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true})),0);return true;");
    await until("return document.activeElement?.id==='chat-search-toggle';", 'Escape не вернул фокус кнопке поиска');
    await check('В шапке только поиск и действия, удаление открывается из меню', "return document.querySelectorAll('.chat-header-actions button').length===2 && !document.querySelector('.chat-menu-delete');");
    await menu(); await click('Удалить чат');
    await check('Удаление чата требует отдельного подтверждения', "return document.querySelector('[role=alertdialog]')?.getAttribute('aria-label')==='Удалить чат?';");
    await click('Отмена');
    await until("return !document.querySelector('[role=alertdialog]') && document.activeElement?.id==='chat-tools-toggle';", 'Фокус не вернулся после отмены удаления', 1200);
    await check('После отмены удаления фокус возвращается к действиям чата', "return document.activeElement?.id==='chat-tools-toggle' && !!document.querySelector('.message');");
}
let width = 1000;
function resize(next, height = 767) {
    width = next;
    if (!windowId) return;
    if (x11) return xdotool('windowsize', windowId, width, height);
    execFileSync('niri', ['msg', 'action', 'set-window-width', '--id', String(windowId), String(next)]);
}
async function start() {
    const log = fs.openSync(path.join(root, 'app.log'), 'a');
    child = spawn(binary, [], {cwd: repository, env: {...process.env, XOPILOT_DATA_DIR:path.join(root, 'data'), XOPILOT_MODELS_DIR:modelDirectory, XOPILOT_UI_SOCKET:socket, GSETTINGS_BACKEND:'memory'}, stdio:['ignore', log, log]});
    fs.closeSync(log);
    for (let i=0;i<100 && !fs.existsSync(socket);i++) await wait(50);
    // Файл Unix socket появляется чуть раньше listen; под нагрузкой это заметная гонка.
    for(let attempt=0;;attempt++){
        try{await evaluate('return document.readyState;');break;}
        catch(error){if(attempt>=100||child.exitCode!==null||child.signalCode!==null||!['ENOENT','ECONNREFUSED'].includes(error.code))throw error;await wait(50);}
    }
    await until("return !!document.querySelector('.app[data-ready=true] #chat-prompt');", 'История не открылась');
    if (x11) {
        const id = xdotool('search', '--onlyvisible', '--pid', child.pid).split('\n')[0];
        assert(/^\d+$/.test(id) && Number(xdotool('getwindowpid', id)) === child.pid, 'Нет окна тестового приложения X11');
        windowId = id;
        // Без оконного менеджера WebKit меняет activeElement, но не отправляет blur.
        xdotool('windowfocus', windowId);
        resize(width);
        await until(`return document.hasFocus() && innerWidth === ${width};`, 'Окно X11 не получило фокус или заданную ширину');
    } else if (process.env.NIRI_SOCKET) {
        const windows = JSON.parse(execFileSync('niri', ['msg', '--json', 'windows']));
        windowId = windows.find(w => w.pid === child.pid)?.id;
        assert(windowId, 'Нет окна тестового приложения');
        execFileSync('niri', ['msg', 'action', 'move-window-to-floating', '--id', String(windowId)]);
        resize(width);
        execFileSync('niri', ['msg', 'action', 'set-window-height', '--id', String(windowId), '767']);
        await wait(350);
    }
}
async function stop() {
    if (child && child.exitCode === null && child.signalCode === null) {
        const ended = new Promise(resolve => child.once('exit', resolve));
        child.kill('SIGTERM');
        await Promise.race([ended, wait(2000)]);
        if (child.exitCode === null && child.signalCode === null) child.kill('SIGKILL');
    }
    if (fs.existsSync(socket)) fs.unlinkSync(socket);
}
const server = http.createServer(async (request, response) => {
    let body = '';
    for await (const chunk of request) body += chunk;
    const pathname = new URL(request.url || '/', 'http://127.0.0.1').pathname;
    // Каталог моделей и llama.cpp /props запрашиваются без тела и не входят в историю чата.
    if (request.method === 'GET') {
        if (pathname.endsWith('/models') && !pathname.startsWith('/manual/')) {
            const loads = (catalogLoads.get(pathname) || 0) + 1;
            catalogLoads.set(pathname, loads);
            let models = [{id:'interface-test', context_length:process.env.XOPILOT_CHAT_CONTROLS_ONLY ? 8192 : 1000000}];
            if (pathname === '/alpha/v1/models') models = [{id:'alpha-model-id', name:'Alpha API'}];
            if (pathname === '/beta/v1/models') {
                models = [{id:'beta-model-id', name:'Beta API'}];
                if (loads > 1) models.push(...Array.from({length: 320}, (_, i) => ({id:`extra-${i}`, name:`Extra ${String(i).padStart(3, '0')}`})));
            }
            response.writeHead(200, {'Content-Type':'application/json'});
            response.end(JSON.stringify({data:models}));
        } else {
            response.writeHead(404, {'Content-Type':'application/json'});
            response.end('{"error":"not found"}');
        }
        return;
    }
    if (!body) {
        response.writeHead(400, {'Content-Type':'application/json'});
        response.end('{"error":"empty request"}');
        return;
    }
    requests.push(JSON.parse(body));
    const message=JSON.parse(body);
    const system=message.messages[0]?.content || '';
    const jsonReply=content=>{response.writeHead(200,{'Content-Type':'application/json'});response.end(JSON.stringify({choices:[{message:{content}}]}));};
    const latest = String(message.messages.filter(item => item.role === 'user').at(-1)?.content || '');
    if (process.env.XOPILOT_CANCEL_ONLY) {
        response.writeHead(200, {'Content-Type':'text/event-stream'});
        response.write('data: {"choices":[{"delta":{"content":"Начало"}}]}\n\n');
        return;
    }
    if (process.env.XOPILOT_DESKTOP_FEATURES_ONLY && system.includes('Propose one read-only action')) {
        if (latest === 'PC запоздалый вызов') await wait(1800);
        if (!response.destroyed) jsonReply(JSON.stringify(latest === 'PC запрещённое действие' ? {command:'delete'} : {command:'list'}));
        return;
    }
    if (process.env.XOPILOT_DESKTOP_FEATURES_ONLY && latest === 'Desktop PNG и медиа') {
        const png = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVQI12N49uwXAAV8AselqwRtAAAAAElFTkSuQmCC';
        response.writeHead(200, {'Content-Type':'application/json'});
        response.end(JSON.stringify({choices:[{message:{content:'[Медиа](https://media.example.invalid/fixture.wav) · [YouTube](https://www.youtube.com/watch?v=fixture)',images:[{type:'image_url',image_url:{url:`data:image/png;base64,${png}`}}]}}]}));
        return;
    }
    if (latest.startsWith('Проверка кода\n\n```rhai')) {
        response.writeHead(200, {'Content-Type':'application/json'});
        response.end(JSON.stringify({choices:[{message:{content:'Код проверен.'}}],usage:{prompt_tokens:128,completion_tokens:9},context_length:8192,timings:{predicted_per_second:12.5}}));
        return;
    }
    if (process.env.XOPILOT_CACHE_UI_ONLY && system.includes('Xopilot tool protocol')) {
        const content = JSON.stringify({final: agentRequests++ === 0 ? 'Добрый день!' : 'Я Xopilot.'});
        response.writeHead(200, {'Content-Type':'application/json'});
        response.end(JSON.stringify({choices:[{message:{content}}],usage:{prompt_tokens:4096,completion_tokens:10,prompt_tokens_details:{cached_tokens:agentRequests===2 ? 3072 : 0}}}));
        return;
    }
    if (process.env.XOPILOT_CANVAS_STREAM_ONLY && system.includes('Xopilot tool protocol') && message.messages.some(m=>m.content==='Добавь титры')) {
        const id = latest.match(/"id":"([^"]+)"/)?.[1];
        const action = latest.includes('Результат update_canvas') ? {final:'Титры добавлены'}
            : latest.includes('Результат read_canvas') ? {tool:'update_canvas',arguments:{id,content:'Начало статьи — Титры'}}
            : latest.includes('Результат list_canvases') ? {tool:'update_canvas',arguments:{id,content:'Запись без чтения'}}
            : {tool:'list_canvases',arguments:{}};
        jsonReply(JSON.stringify(action));
        return;
    }
    if (process.env.XOPILOT_CANVAS_STREAM_ONLY && system.includes('Xopilot Canvas composition')) {
        if (agentRequests++ > 0) {
            jsonReply(JSON.stringify({final:'Документ готов'}));
            return;
        }
        response.writeHead(200, {'Content-Type':'text/event-stream'});
        const send = content => response.write('data: '+JSON.stringify({choices:[{delta:{content}}]})+'\n\n');
        const markdown = process.env.XOPILOT_MARKDOWN_ARTICLE;
        send(markdown ? '# Видео\nНачало' : '{"tool":"create_canvas","arguments":{"kind":"text","title":"Статья","content":"Начало');
        await wait(1500);
        send(' статьи');
        await wait(1500);
        if (!markdown) send('"}}');
        response.end('data: [DONE]\n\n');
        return;
    }
    if (process.env.XOPILOT_REQUEST_UI_ONLY && message.messages[0]?.content?.includes('Xopilot tool protocol')) {
        const toolRan = message.messages.some(item => item.role === 'tool');
        const reply = toolRan || agentRequests++ > 0
            ? { final: 'Документ готов' }
            : { tool: 'create_canvas', arguments: { kind: 'code', title: 'Rhai UI', content: 'print(7);' } };
        jsonReply(JSON.stringify(reply));
        return;
    }
    if (latest === 'Проверка редактируемого кода') { jsonReply('Пример:\n\n```rhai\nprint(7);\n```\n\n```python\nprint(1)\n```'); return; }
    if (process.env.XOPILOT_COMPOSER_STATUS_ONLY && system.includes('дополнительные реплики ИИ в мессенджере')) {
        response.writeHead(200, {'Content-Type': 'application/json'});
        response.end(JSON.stringify({choices: [{message: {content: '{"replies":[]}'}}], usage: {prompt_tokens: 40, completion_tokens: 5}}));
        return;
    }
    if (latest.startsWith('Исправь блок кода Xopilot №')) { jsonReply('Предлагаю:\n\n```rhai\nprint(99);\n```'); return; }
    if(await replySeries.mock(system,message.messages,jsonReply,response))return;
    if((process.env.XOPILOT_ADAPTIVE_AGENT_ONLY || latest.includes('Задача нового режима')) && system.includes('You coordinate task assessment')) {
        await wait(450);
        jsonReply(JSON.stringify({specialists:[
            {role:'Архитектор',task:'Проверить документы',depends_on:[]},
            {role:'Аналитик',task:'Сверить список документов',depends_on:[0]},
        ],verification_rounds:0}));
        return;
    }
    if(system.includes('Give a short public work plan')){await wait(120);jsonReply('Проверю данные, составлю план и сверю результат.');return;}
    if(system.includes('research specialist')){
        const read=message.messages.some(m=>m.role==='assistant'&&String(m.content).includes('list_canvases'));
        jsonReply(JSON.stringify(read?{final:'Проверенный список документов прочитан'}:{tool:'list_canvases',arguments:{}}));return;
    }
    // Координатор запускается явным вызовом из основного цикла, а не на каждую реплику.
    if (latest === 'Задача нового режима: проверь документы' && system.includes('Xopilot tool protocol')) {
        jsonReply(JSON.stringify({tool:'delegate_specialists',arguments:{}}));
        return;
    }
    if(String(message.messages.filter(m=>m.role==='user').at(-1)?.content).includes('Задача нового режима')){jsonReply(JSON.stringify({final:'Ответ расширенного режима'}));return;}
    if (process.env.XOPILOT_COMPOSER_STATUS_ONLY && latest === 'Проверка этапов ответа') {
        response.writeHead(200, {'Content-Type':'text/event-stream'});
        await wait(600);
        if (response.destroyed) return;
        response.write('data: ' + JSON.stringify({choices:[{delta:{content:'{"final":"Начало ответа.'}}]}) + '\n\n');
        await wait(1800);
        if (!response.destroyed) response.end('data: '+JSON.stringify({choices:[{delta:{content:' **Markdown** и окончание ответа."}'}}],usage:{prompt_tokens:120,completion_tokens:30}})+'\n\ndata: [DONE]\n\n');
        return;
    }
    if (latest === 'Проверка отмены SSE' || latest === 'Проверка обрыва SSE') {
        response.writeHead(200, {'Content-Type':'text/event-stream'});
        response.write('data: '+JSON.stringify({choices:[{delta:{content:'Первый фрагмент SSE'}}]})+'\n\n');
        if (latest === 'Проверка обрыва SSE') {
            await wait(950);
            if (!response.destroyed) response.end();
        }
        return;
    }
    const isPlainUiStream = ['Вопрос UI-проверки', 'Следующий запрос из очереди', 'Ответ для отмены',
        'Одиночный потоковый ответ', 'Исходный запрос для уточнения', 'Уточнение пользователя'].includes(latest);
    if(message.messages[0]?.content?.includes('Xopilot tool protocol') && !isPlainUiStream){
        const turn=agentRequests++,step=turn%3,run=Math.floor(turn/3);
        const answer=step===0?{tool:'read_project_file',arguments:{path:'example.txt'}}:
            step===1?{tool:'write_project_file',arguments:{path:'example.txt',content:run===0?'Изменено агентом':'Эта правка отклонена'}}:
                {final:run===0?'Файл изменён агентом':'Действие отклонено'};
        await wait(450);
        response.writeHead(200,{'Content-Type':'application/json'});
        response.end(JSON.stringify({choices:[{message:{content:JSON.stringify(answer)}}]}));return;
    }
    response.writeHead(200, {'Content-Type':'text/event-stream'});
    response.write('data: ' + JSON.stringify({choices:[{delta:{content:JSON.stringify(message.messages).includes('Уточнение пользователя')?'Уточнение учтено.\n\n':'Потоковый ответ.\n\n'}}]}) + '\n\n');
    await wait(1800);
    if (!response.destroyed) response.end('data: '+JSON.stringify({choices:[{delta:{content:'**Markdown** и окончание ответа.'}}]})+'\n\ndata: [DONE]\n\n');
});

// При остановке стенда закрываем только запущенное им окно, не оставляя тестовый процесс.
process.once('SIGTERM',()=>{void stop().finally(()=>{server.close();process.exit(143);});});
process.once('SIGINT',()=>{void stop().finally(()=>{server.close();process.exit(130);});});

(async () => {
    await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
    await start();
    const ctx = {
        repository, getAppPid: () => child.pid,
        root, server, requests, results, catalogLoads, getWindowId: () => windowId, modelDirectory,
        evaluate, until, click, input, check, close, screenshot, preview, menu,
        openModelCatalog, connectApi, selectCatalogModel, checkChatControls,
        start, stop, resize, wait,
    };
    for (const suite of [
        './ui/only_workspace_panels.cjs',
        './ui/only_media_live.cjs',
        './ui/only_canvas_nav.cjs',
        './ui/only_snippets_catalog.cjs',
        './ui/only_settings_agent.cjs',
        './ui/only_chat.cjs',
    ]) {
        if (await require(suite)(ctx)) return;
    }
    await input('#chat-prompt', 'Черновик первого чата');
    await click('Открыть меню');
    await until("return !document.querySelector('.drawer-layer').inert && document.activeElement.classList.contains('drawer');", 'Выдвижное меню не получило фокус');
    await check('Выдвижное меню принимает клики и получает фокус', "return !document.querySelector('.drawer-layer').inert && document.activeElement.classList.contains('drawer');");
    await check('Затемнение меню сохраняет доступное имя без всплывающей подсказки', "const scrim=document.querySelector('.drawer-scrim');return scrim.getAttribute('aria-label')==='Закрыть меню'&&!scrim.hasAttribute('title');");
    await click('Настройки');
    await check('Диалог и затемнение учитывают системную настройку движения', `
        const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches;
        const dialog = getComputedStyle(document.querySelector('.dialog'));
        const scrim = getComputedStyle(document.querySelector('.modal-backdrop'), '::before');
        return dialog.animationName === (reduced ? 'none' : 'surface-enter')
            && scrim.animationName === (reduced ? 'none' : 'fade-in') && scrim.pointerEvents === 'none';
    `);
    await click('Подключить API');
    await check('Подключение API доступно с главной страницы настроек', "return document.querySelector('#dialog-title').textContent==='Подключение API';");
    await click('Назад к настройкам');
    for (const section of ['Профиль и аккаунт', 'Персонализация', 'Модели', 'История', 'Обновления', 'О приложении']) {
        await click(section);
        await check('Все окна настроек сохраняют общий размер: '+section, "const r=document.querySelector('.dialog').getBoundingClientRect();window.__settingsSize??={width:r.width,height:r.height};return Math.abs(r.width-window.__settingsSize.width)<1&&Math.abs(r.height-window.__settingsSize.height)<1;");
        await check('Открывается раздел: ' + section, `return document.querySelector('#dialog-title').textContent === ${JSON.stringify(section)};`);
        if (section === 'Профиль и аккаунт') {
            await click('Изменить имя');
            await input('input.profile-name-input', 'Имя UI-проверки');
            await evaluate("setTimeout(()=>{const active=document.activeElement;document.querySelector('.dialog-account')?.focus({preventScroll:true});if(document.activeElement===active&&active?.blur)active.blur();},0);return true;");
            await until("return document.querySelector('.profile-name span:first-child')?.textContent==='Имя UI-проверки';", 'Ник не сохранился при выходе из поля');
        }
        if (section === 'Модели') {
            await check('Скачивание расположено справа внутри карточки модели', "return [...document.querySelectorAll('.model-card')].every(card=>{const row=card.getBoundingClientRect(),button=card.querySelector('button').getBoundingClientRect();return button.right<=row.right&&button.left>row.left+row.width/2&&button.top>=row.top&&button.bottom<=row.bottom;});");
        }
        if (section === 'Персонализация') {
            await click('Тема оформления');
            await check('Тематический список помещается в окно и отмечает выбранную тему', "const menu=document.querySelector('[role=listbox]'),r=menu.getBoundingClientRect();return r.left>=0&&r.right<=innerWidth&&r.bottom<=innerHeight&&!!menu.querySelector('[aria-selected=true]')&&!document.querySelector('select[aria-label=\"Тема оформления\"]');");
            await click('Аква · тёмная');
            await click('Тема оформления');
            screenshot('desktop-themed-select');
            await click('Аква · тёмная');
            await check('Тема применяется в открытом окне', "return document.querySelector('.app').dataset.theme === 'dark';");
            await click('Тема оформления'); await click('Аква · светлая');
            await click('Память обо мне');
            await input('.dialog textarea', 'Инструкции UI-проверки');
            await click('Сохранить инструкции'); await close();
            await check('Память возвращает в персонализацию', "return document.querySelector('#dialog-title').textContent === 'Персонализация';");
        }
        screenshot('desktop-section-'+['Профиль и аккаунт','Персонализация','Модели','История','Обновления','О приложении'].indexOf(section));
        if(section==='Модели')preview('dioxus-models');
        await click('Назад к настройкам');
    }
    // Проверяем независимость реальных scrollTop, а не только наличие нового заголовка.
    await evaluate("const b=document.querySelector('.dialog-body');b.scrollTop=b.scrollHeight;return true;");
    await wait(100);
    const settingsScroll = await evaluate("return document.querySelector('.dialog-body').scrollTop;");
    await click('О приложении');
    await check('О приложении не наследует прокрутку настроек', "return document.querySelector('.dialog-body').scrollTop===0;");
    await evaluate("const b=document.querySelector('.dialog-body');b.scrollTop=b.scrollHeight;return true;");
    await wait(100);
    await click('Назад к настройкам');
    await check('Возврат сохраняет собственную прокрутку настроек', `return Math.abs(document.querySelector('.dialog-body').scrollTop-${settingsScroll})<1;`);
    await close();
    await check('Настройки сохраняют черновик чата', "return document.querySelector('#chat-prompt').value === 'Черновик первого чата';");
    const project = path.join(root, 'project');
    fs.mkdirSync(project);
    fs.writeFileSync(path.join(project, 'example.txt'), 'Первоначальный текст');
    await click('Открыть меню'); await click('Рабочие пространства'); await click('Все проекты'); await click('Новое пространство');
    await input('.workspaces-form input[required]', 'Проект UI-проверки');
    await input('.dialog textarea', 'Инструкции тестового проекта');
    await input('.dialog input[placeholder="/home/user/project"]', project);
    await close(); await click('Остаться'); await click('Создать пространство');
    await click('Чаты');
    await click('Привязать текущий чат');
    await check('Привязка проекта обновляет заголовок чата', "return document.querySelector('.header-title').innerText.includes('Проект UI-проверки');");
    await click('Новый чат в проекте');
    await check('Новый чат сразу получает контекст проекта и чистый черновик', "return !document.querySelector('.dialog') && document.querySelector('.header-title').innerText.includes('Проект UI-проверки') && document.querySelector('#chat-prompt').value==='';");
    await click('Открыть меню'); await click('Рабочие пространства'); await click('Все проекты'); await click('Проект UI-проверки');
    await click('Чаты');
    await evaluate("setTimeout(()=>document.querySelector('.workspaces-chat[aria-current=false]').click(),0);return true;");
    await until("return document.querySelector('#chat-prompt').value==='Черновик первого чата';", 'Старый черновик проекта не восстановлен');
    await click('Открыть меню'); await click('Рабочие пространства'); await click('Все проекты'); await click('Проект UI-проверки');
    await click('Файлы');
    await click('Открыть файлы'); await click('Список файлов');
    await check('Список показывает файлы выбранного проекта', "return document.querySelector('.dialog pre').innerText.includes('example.txt');");
    await input('.dialog input[placeholder="src/main.rs"]', 'example.txt'); await click('Открыть файл');
    await input('textarea[aria-label="Редактор файла"]', 'Правка через интерфейс'); await click('Сохранить файл');
    assert.equal(fs.readFileSync(path.join(project, 'example.txt'), 'utf8'), 'Правка через интерфейс');
    await input('textarea[aria-label="Редактор файла"]', 'Правка с конфликтом');
    fs.writeFileSync(path.join(project, 'example.txt'), 'Внешняя правка');
    await click('Сохранить файл');
    await check('Конфликт файла показан пользователю', "return !!document.querySelector('.snackbar.error');");
    await check('Вне чата уведомление находится снизу справа, вне диалога', "const item=document.querySelector('.activity-corner .snackbar.error'),r=item?.getBoundingClientRect();return !!r&&!item.closest('.dialog')&&r.bottom>innerHeight-100&&r.bottom<=innerHeight&&r.right<=innerWidth&&r.left>innerWidth/2;");
    assert.equal(fs.readFileSync(path.join(project, 'example.txt'), 'utf8'), 'Внешняя правка');
    await evaluate("setTimeout(()=>document.querySelector('.snackbar button').click(),0);return true;");
    await click('Закрыть редактор'); await click('Отбросить');
    await click('Удалить пространство'); await click('Подтвердить удаление пространства');
    await check('Удаление пространства сохраняет чат и снимает привязку', "return document.querySelector('.header-title').innerText.includes('Все чаты') && !document.querySelector('.dialog').innerText.includes('Удалить пространство');");
    assert(fs.existsSync(path.join(project, 'example.txt')));
    await close();
    await require('./ui/canvas_templates.cjs')({ menu, click, input, close, check, until, evaluate, wait, preview });
    await require('./ui/chat_stream.cjs')({
        root, server, requests, menu, click, input, close, check, until, wait,
        openModelCatalog, connectApi, selectCatalogModel, checkChatControls, start, stop, preview,
    });
    await require('./ui/mobile_layout.cjs')({ windowId, resize, wait, click, input, close, check, until, evaluate, menu, screenshot, preview });
    await require('./check-ui-features.cjs')({root,evaluate,wait,click,input,close,check,until,resize,requests,modelDirectory,screenshot});
    // Общие с APK сценарии выполняются тем же модулем, без второй реализации проверок.
    await close().catch(()=>{});
    await require('./ui/offline.cjs')(require('./ui/client.cjs')(evaluate,results));
    if(!process.env.XOPILOT_TEST_MODEL) {
        await require('./ui/agent_modes.cjs')({evaluate,wait,click,input,check,until,screenshot});
        await click('Открыть меню'); await click('Чаты'); await click('Новый чат');
        await replySeries.run({evaluate,wait,click,input,check,until,start,stop,requests});
    }
    fs.writeFileSync(path.join(root, 'result.json'), JSON.stringify({checks:results, httpRequests:requests.length, viewportWidths:windowId?[1000,390]:[1060], platform:'Linux WebKitGTK; Android device not tested'}, null, 2));
    console.log(`${results.length} проверок пройдено. Артефакты: ${root}`);
})().catch(async error => {
    console.error(error);
    try {
        const state = await evaluate("return {focus:document.activeElement?.outerHTML.slice(0,500),error:document.querySelector('.snackbar')?.innerText,drawer:document.querySelector('.drawer-layer')?.outerHTML.slice(0,500),dialog:document.querySelector('.dialog')?.innerText,confirmation:document.querySelector('[role=alertdialog]')?.innerText,messages:[...document.querySelectorAll('.message')].map(x=>({cls:x.className,text:x.innerText.slice(0,200)})),promptValue:document.querySelector('#chat-prompt')?.value};");
        state.requests = requests.map(r => ({model: r.model, stream: r.stream, sys: String(r.messages?.[0]?.content || '').slice(0, 120), last: String(r.messages?.at(-1)?.content || '').slice(0, 120)}));
        fs.writeFileSync(path.join(root, 'failure.json'), JSON.stringify(state, null, 2));
    } catch (_) {}
    console.error('Артефакты: ' + root);
    process.exitCode=1;
}).finally(async () => {await stop(); server.close();});
