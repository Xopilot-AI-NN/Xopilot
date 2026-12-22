// Описание: Пользовательские сценарии в настоящем Linux WebKit, на отдельной базе.
// Node нужен только разработчику. В установленное приложение мост и стенд не входят.
// dx build --desktop -p xopilot --features dev-test
// node scripts/check-ui.cjs
const fs = require('node:fs');
const path = require('node:path');
const net = require('node:net');
const http = require('node:http');
const assert = require('node:assert/strict');
const replySeries = require('./ui/reply_series.cjs');
const {spawn, execFileSync} = require('node:child_process');
const repository = path.resolve(__dirname, '../../..');
const root = fs.mkdtempSync('/tmp/xopilot-ui-check-');
// В /tmp часто tmpfs: настоящие веса держим на диске, не занимая гигабайты RAM.
const modelDirectory=process.env.XOPILOT_TEST_MODEL?path.join(repository,'target/ui-models',path.basename(root)):path.join(root,'data/models');
fs.chmodSync(root, 0o700);
const socket = path.join(root, 'ui.sock');
const binary = process.env.XOPILOT_APP_BINARY || path.join(repository, 'target/dx/xopilot/debug/linux/app/xopilot');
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
const screenshot = name => {if(windowId)execFileSync('niri',['msg','action','screenshot-window','--id',String(windowId),'--path',path.join(root,name+'.png')]);};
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
    await check('После отмены удаления фокус возвращается к действиям чата', "return document.activeElement?.id==='chat-tools-toggle' && !!document.querySelector('.message');");
}
let width = 1000;
function resize(next) {
    width = next;
    if (!windowId) return;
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
    if (process.env.NIRI_SOCKET) {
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
    if(String(message.messages.filter(m=>m.role==='user').at(-1)?.content).includes('Задача нового режима')){jsonReply(JSON.stringify({final:'Ответ расширенного режима'}));return;}
    if (process.env.XOPILOT_COMPOSER_STATUS_ONLY && latest === 'Проверка этапов ответа') {
        response.writeHead(200, {'Content-Type':'text/event-stream'});
        await wait(300);
        if (response.destroyed) return;
        response.write('data: ' + JSON.stringify({choices:[{delta:{content:'{"final":"Начало ответа.'}}]}) + '\n\n');
        await wait(1800);
        if (!response.destroyed) response.end('data: '+JSON.stringify({choices:[{delta:{content:' **Markdown** и окончание ответа."}'}}],usage:{prompt_tokens:120,completion_tokens:30}})+'\n\ndata: [DONE]\n\n');
        return;
    }
    if(message.messages[0]?.content?.includes('Xopilot tool protocol')){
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
    if (process.env.XOPILOT_AVATAR_UI_ONLY) {
        for (let i=0; i<6; i++) {
            await click('Live — голосовой разговор');
            await until("return !!document.querySelector('.live-avatar[data-ready=true]');", 'Модель не открылась').catch(async error=>{
                console.error(await evaluate("return [typeof window.xopilotAvatar, document.querySelector('.live-avatar output')?.textContent, !!document.createElement('canvas').getContext('webgl2')];"));
                throw error;
            });
            await check('Размер и положение Live', `
                const rect=document.querySelector('.live-panel').getBoundingClientRect();
                const canvas=document.querySelector('.live-avatar canvas');
                return canvas.width>0 && canvas.height>0 && rect.right<=innerWidth &&
                    (innerWidth<980 || innerHeight<580 || rect.left>=document.querySelector('.main').getBoundingClientRect().right);
            `);
            if (i===0) {
                await check('Проводник WebKit получает выбор VRM без подмены файла', `
                    const input=document.querySelector('.live-avatar input');
                    let intercepted=false;
                    const intercept=()=>{intercepted=true;};
                    window.addEventListener('click',intercept);
                    input.addEventListener('click',event=>event.preventDefault(),{once:true});
                    input.click();
                    window.removeEventListener('click',intercept);
                    return !intercepted;
                `);
                const {cat}=await import('../tools/live-avatar/cat.mjs');
                const model=await cat();
                await evaluate(`
                    const input=document.querySelector('.live-avatar input');
                    const files=new DataTransfer();
                    files.items.add(new File([Uint8Array.from(atob('${model}'), c=>c.charCodeAt(0))],'local.vrm'));
                    input.files=files.files;
                    input.dispatchEvent(new Event('change'));
                    return true;
                `);
                await until("return document.querySelector('.live-avatar')?.dataset.model==='custom';",'Локальная VRM не загружена');
                const runner=fs.readFileSync(path.join(repository,'App/services/agents/agent/runner.rs'),'utf8');
                const gestures=runner.match(/const GESTURES:[^=]+= &\[([^\]]+)\]/)[1].match(/[a-z_]+/g);
                assert.ok(gestures.includes('wave'));
                for(const name of gestures) {
                    assert.ok(await evaluate(`
                        const host=document.querySelector('.live-avatar');
                        host.dispatchEvent(new CustomEvent('live-gesture',{detail:${JSON.stringify(name)}}));
                        return host.dataset.gesture===${JSON.stringify(name)};
                    `),name);
                }
                await click('Рыжик');
                await until("return document.querySelector('.live-avatar')?.dataset.model==='cat';",'Не восстановлен питомец');
            }
            await evaluate("const host=document.querySelector('.live-avatar');window.lastLive=host;host.dispatchEvent(new CustomEvent('live-gesture',{detail:'nod'}));return true;");
            await check('Жест ИИ', "return window.lastLive.dataset.gesture==='nod';");
            await click('Помахать');
            await check('Взмах лапой', "return window.lastLive.dataset.gesture==='wave';");
            if (i===0 && await evaluate("return innerWidth>=980 && innerHeight>=580;")) {
                await click('Открыть Canvas рядом');
                await until("return !!document.querySelector('.dialog-canvas[role=complementary]');", 'Canvas не закрепился рядом с Live');
                await check('При открытом Canvas видны питомец и его кнопки', `
                    const stage=document.querySelector('.live-avatar');
                    const canvas=stage.querySelector('canvas').getBoundingClientRect();
                    const buttons=stage.querySelector('.live-avatar-tools').getBoundingClientRect();
                    const box=stage.getBoundingClientRect();
                    return canvas.height>=128 && buttons.top>=canvas.bottom-1 &&
                        buttons.bottom<=box.bottom && buttons.left>=box.left && buttons.right<=box.right;
                `);
                await close();
                await until("return !document.querySelector('.dialog-canvas') && !!document.querySelector('.live-avatar[data-ready=true]');", 'Питомец исчез после закрытия Canvas');
            }
            await click('Закрыть панель Live');
            await until("return !document.querySelector('.live-panel');",'Панель не закрылась');
            await check('Освобождение сцены', "const done=!window.lastLive.avatar;delete window.lastLive;return done;");
            console.log(fs.readFileSync('/proc/'+child.pid+'/status','utf8').match(/VmRSS:.*/)[0]);
        }
        return;
    }
    if (process.env.XOPILOT_WEB_TOOLS_ONLY) {
        for (let pass=0; pass<2; pass++) {
            await click('Настройки'); await click('Интеграции');
            await until("return !!document.querySelector('.web-tools select');",'Нет поисковых настроек');
            await check('MCP без ключа не влияет на поиск', "const el=document.querySelector('.web-tools select');return el.value==='duck' && el.options[1].disabled;");
            if (pass) {
                await check('Ручной режим поиска сохранился', "return !document.querySelector('.web-tools input[type=checkbox]').checked;");
                break;
            }
            await check('Выбор поиска подписан, переключатель доступен с клавиатуры', `
                const toggle=document.querySelector('.web-choice input');
                return document.querySelector('.search-service select').ariaLabel==='Поисковый сервис'
                    && toggle.labels.length===1 && toggle.tabIndex===0 && toggle.offsetWidth>=36;`);
            await check('Анимации учитывают системное ограничение движения', `
                const reduced=matchMedia('(prefers-reduced-motion: reduce)').matches;
                const page=getComputedStyle(document.querySelector('.integrations-list'));
                const knob=getComputedStyle(document.querySelector('.web-choice input'),'::before');
                return page.animationName===(reduced?'none':'fade-in')
                    && (reduced?parseFloat(knob.transitionDuration)===0:
                        knob.transitionProperty==='transform' && parseFloat(knob.transitionDuration)>0);`);
            await check('Интеграции помещаются на узком экране', `
                const node=document.querySelector('.integrations-list'),width=node.style.width;
                try {
                    return [260, 285, 360, 480].every(w=>{
                        node.style.width=w+'px';
                        return [...node.querySelectorAll('.web-tools,.web-choice,.search-service')].every(x=>x.scrollWidth<=x.clientWidth+1);
                    });
                }
                finally {node.style.width=width;}`);
            await evaluate("document.querySelector('.web-tools input[type=checkbox]').click();return true;");
            await wait(500);
            await close(); await stop(); await start();
        }
        return;
    }
    if (process.env.XOPILOT_LIVE_MODEL_UI_ONLY) {
        await openModelCatalog();
        await click('Подключить API');
        const apiRoot = `http://127.0.0.1:${server.address().port}`;
        await connectApi(apiRoot + '/beta/v1', {key:'fixture-beta'});
        await click('Новое подключение');
        await connectApi(apiRoot + '/alpha/v1', {key:'fixture-alpha'});
        await selectCatalogModel('alpha-model-id');
        for (let pass=0; pass<2; pass++) {
            await click('Настройки');
            await click('Персонализация');
            if (!pass) {
                await click('Модель Live');
                await evaluate("const row=[...document.querySelectorAll('[role=option]')].find(el=>el.textContent.includes('beta-model-id'));setTimeout(()=>row.click(),0);return !!row;");
            }
            await until("return document.querySelector('#live-model-choice')?.textContent.includes('beta-model-id') && document.body.innerText.includes('alpha-model-id');",'Выбор моделей Live и чата не сохранён');
            if (!pass) { await close(); await wait(600); await stop(); await start(); }
        }
        await close();
        await click('Live — голосовой разговор');
        await until("return document.querySelector('#call-model-choice')?.textContent.includes('beta-model-id');",'В звонке отображается другая модель');
        await click('Модель Live');
        await click('Как в чате');
        await until("return document.querySelector('#call-model-choice')?.textContent.includes('alpha-model-id');",'Live не вернулся к модели чата');
        await click('Закрыть панель Live');
        await click('Настройки');
        await click('Персонализация');
        await until("return document.querySelector('#live-model-choice')?.textContent.includes('Как в чате');",'В настройках не виден выбор из панели звонка');
        return;
    }
    if (process.env.XOPILOT_CACHE_UI_ONLY) {
        await openModelCatalog();
        await click('Подключить API');
        await connectApi(`http://127.0.0.1:${server.address().port}/v1`);
        await selectCatalogModel('interface-test');
        for (const [question, answer] of [['Привет','Добрый день!'],['Кто ты?','Я Xopilot.']]) {
            await input('#chat-prompt', question);
            await click('Отправить сообщение');
            await until(`return document.body.innerText.includes(${JSON.stringify(answer)}) && !document.querySelector('button[title="Остановить ответ"]');`, 'Нет ответа на '+question);
        }
        const calls = requests.filter(r=>r.messages[0].content.includes('Xopilot tool protocol'));
        assert.equal(calls.length, 2);
        assert.equal(requests.filter(r=>r.messages[0].content.includes('You coordinate task assessment')).length, 0);
        const first = calls[0].messages, next = calls[1].messages;
        assert.ok(JSON.stringify(next.slice(0, first.length))===JSON.stringify(first), 'Изменилось начало истории');
        assert.equal(next.length, first.length+2);
        assert.equal(next.at(-1).content,'Кто ты?');
        await until("return document.querySelector('.chat-metric-detail')?.textContent.includes('75%');", 'Не показана доля кеша API');
        const count = await evaluate("return document.querySelector('.chat-metric-count').textContent;");
        await wait(400);
        await stop();
        await start();
        await until(`return document.body.innerText.includes('Я Xopilot.') && document.querySelector('.chat-metric-count')?.textContent===${JSON.stringify(count)};`, 'Счётчик изменился после перезапуска');
        console.log('Повторное использование префикса, отсутствие дубликатов и счётчик кеша проверены');
        return;
    }
    if (process.env.XOPILOT_CANVAS_STREAM_ONLY) {
        await openModelCatalog();
        await click('Подключить API');
        await connectApi(`http://127.0.0.1:${server.address().port}/v1`);
        await selectCatalogModel('interface-test');
        await input('#chat-prompt', 'Напиши статью в Canvas');
        await click('Отправить сообщение');
        await until("return !!document.querySelector('.action-canvas-link');", 'Нет кнопки черновика');
        await click('Открыть Canvas');
        const prefix = process.env.XOPILOT_MARKDOWN_ARTICLE ? '# Видео\n' : '';
        await until(`return document.querySelector('.canvas-live pre')?.textContent===${JSON.stringify(prefix+'Начало')};`, 'Не видно черновик');
        const counter = await evaluate("return document.querySelector('.chat-metric-count').textContent;");
        assert.match(counter, /≈.*\+ [1-9]/);
        await until(`return document.querySelector('.chat-metric-count').textContent !== ${JSON.stringify(counter)} && !!document.querySelector('.canvas-live') && !document.querySelector('.chat-approval');`, 'Токены не обновились во время генерации');
        await until(`return document.querySelector('#canvas-content')?.value===${JSON.stringify(prefix+'Начало статьи')} && !document.querySelector('button[title="Остановить ответ"]');`, 'Canvas не сохранился автоматически в чате');
        assert.equal(requests.filter(r=>r.messages[0].content.includes('дополнительные реплики ИИ в мессенджере')).length, 0);
        await close();
        await click('Открыть Canvas');
        await until(`return document.querySelector('#canvas-content')?.value===${JSON.stringify(prefix+'Начало статьи')};`, 'Документ не открылся повторно');
        await until("return !!document.querySelector('.dialog-canvas[role=complementary]');", 'Canvas не закреплён');
        await evaluate("document.querySelector('#canvas-content').dataset.testMounted='yes';return true;");
        await click('Настройки');
        await until("return !!document.querySelector('.settings-dialog') && !!document.querySelector('[inert] #canvas-content[data-test-mounted=yes]');", 'Настройки размонтировали закреплённый Canvas');
        await close();
        await until("return !!document.querySelector('#canvas-content[data-test-mounted=yes]') && !document.querySelector('[inert] #canvas-content');", 'Потерян редактор Canvas');
        await input('#chat-prompt', 'Добавь титры');
        await click('Отправить сообщение');
        await until("return document.body.innerText.includes('Титры добавлены') && document.querySelector('#canvas-content')?.value==='Начало статьи — Титры';", 'Не применена правка после чтения');
        const edits = requests.filter(r=>r.messages.some(m=>m.content==='Добавь титры') && r.messages[0].content.includes('Xopilot tool protocol'));
        assert.equal(edits.length, 4);
        assert.ok(!edits[1].messages.at(-1).content.includes('Начало статьи'));
        assert.ok(!JSON.stringify(edits[2].messages).includes('Запись без чтения'));
        assert.equal(requests.filter(r=>r.messages[0].content.includes('дополнительные реплики ИИ в мессенджере')).length, 0);
        await openModelCatalog();
        await until("return !!document.querySelector('.dialog-models');", 'Каталог недоступен при закреплённом Canvas');
        console.log('Поток Canvas, повторное открытие и выбор модели проверены');
        return;
    }
    if (process.env.XOPILOT_PINS_UI_ONLY) {
        await click('Открыть меню');
        await click('Рабочие пространства');
        await click('Новое пространство');
        await until("return !!document.querySelector('.workspaces-form input[required]');", 'Не открылась форма проекта');
        await input('.workspaces-form input[required]', 'Тест закрепления');
        await click('Создать пространство');
        await until("return !!document.querySelector('.workspaces-detail');", 'Проект не создан');
        await close();
        await click('Открыть меню');
        await click('Рабочие пространства');
        await click('Закрепить');
        await until("return !!document.querySelector('.drawer-project [aria-pressed=true]');", 'Проект не закреплён');
        await click('Тест закрепления');
        await until("return document.querySelector('.workspaces-detail h2')?.textContent==='Тест закрепления';", 'Не открыт проект');
        await click("Закрепить справа от чата");
        await wait(400);
        await stop();
        await start();
        await until("return !!document.querySelector('.dialog-dock[data-docked=true]');", "После перезапуска панель открепилась");
        await close();
        await click('Открыть меню');
        await click('Чаты');
        await evaluate("setTimeout(()=>document.querySelector('.recent-chat').dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,button:2})),0);return true;");
        await click('Закрепить');
        await until("return document.querySelector('.recent-chat strong')?.textContent.includes('★');", 'Чат не закреплён');
        await stop();
        await start();
        if (!await evaluate("return !!document.querySelector('.drawer-layer.open');")) await click('Открыть меню');
        await until("return document.querySelector('.recent-chat strong')?.textContent.includes('★');", 'Закрепление чата потеряно');
        await click('Рабочие пространства');
        await until("return !!document.querySelector('.drawer-project [aria-pressed=true]');", 'Закрепление проекта потеряно');
        await click('Открепить');
        await until("return !!document.querySelector('.drawer-project [aria-pressed=false]');", 'Проект не откреплён');
        console.log('Закрепления проверены после перезапуска');
        return;
    }
    if (process.env.XOPILOT_NAVIGATION_UI_ONLY) {
        await openModelCatalog(); await click("Подключить API");
        await connectApi(`http://127.0.0.1:${server.address().port}/v1`);
        await selectCatalogModel("interface-test");
        await click('Настройки');
        await click('Персонализация');
        await click('Язык интерфейса');
        await click('English');
        await until("return document.querySelector('#dialog-title').textContent==='Personalization';", 'Не сменился язык окна');
        await check('Язык модели не меняется вместе с интерфейсом', "return document.querySelector('#language-choice').innerText.includes('Русский') && document.querySelector('#chat-prompt').placeholder==='Write a message…';");
        await click('Close window');
        await check('Статистика отображается по-английски', "return !/[А-Яа-яЁё]/.test(document.querySelector('.chat-generation-metrics').textContent);");
        await stop();
        await start();
        await check('Язык сохранился после запуска', "return document.querySelector('.app').lang==='en';");
        await click('Settings');
        await click('Personalization');
        await click('Interface language');
        await click('Русский');
        await until("return document.querySelector('.app').lang==='ru';", 'Не восстановился русский язык');
        await close();
        await click('Открыть меню');
        await until("return document.activeElement.classList.contains('drawer');", 'Меню не получило фокус');
        await evaluate("setTimeout(()=>document.querySelector('.recent-chat').click(),0);return true;");
        await click('Удалить чат');
        await click('Отмена');
        await evaluate("setTimeout(()=>document.querySelector('.recent-chat').dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,button:2})),0);return true;");
        await click('Редактировать чат');
        await click('Отмена');
        await click('Открыть меню');
        await until("return document.activeElement.classList.contains('drawer');", 'Меню не открылось повторно');
        await evaluate("setTimeout(()=>document.querySelector('.recent-chat').click(),0);return true;");
        await click('Открыть');
        await check('Выбор чата закрывает оба меню', "return !document.querySelector('.drawer-layer.open, .floating-menu, .chat-edit-dialog');");
        return;
    }
    if (process.env.XOPILOT_REQUEST_UI_ONLY) {
        await openModelCatalog(); await click('Подключить API');
        await connectApi(`http://127.0.0.1:${server.address().port}/manual/v1`, {manual:'interface-test'});
        await selectCatalogModel('interface-test'); await openModelCatalog();
        await click('Редактировать API-модель');
        await input('.model-api-edit input:not([type])', 'updated-model');
        await click('Сохранить изменения');
        await until("return document.querySelector('.model-api-card strong')?.textContent==='updated-model'&&!document.querySelector('.model-api-edit');", 'Модель не обновилась в каталоге');
        await check('Правка API сохраняет тот же выбранный профиль', "const card=document.querySelector('.model-api-card');return document.querySelectorAll('.model-api-card').length===1 && [...card.querySelectorAll('button')].some(b=>b.disabled && b.innerText==='Выбрана');");
        await close();
        await click('Агентность');
        await check('Меню агентности группирует режимы и отмечает текущий', "return document.querySelectorAll('#agent-mode-menu .agent-mode-group').length===2 && document.querySelectorAll('#agent-mode-menu [aria-pressed=true]').length===2;");
        screenshot('agent-menu');
        await click('Адаптивный агент');
        await click('Агентность'); await click('Безопасный режим');
        await until("return document.querySelector('#agent-mode-menu [aria-label=\"Разрешения\"] button[aria-pressed=\"true\"]')?.textContent.includes('Безопасный режим');", 'Безопасный режим разрешений не включился');
        await click('Адаптивный агент');
        await input('#chat-prompt', 'Создай Canvas для проверки'); await click('Отправить сообщение');
        await until("return !!document.querySelector('.action-canvas-link') && !document.querySelector('button[title=\"Остановить ответ\"]');", 'Агент не создал Canvas');
        assert.equal(requests[0].model, 'updated-model');
        await check('Canvas доступен при свёрнутом журнале', "return !document.querySelector('.action-canvas-link').closest('.chat-work-log') && document.querySelector('.action-canvas-link').getClientRects().length > 0;");
        await click('Открыть Canvas');
        await until("const field=document.querySelector('#canvas-content');return field?.value==='print(7);' && field===document.activeElement;", 'Canvas не открылся сразу в редакторе').catch(async cause => {
            const editor = await evaluate("const field=document.querySelector('#canvas-content');return {value:field?.value, focused:document.activeElement?.outerHTML.slice(0,200), status:document.querySelector('.dialog [role=status]')?.textContent};");
            throw Error(cause.message + ' ' + JSON.stringify(editor));
        });
        await input('#canvas-content', 'print(42);');
        await click('Сохранить'); await close();
        await click('Открыть Canvas');
        await check('Прямая правка Canvas записана в тот же документ', "return document.querySelector('#canvas-content')?.value==='print(42);';");
        await close();
        await check('В ленте нет постоянных кнопок доступа к ПК и питомцу', "return !document.querySelector('.pc-session,.xopilot-pet-controls');");
        await click('Открыть меню'); await click('Рабочие пространства'); await click('Все проекты'); await click('Новое пространство');
        await input('.workspaces-form input[required]', 'Проверка проекта');
        await click('Создать пространство');
        await check('Новый чат запускается из проекта, разделы и обзор доступны рядом', "return !!document.querySelector('.workspaces-start .primary') && document.querySelector('.workspaces-sections').innerText.includes('Инструкции') && document.querySelector('.workspaces-context').innerText.includes('Обзор проекта');");
        screenshot('workspace');
        await click('Инструкции');
        await click('Добавить инструкции');
        await input('.workspaces-form textarea', 'Проверка инструкций');
        await click('Сохранить изменения');
        await check('Отредактированные инструкции видны в обзоре проекта', "return document.querySelector('.workspaces-instructions')?.textContent==='Проверка инструкций';");
        await close(); await wait(400);
        const snapshot = () => ['xopilot.db','xopilot.db-wal'].map(file => fs.statSync(path.join(root, 'data', file)).size);
        const before = snapshot();
        await wait(2000);
        assert.deepEqual(snapshot(), before, 'База или WAL выросли в простое');
        if (windowId) {
            resize(390); await wait(350);
            await click('Агентность');
            await check('Меню агентности помещается в 390 px', "const r=document.querySelector('#agent-mode-menu').getBoundingClientRect();return r.left>=0 && r.right<=innerWidth && document.documentElement.scrollWidth<=innerWidth;");
            await evaluate("setTimeout(()=>document.querySelector('#agent-mode-trigger').click(),0);return true;");
            await until("return !document.querySelector('#agent-mode-menu');", 'Меню агентности не закрылось');
            resize(1000); await wait(350);
        }
        await input('#chat-prompt', 'Быстрый черновик без ожидания');
        await stop(); await start();
        await check('Черновик сохранён при немедленном закрытии окна', "return document.querySelector('#chat-prompt').value==='Быстрый черновик без ожидания';");
        console.log(`${results.length} проверок интерфейса и замер БД в простое. Артефакты: ${root}`);
        return;
    }
    if (process.env.XOPILOT_PROJECT_CODE_ONLY) {
        await click('Открыть меню'); await click('Рабочие пространства'); await click('Все проекты');
        await click('Новое пространство');
        await input('.workspaces-form input[required]', 'Без папки');
        await click('Создать пространство');
        await click('Запуск и окружение');
        await click('Создать кодовый Canvas');
        await until("return !!document.querySelector('#canvas-content');", 'Не открыт Canvas проекта');
        await input('#canvas-title', 'Мой пример');
        await input('#canvas-content', 'print(87);');
        await click('Сохранить');
        await until("return document.body.innerText.includes('Canvas сохранён');", 'Не сохранён Canvas проекта');
        await click('Рядом');
        await click('▶ Запустить');
        await until("return document.querySelector('.snippet-runner pre')?.textContent.trim()==='87';", 'Не выполнен Canvas проекта');
        console.log('Код проекта без папки запущен локально. Артефакты: ' + root);
        return;
    }
    if (process.env.XOPILOT_WORKSPACE_RUNTIME_ONLY) {
        await require('./ui/workspace_runtime.cjs')({root, evaluate, until, click, input, check});
        console.log(`${results.length} проверок Workspace Runtime. Артефакты: ${root}`);
        return;
    }
    if (process.env.XOPILOT_DESKTOP_FEATURES_ONLY) {
        await openModelCatalog();
        await check('Отдельный блок настройки Images API убран из каталога моделей', "return !document.querySelector('.model-images-api');");
        await click('Подключить API');
        await connectApi(`http://127.0.0.1:${server.address().port}/v1`);
        await selectCatalogModel('interface-test');
        await check('Текстовая модель не предлагает генерацию изображений', `return ![...document.querySelectorAll('button')].some(b=>b.textContent.trim()==='Создать изображение');`);
        await input('#chat-prompt', 'Desktop PNG и медиа'); await click('Отправить сообщение');
        await until("return !!document.querySelector('.message.assistant');", 'Нет ответа с PNG');
        await check('Встроенное медиа не загружается само; YouTube остаётся ссылкой', `
            const player=document.querySelector('.chat-media audio');
            return !!player && player.paused && !player.autoplay && !player.getAttribute('src')
                && document.querySelectorAll('.chat-media').length===1;
        `);
        await click('Загрузить HTTPS-медиа');
        await until(`return !!document.querySelector('.chat-media [role="alert"]')?.textContent.trim();`, 'Недоступный HTTPS-источник не показал ошибку');
        await wait(600); await stop(); await start();
        await check('PNG провайдера сохранился после перезапуска', "return !!document.querySelector('.generated-image');");
        await click('Предпросмотр PNG');
        await until("const img=document.querySelector('.generated-image img');return !!img && img.complete && img.naturalWidth>0;", 'PNG не открылся');
                await click('Открыть в полном размере');
                await until("const img=document.querySelector('.generated-image img');return !!img && img.complete && img.naturalWidth===1;", 'PNG не открылся в исходном размере');
        await click('Действия чата');
        await check('Отдельный тумблер Управление ПК убран из меню чата', `return !document.querySelector('#chat-tools-menu')?.textContent.includes('Управление ПК');`);
        console.log(`${results.length} проверок новых функций. Артефакты: ${root}`);
        return;
    }
    if (process.env.XOPILOT_SNIPPETS_ONLY) {
        await openModelCatalog(); await click('Подключить API');
        await connectApi(`http://127.0.0.1:${server.address().port}/v1`);
        await selectCatalogModel('interface-test');
        await click('Агентность'); await click('Обычный чат');
        await input('#chat-prompt', 'Проверка редактируемого кода'); await click('Отправить сообщение');
        await until("return document.querySelectorAll('.chat-code-card').length===2;", 'Блоки не появились');
        const python = "[...document.querySelectorAll('.chat-code-card')].find(x=>x.querySelector('.chat-code-language').textContent==='python')";
        await until(`return !${python}.querySelector('button').disabled;`, 'Python не активировался');
        await evaluate(`setTimeout(()=>${python}.querySelector('button').click(),0);return true;`);
        await until(`return ${python}.querySelector('.chat-code-result pre')?.textContent.trim()==='1';`, 'Python не выполнил блок в песочнице');
        const rhai = "[...document.querySelectorAll('.chat-code-card')].find(x=>x.querySelector('.chat-code-language').textContent==='rhai' && x.closest('.message-bubble').innerText.includes('Пример:'))";
        await until(`return !${rhai}.querySelector('button').disabled;`, 'Rhai не активировался');
        const within = async (text) => {
            await evaluate(`const card=${rhai};const button=[...card.querySelectorAll('button,[role=button]')].find(x=>x.textContent.trim()===${JSON.stringify(text)} || x.getAttribute('aria-label')===${JSON.stringify(text)});if(!button||button.disabled)throw Error('Кнопка недоступна: '+${JSON.stringify(text)});setTimeout(()=>button.click(),0);return true;`);
            await wait(120);
        };
        await within('Открыть редактор блока кода');
        await input('.chat-code-input', 'nt("hello")\n');
        await check('Первый символ виден и не перекрыт номером строки', `
            const card = ${rhai};
            const input = card.querySelector('.chat-code-input');
            const line = card.querySelector('.chat-code-mirror .chat-code-line');
            const number = line.querySelector('.chat-code-number');
            const token = line.querySelector('.chat-code-tokens');
            const range = document.createRange();
            range.setStart(token.firstElementChild.firstChild, 0);
            range.setEnd(token.firstElementChild.firstChild, 1);
            const first = range.getBoundingClientRect();
            const gutter = number.getBoundingClientRect();
            return input.value === 'nt("hello")\\n'
                && token.textContent === 'nt("hello")'
                && first.left >= gutter.right - 0.1;
        `);
        await input('.chat-code-input', 'nt'.repeat(160));
        await evaluate("document.querySelector('.chat-code-input').scrollLeft = 120; return true;");
        await until(`const card = ${rhai}; const input = card.querySelector('.chat-code-input'); const mirror = card.querySelector('.chat-code-mirror'); return input.scrollLeft > 0 && mirror.scrollLeft === input.scrollLeft;`, 'Горизонтальная прокрутка подсветки не синхронизировалась');
        await check('При прокрутке номер строки остаётся у края редактора', `
            const mirror = ${rhai}.querySelector('.chat-code-mirror');
            const number = mirror.querySelector('.chat-code-number');
            return Math.abs(number.getBoundingClientRect().left - mirror.getBoundingClientRect().left) < 1;
        `);
        await input('.chat-code-input', 'print(42);');
        await check('При несохранённых правках нельзя запустить старую версию', `const card=${rhai};return ![...card.querySelectorAll('button:enabled')].some(b=>['Запустить','▶ Запустить'].includes(b.textContent.trim())) && card.innerText.includes('Сохранить и запустить');`);
        await evaluate("setTimeout(()=>document.querySelector('.chat-code-input').dispatchEvent(new KeyboardEvent('keydown',{key:'s',code:'KeyS',ctrlKey:true,bubbles:true,cancelable:true})),0);return true;");
        await until(`return ${rhai}.querySelector('.chat-code-bar small')?.textContent==='Версия 1';`, 'Ctrl+S не сохранил код');
        await within('Закрыть редактор'); await within('▶ Запустить');
        await until(`return ${rhai}.querySelector('.chat-code-result pre')?.textContent.trim()==='42';`, 'Из чата запустилась не сохранённая версия');
        await within('Скачать код');
        await input('input[aria-label="Имя файла кода"]', 'edited.rhai'); await within('Сохранить файл');
        assert.equal(fs.readFileSync(path.join(root, 'data', 'exports', 'edited.rhai'), 'utf8'), 'print(42);');
        const beforeContext = requests.length;
        await input('#chat-prompt', 'Как изменился код?'); await click('Отправить сообщение');
        await until("return document.querySelectorAll('.message.assistant').length>=2 && !document.querySelector('button[title=\"Остановить ответ\"]');", 'Вопрос о правке не обработан');
        const outgoing = requests.slice(beforeContext).flatMap(request=>request.messages).find(message=>message.role==='user' && String(message.content).startsWith('Как изменился код?'));
        assert(outgoing, 'Нет запроса о правке');
        const versions = JSON.parse(outgoing.content.split('актуальная версия пользователя:\n')[1]);
        assert.equal(versions[0].assistant_original, 'print(7);\n');
        assert.equal(versions[0].user_saved_version, 'print(42);');
        console.log('✓ В запрос ИИ попали исходник и сохранённая правка');
        await wait(600); await stop(); await start();
        await until(`return ${rhai}?.querySelector('.chat-code-source')?.textContent.includes('42');`, 'Версия не пережила перезапуск');
        await within('Редактировать код'); await input('.chat-code-input', 'let x = 1;\nthrow "ошибка";'); await within('Сохранить и запустить');
        await until(`return ${rhai}.innerText.includes('К строке ошибки · 2');`, 'Нет строки ошибки');
        await within('История версий');
        await until(`return !!${rhai}.querySelector('.snippet-history');`, 'Нет истории правок');
        await check('В истории доступна сохранённая версия', `return ${rhai}.querySelector('.code-diff-add').textContent.includes('42');`);
        await within('Восстановить в редакторе');
        await check('Восстановление меняет только черновик', `return ${rhai}.querySelector('.chat-code-input').value==='print(42);' && ${rhai}.querySelector('.chat-code-bar small').textContent==='Версия 2';`);
        await within('Отменить замену');
        await within('К строке ошибки · 2');
        await check('Переход выделяет строку ошибки в редакторе', "const field=document.querySelector('.chat-code-input');return field.value.slice(field.selectionStart,field.selectionEnd)==='throw \"ошибка\";';");
        await input('.chat-code-input', 'print(88);');
        await check('Старая ошибка не указывает строку новой версии', `const card=${rhai};return card.innerText.includes('результат предыдущей версии') && !card.innerText.includes('К строке ошибки');`);
        await within('Закрыть редактор'); await within('Отбросить правки');
        await until(`return !${rhai}.querySelector('.chat-code-input');`, 'Правки не отменились');
        await within('Редактировать код'); await within('Исправить с ИИ');
        await until("return document.querySelector('#chat-prompt').value.startsWith('Исправь блок кода Xopilot');", 'Черновик исправления не появился');
        await click('Отправить сообщение');
        await until(`return ${rhai}.innerText.includes('ИИ предложил новую версию');`, 'Предложение не связано с исходным блоком');
        await within('Посмотреть правку ИИ');
        await check('Предложение показывает diff без перезаписи', `const card=${rhai};return card.querySelector('.code-diff-add').textContent.includes('99') && card.querySelector('.chat-code-input').value.includes('throw');`);
        await within('Вставить в редактор');
        await check('Правка ИИ сначала попадает в черновик', `return ${rhai}.querySelector('.chat-code-input').value.includes('99') && ${rhai}.querySelector('.chat-code-bar small').textContent==='Версия 2';`);
        await within('Отменить замену');
        await evaluate(`const card=${rhai};card.style.maxWidth='320px';card.querySelector('.snippet-inputs').open=true;return true;`);
        await within('Показать все действия');
        await check('Действия не выходят за границы карточки на ширине 320px', `const c=${rhai}, r=c.getBoundingClientRect();return [...c.querySelectorAll('.chat-code-bar button,.snippet-fields textarea')].every(b=>b.getBoundingClientRect().right<=r.right+1);`);
        await input('.chat-code-card:has(.chat-code-input) .snippet-fields textarea:first-of-type','example');
        await input('.chat-code-card:has(.chat-code-input) .snippet-fields label:last-child textarea','42');
        await input('.chat-code-input','print(argv[0] + stdin);');
        await within('Сохранить и запустить');
        await until(`return ${rhai}.querySelector('.chat-code-result pre')?.textContent.trim()==='example42';`, 'Не переданы аргументы и ввод');
        await evaluate(`${rhai}.style.maxWidth='';return true;`);
        if (windowId) {
            resize(390); await wait(350);
            await check('Редактор кода помещается в узком окне', `const card=${rhai};return card.getBoundingClientRect().right<=innerWidth && card.scrollWidth<=card.clientWidth+1;`);
        }
        await input('.chat-code-input','print(73);');
        await within('В Canvas');
        await until("return document.querySelector('#canvas-content')?.value==='print(73);';", 'Не перенесён черновик в Canvas');
        await click('Рядом');
        await until("return !!document.querySelector('.snippet-runner');", 'Нет панели запуска в Canvas');
        await check('Canvas ожидает явного запуска', "return !document.querySelector('.snippet-runner .chat-code-result') && document.querySelector('.snippet-runner [aria-pressed=true]')?.innerText==='Rhai';");
        await click('▶ Запустить');
        await until("return document.querySelector('.snippet-runner pre')?.textContent.trim()==='73';", 'Canvas не запустил черновик');
        await input('#canvas-content','print(74)');
        await check('Результат Canvas отмечен как устаревший', "return document.querySelector('.snippet-runner').innerText.includes('результат предыдущей версии');");
        await click('Python');
        await click('▶ Запустить');
        await until("return document.querySelector('.snippet-runner pre')?.textContent.trim()==='74';", 'Canvas не переключился на Python');
        const saveCanvas = async () => {
            await evaluate("setTimeout(()=>document.querySelector('.canvas-save').click(),0);return true;");
            await until("return document.body.innerText.includes('Canvas сохранён');", 'Не сохранён Canvas');
        };
        await saveCanvas();
        await input('#canvas-content','print(75)');
        await saveCanvas();
        await click('Изменения');
        await until("return !!document.querySelector('.canvas-changes .snippet-history');", 'Версии Canvas не появились');
        await click('−1');
        await click('Восстановить текст');
        await until("return document.querySelector('#canvas-content')?.value==='print(74)';", 'Не восстановлен текст Canvas');
        await click('Изменения');
        await check('После восстановления новая версия осталась в хранилище', "return document.querySelector('.canvas-changes .code-diff-del')?.innerText.includes('75');");
        console.log('Проверки кодовых блоков пройдены. Артефакты: ' + root);
        return;
    }
    if (process.env.XOPILOT_MODEL_CATALOG_ONLY) {
        await click('Выбор модели');
        await check('Кнопка модели открывает список с поиском без модального окна', "return !!document.querySelector('#composer-model-menu input') && !document.querySelector('.modal-backdrop') && document.activeElement?.id==='quick-model-search';");
        await click('Каталог моделей');
        const modelNames = "[...document.querySelectorAll('.model-library-list .catalog-copy strong')].map(node=>node.textContent)";
        await input('#model-search', 'E2B');
        await check('Поиск модели не учитывает регистр', `return ${modelNames}.join('')==='Gemma4-e2b';`);
        await input('#model-search', '');
        await click('Сортировка моделей'); await click('По размеру');
        await check('Сортировка по размеру ставит меньшую модель первой', `return ${modelNames}[0]==='Gemma4-e2b';`);
        await click('Сортировка моделей'); await click('По названию');
        await check('Сортировка по названию меняет порядок моделей', `return ${modelNames}[0]==='Gemma 4 12B';`);
        await click('Подключить API');
        const apiRoot = `http://127.0.0.1:${server.address().port}`;
        await connectApi(apiRoot + '/beta/v1', {key:'fixture-beta'});
        await until("return !!document.querySelector('.api-key-list');", 'Список ключей не появился');
        for (const count of [2,3]) {
            await input('.api-settings input[placeholder="Вставьте секретный ключ"]', 'fixture-beta-'+count);
            await click('Добавить ключ');
            await until(`return document.querySelectorAll('.api-key-list > div').length===${count};`, 'Не появился дополнительный ключ');
        }
        await click('Вручную');
        await until("return document.querySelector('.api-modes [aria-pressed=true]')?.innerText.includes('Вручную');", 'Не включился ручной режим');
        await click('Автопереключение');
        await until("return document.querySelector('.api-modes [aria-pressed=true]')?.innerText.includes('Автопереключение');", 'Не включилось автопереключение');
        await check('Ключи помещаются в мобильную карточку', `
            const panel=document.querySelector('.api-settings'), initial=panel.style.width;
            try {
                return [280,320,390].every(width=>{
                    panel.style.width=width+'px';
                    const list=panel.querySelector('.api-key-list');
                    return list.scrollWidth<=list.clientWidth+1 && !list.innerText.includes('fixture-beta');
                });
            } finally {panel.style.width=initial;}
        `);
        await click('Новое подключение');
        await check('Новое подключение не переносит ключ из предыдущего', "return document.querySelector('.dialog input[type=password]').value==='';");
        await connectApi(apiRoot + '/alpha/v1', {key:'fixture-alpha'});
        await close(); await click('API');
        await until("return document.querySelectorAll('.model-folder-row').length===2;", 'Две папки провайдеров не появились в каталоге');
        await check('Мобильный каталог без наложений в двух рядах', `
            const library=document.querySelector('.model-library');
            const actions=library.querySelector('.model-library-actions');
            const initial=library.style.width;
            try {
                return [280,320,390,480].every(width=>{
                    library.style.width=width+'px';
                    const controls=[...actions.querySelectorAll('label,button')];
                    const [file,api,provider,refresh,hidden]=controls.map(el=>el.getBoundingClientRect());
                    return controls.length===5 && file.top===api.top && file.right<=api.left &&
                        provider.top>=api.bottom && provider.right<=refresh.left && refresh.right<=hidden.left &&
                        controls.every(el=>el.offsetHeight>=44 && el.scrollWidth<=el.clientWidth+1) &&
                        actions.scrollWidth<=actions.clientWidth;
                });
            } finally { library.style.width=initial; }
        `);
        const expandFolders = async () => {
            for (let i = 0; i < 6; i++) {
                const clicked = await evaluate("const btn=document.querySelector('.model-folder-row[aria-expanded=false]');if(!btn)return false;setTimeout(()=>btn.click(),0);return true;");
                if (!clicked) break;
                await wait(180);
            }
        };
        await check('Папки провайдеров закрыты по умолчанию', "return document.querySelectorAll('.model-api-card').length===0;");
        await expandFolders();
        await until("return document.querySelectorAll('.model-api-card').length===2;", 'Две API-модели не появились в каталоге');
        await check('API-модели показывают облако и провайдера, но не ключ', "return !!document.querySelector('.model-api-card svg') && document.querySelector('.model-library-list').innerText.includes('alpha-model-id') && !document.querySelector('.model-library-list').innerText.includes('fixture-');");
        await input('#model-search', 'beta-model-id');
        await click('Выбрать');
        await until("return document.querySelector('.model-api-card .button.primary')?.textContent==='Выбрана';", 'Сохранённая модель не выбрана');
        await close(); await wait(600); await stop(); await start();
        await openModelCatalog(); await click('API');
        await until("return document.querySelectorAll('.model-folder-row').length===2;", 'Папки провайдеров не восстановились');
        await expandFolders();
        await until("return document.querySelectorAll('.model-api-card').length===2;", 'Сохранённые модели не восстановились');
        await check('После перезапуска сохраняется список и активный API', "return [...document.querySelectorAll('.model-api-card')].some(card=>card.innerText.includes('Beta API')&&card.querySelector('.button.primary').textContent==='Выбрана');");
        if (windowId) {
            resize(390); await wait(350);
            await check('Каталог моделей помещается в узком окне', "return [...document.querySelectorAll('.model-library-toolbar,.model-card')].every(node=>node.scrollWidth<=node.clientWidth+1&&node.getBoundingClientRect().right<=innerWidth);");
        }
        await close();
        await input('#chat-prompt', 'Черновик при смене модели');
        await click('Выбор модели');
        await until("return document.querySelector('.quick-model-option[aria-pressed=true] strong')?.textContent==='Beta API';", 'Активная модель не выделилась');
        await check('Активная модель отображается на кнопке и подсвечена в списке', "return document.querySelector('#composer-model-trigger .model-name').textContent==='beta-model-id' && !!document.querySelector('.quick-model-option[aria-pressed=true] > .material-icons');");
        await input('#quick-model-search', 'alpha-model-id');
        await check('Выпадающий поиск фильтрует готовые модели по провайдеру', "const buttons=document.querySelectorAll('.quick-model-option');return buttons.length===1 && buttons[0].querySelector('strong').textContent==='Alpha API';");
        await click('Alpha API');
        await until("return !document.querySelector('#composer-model-menu') && document.querySelector('#composer-model-trigger .model-name').textContent==='alpha-model-id';", 'Название модели не обновилось');
        await check('Выбор модели не сбрасывает черновик', "return document.querySelector('#chat-prompt').value==='Черновик при смене модели';");
        await click('Выбор модели');
        await until("return document.querySelector('.quick-model-option[aria-pressed=true] strong')?.textContent==='Alpha API';", 'Новая активная модель не выделилась');
        await check('Список моделей остаётся внутри видимой области', "const r=document.querySelector('#composer-model-menu').getBoundingClientRect();return r.left>=0 && r.right<=innerWidth && r.top>=0 && r.bottom<=innerHeight;");
        await evaluate("setTimeout(()=>document.querySelector('#quick-model-search').dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true})),0);return true;");
        await until("return !document.querySelector('#composer-model-menu') && document.activeElement?.id==='composer-model-trigger';", 'Escape не вернул фокус кнопке модели');
        assert.equal(catalogLoads.get('/alpha/v1/models'), 1, 'Открытие списка и перезапуск используют кэш');
        assert.equal(catalogLoads.get('/beta/v1/models'), 1, 'Смена модели не запрашивает каталог');
        await openModelCatalog();
        await input('#model-search', 'alpha-model-id');
        await click('Скрыть модель');
        await until("return !document.querySelector('.model-api-card');", 'Скрытая модель осталась в каталоге');
        await click('Показывать скрытые');
        await click('Показать модель');
        await click('Показывать скрытые');
        await input('#model-search', '');
        await click('Обновить каталог');
        await until("return document.querySelector('[data-model-count=\"322\"]');", 'Каталог не обновился');
        await expandFolders();
        await wait(120);
        await check('В длинном каталоге отрисованы только видимые строки', "return document.querySelectorAll('.model-managed-row').length < 20;");
        await evaluate("const list=document.querySelector('[data-model-count=\"322\"]');list.scrollTop=list.scrollHeight;return true;");
        await until("return document.querySelector('.model-managed-row[title]')?.textContent.includes('Extra 319') || [...document.querySelectorAll('.model-managed-row')].some(row=>row.textContent.includes('Extra 319'));", 'Прокрутка не дошла до конца каталога');
        assert.equal(catalogLoads.get('/beta/v1/models'), 2, 'Обновление делает один запрос каталога');
        console.log(`${results.length} проверок каталога и быстрого выбора пройдено. Артефакты: ${root}`);
        return;
    }
    if (process.env.XOPILOT_MEMORY_UI_ONLY) {
        await click('Настройки'); await click('Память обо мне');
        await check('Раздел памяти разделён на три карточки', "return document.querySelectorAll('.memory-page .memory-card').length===3 && document.querySelectorAll('.memory-page [role=switch]').length===2;");
        await input('.memory-instructions', 'Начинай с краткого вывода');
        await click('Сохранить инструкции');
        await until("return document.querySelector('.memory-instructions-footer [role=status]').textContent==='Инструкции сохранены';", 'Инструкции не сохранены');
        await click('Использовать память');
        await check('Память выключается и блокирует автозапоминание', "const [memory,auto]=document.querySelectorAll('.memory-page [role=switch]');return memory.getAttribute('aria-checked')==='false' && auto.disabled;");
        await click('Использовать память');
        await check('Автозапоминание снова доступно', "const [memory,auto]=document.querySelectorAll('.memory-page [role=switch]');return memory.getAttribute('aria-checked')==='true' && !auto.disabled;");
        await click('Добавить запись'); await input('#memory-entry-text', 'Короткие ответы');
        await close(); await click('Остаться');
        await check('Закрытие не теряет черновик записи памяти', "return document.querySelector('#memory-entry-text')?.value==='Короткие ответы';");
        await click('Сохранить запись');
        await until("return document.querySelector('.memory-item-copy p')?.textContent==='Короткие ответы';", 'Запись не появилась');
        await click('Изменить запись'); await input('#memory-entry-text', 'Подробные ответы');
        await check('Действия списка не подменяют изменённую запись', "return [...document.querySelectorAll('.memory-item button')].every(button=>button.disabled);");
        await click('Сохранить запись');
        await until("return document.querySelector('.memory-item-copy p')?.textContent==='Подробные ответы';", 'Правка не сохранилась');
        await click('Удалить запись');
        await until("return !!document.querySelector('.memory-empty') && !document.querySelector('.memory-entry-form');", 'Пустое состояние не вернулось');
        if (windowId) {
            resize(390); await wait(350);
            await check('Карточки памяти помещаются в узком окне', "return [...document.querySelectorAll('.memory-card')].every(card=>card.scrollWidth<=card.clientWidth+1&&card.getBoundingClientRect().right<=innerWidth);");
        }
        await close(); await click('Память обо мне');
        await until("return document.querySelector('.memory-instructions')?.value==='Начинай с краткого вывода';", 'Сохранённые инструкции не загрузились');
        console.log('Проверки страницы памяти пройдены. Артефакты: ' + root);
        return;
    }
    if (process.env.XOPILOT_SETTINGS_SEARCH_ONLY) {
        const attachments = path.join(root, 'data', 'materials');
        fs.mkdirSync(attachments, {recursive: true});
        fs.writeFileSync(path.join(attachments, 'storage-fixture.bin'), Buffer.alloc(2048));
        await click('Настройки');
        await input('#settings-search-input', 'диск');
        await check('Поиск по слову «диск» находит только хранилище', "const titles=document.querySelectorAll('.settings-overview button strong');return titles.length===1 && titles[0].textContent==='Хранилище';");
        await click('Хранилище');
        await until("return !!document.querySelector('.storage-total');", 'Размер хранилища не появился');
        await check('Хранилище открывается отдельно и показывает измеренные категории', "return document.querySelector('#dialog-title').textContent==='Хранилище' && !document.querySelector('.storage-privacy-notes') && document.querySelector('.storage-breakdown-list [data-category=materials] dd')?.textContent==='2,0 КиБ';");
        fs.writeFileSync(path.join(attachments, 'storage-fixture.bin'), Buffer.alloc(4096));
        await click('Обновить подсчёт');
        await until("return document.querySelector('.storage-breakdown-list [data-category=materials] dd')?.textContent==='4,0 КиБ';", 'Обновление не пересчитало размер вложений');
        await click('Назад к настройкам');
        await input('#settings-search-input', 'приватность');
        await check('Поиск по слову «приватность» находит только конфиденциальность', "const titles=document.querySelectorAll('.settings-overview button strong');return titles.length===1 && titles[0].textContent==='Конфиденциальность';");
        await click('Конфиденциальность');
        await check('Конфиденциальность открывается отдельно и описывает передачу данных', "return document.querySelector('#dialog-title').textContent==='Конфиденциальность' && !document.querySelector('.storage-breakdown-list') && document.querySelector('.privacy-mode[data-mode=unset]') && document.querySelector('.storage-privacy-notes').innerText.includes('провайдеру');");
        await click('Настроить API'); await click('Назад к настройкам');
        await check('Из API можно вернуться в Конфиденциальность', "return document.querySelector('#dialog-title').textContent==='Конфиденциальность';");
        await click('Назад к настройкам');
        await input('#settings-search-input', 'неттакогораздела');
        await check('Поиск объясняет пустой результат', "return !!document.querySelector('.settings-search-empty') && !document.querySelector('.settings-overview button');");
        await click('Очистить поиск настроек');
        await check('Очистка поиска восстанавливает список настроек', `
            const titles = [...document.querySelectorAll('.settings-overview button strong')].map(item => item.textContent);
            const expected = ['Профиль и аккаунт', 'Персонализация', 'Модели', 'Подключить API', 'Интеграции',
                'Хранилище', 'Конфиденциальность', 'История', 'Память обо мне', 'Обновления', 'О приложении'];
            return titles.length === expected.length && titles.every((title, i) => title === expected[i])
                && document.querySelectorAll('.settings-overview button').length === expected.length
                && !document.querySelector('#settings-search-input').value;
        `);
        await check('Короткие группы не растягивают кнопки до высоты соседней группы', `
            const [, , data, app] = [...document.querySelectorAll('.settings-overview-card')];
            const rows = [...app.querySelectorAll('button')];
            return rows.length === 2 && app.offsetHeight < data.offsetHeight
                && rows.every(row => row.offsetHeight >= 64 && row.offsetHeight <= 76);
        `);
        if (windowId) {
            resize(390); await wait(350);
            await check('На узком экране группы настроек идут одной колонкой и не выходят за края', `
                const cards = [...document.querySelectorAll('.settings-overview-card')].map(card => card.getBoundingClientRect());
                return cards.length === 4 && cards.every(card => Math.abs(card.left - cards[0].left) < 1 && card.right <= innerWidth);
            `);
        }
        console.log(`${results.length} проверок поиска и хранилища пройдено. Артефакты: ${root}`);
        return;
    }
    if (process.env.XOPILOT_OFFLINE_TEST_ONLY) {
        await require('./ui/offline.cjs')(require('./ui/client.cjs')(evaluate,results));
        console.log(`${results.length} офлайн-проверок пройдено. Артефакты: ${root}`);
        return;
    }
    if (process.env.XOPILOT_PROFILE_TEST_ONLY) {
        await click('Настройки'); await click('Персонализация');
        await click('Тема оформления'); await click('Лес'); await close();
        await require('./check-ui-features.cjs').profile({evaluate,wait,click,input,close,check,until,resize,requests,screenshot});
        console.log(`${results.length} проверок профиля пройдено. Артефакты: ${root}`);
        return;
    }
    if (process.env.XOPILOT_AGENT_ACTIVITY_ONLY) {
        await openModelCatalog(); await click('Подключить API');
        await connectApi(`http://127.0.0.1:${server.address().port}/v1`);
        await selectCatalogModel('interface-test');
        if (process.env.XOPILOT_COMPOSER_STATUS_ONLY) {
            await click('Агентность'); await click('Обычный чат');
            if (windowId) { resize(390); await wait(400); }
            await check('Пустой ввод показывает Live вместо отправки', "return !!document.querySelector('.composer-tools .live-toggle') && !document.querySelector('button[title=\"Отправить сообщение\"]');");
            await input('#chat-prompt', 'Проверка этапов ответа');
            await check('Черновик заменяет Live кнопкой отправки', "return !document.querySelector('.composer-tools .live-toggle') && !!document.querySelector('button[title=\"Отправить сообщение\"]');");
            await click('Отправить сообщение');
            await until("return !!document.querySelector('button[title=\"Остановить ответ\"]') && !document.querySelector('.composer-tools .live-toggle');", 'Во время ответа Live не заменена остановкой');
            await until("return document.querySelector('.agent-inline-label')?.textContent.includes('Жду ответ модели') && !document.querySelector('.reply-in-flight article');", 'Статус ожидания модели не виден');
            await until("return document.querySelector('.agent-inline-label')?.textContent.includes('Получаю ответ') && document.querySelector('.reply-in-flight article')?.textContent.trim()==='Начало ответа.';", 'Первый SSE-фрагмент не обновил статус');
            await check('Индикатор набора встроен в последнюю строку и учитывает ограничение движения', `
                const end=document.querySelector('[data-reply-tail] > p:last-child');
                const reduced=matchMedia('(prefers-reduced-motion: reduce)').matches;
                return !!end && getComputedStyle(end,'::after').animationName===(reduced?'none':'reply-tail-glimmer')
                    && !document.querySelector('#chat-reply-effects');`);
            await check('Поток виден до завершения запроса', "return document.querySelector('.agent-inline-label')?.dataset.working==='true' && !!document.querySelector('.work-service-step[data-tool=model_step_v1][data-state=running]') && !document.querySelector('.reasoning-trace');");
            await until("return document.querySelector('.chat-work-log:not([open])') && !document.querySelector('.agent-inline-label');", 'Журнал ответа не свернулся');
            await evaluate("document.querySelector('.chat-work-log summary').click();return true;");
            await check('Вызов модели без сводки остаётся в закрытых служебных шагах', "return !!document.querySelector('.work-services:not([open]) .work-service-step[data-tool=model_step_v1][data-state=completed]') && !document.querySelector('.reasoning-trace');");
            await evaluate("document.querySelector('.work-services > summary').click();return true;");
            await check('Служебные шаги раскрываются отдельно', "return !!document.querySelector('.work-services[open] .work-service-step');");
            await until("return document.querySelector('.chat-header .chat-generation-metrics summary')?.textContent.includes('1 млн');", 'Лимит модели не загрузился');
            await evaluate("document.querySelector('.chat-generation-metrics summary').click();return true;");
            await wait(140);
            screenshot('chat-header-context');
            await check('Шапка отдельно показывает точный расход, окно на 1 млн и расход чата', `
                const header=document.querySelector('.chat-header');
                const panel=header.querySelector('.chat-generation-metrics[open] .chat-metric-detail');
                const [context,request,session]=[...panel.children].map(node=>node.textContent);
                const rect=panel.getBoundingClientRect();
                return request.includes('Вход: 160 ток.') && request.includes('Ответ: 35 ток.') && request.includes('Всего: 195 ток.') && request.includes('Точность: точный подсчёт')
                    && context.includes('Лимит контекста: 1\u202f000\u202f000') && request.includes('Вход для основного ответа: 120') && context.includes('Свободно до ответа: ≈') && context.includes('Клиент не задаёт резерв')
                    && session.includes('Запросов: 1 · Вызовов модели: 2') && session.includes('Вход: 160 · Ответ: 35')
                    && context.includes('<1%') && rect.left>=0 && rect.right<=innerWidth && rect.top>=header.getBoundingClientRect().bottom
                    && !document.querySelector('.composer .chat-generation-metrics');
            `).catch(async error => {
                const details = await evaluate("return document.querySelector('.chat-metric-detail')?.innerText;");
                throw Error(`${error.message}: ${details}`, {cause:error});
            });
            await check('Подготовка дополнительного ответа не попадает в журнал', "return [...document.querySelectorAll('.chat-work-log')].every(node=>!node.textContent.includes('Дополнительный ответ'));");
            await input('#chat-prompt', 'Новый черновик');
            await check('Черновик меняет оценку контекста, а не последний usage', "const sections=document.querySelectorAll('.chat-metric-section');return sections[1].textContent.includes('Вход: 160') && sections[0].textContent.includes('Чат и черновик: ≈');");
            await evaluate("document.querySelector('.chat-generation-metrics summary').click();return true;");
            await check('Отдельные кнопки мышления и проверок убраны из нижней панели', "return !document.querySelector('#reasoning-trigger') && !document.querySelector('#verification-trigger');");
            await evaluate("setTimeout(()=>document.querySelector('#composer-model-trigger').click(),0);return true;");
            await until("return !!document.querySelector('#composer-model-menu');", 'Меню моделей не открылось');
            await check('Для неизвестного провайдера ползунок мышления не показывается в меню моделей', "return !document.querySelector('#model-reasoning-slider');");
            await evaluate("setTimeout(()=>document.querySelector('#composer-model-trigger').click(),0);return true;");
            await until("return !document.querySelector('#composer-model-menu');", 'Меню моделей не закрылось');
        } else if (process.env.XOPILOT_PC_ONLY) {
            await require('./ui/pc_access.cjs')({root,click,input,check,until,requests,start,stop,resize:windowId ? resize : null,wait,screenshot});
        } else if (process.env.XOPILOT_ADAPTIVE_AGENT_ONLY) {
            await require('./ui/agent_modes.cjs')({evaluate,click,input,check,until,screenshot,start,stop,resize:windowId ? resize : null,wait,screenshot});
        } else {
            await require('./check-ui-features.cjs').agentActivity({root,evaluate,wait,click,input,close,check,until,screenshot});
        }
        console.log(`${results.length} проверок агента. Артефакты: ${root}`);
        return;
    }
    if (process.env.XOPILOT_CANCEL_ONLY) {
        await openModelCatalog(); await click('Подключить API');
        await connectApi(`http://127.0.0.1:${server.address().port}/v1`);
        await selectCatalogModel('interface-test');
        await input('#chat-prompt','Длинный запрос'); await click('Отправить сообщение');
        await until("return document.body.innerText.includes('Начало');", 'Поток не начался');
        await input('#chat-prompt','Черновик');
        await click('Остановить ответ');
        await wait(700);
        await check('Зависший поток остановлен, черновик сохранён', `return !document.querySelector('button[title="Остановить ответ"]') && document.querySelector('#chat-prompt').value==='Черновик';`);
        return;
    }
    if (process.env.XOPILOT_CHAT_CONTROLS_ONLY) {
        await openModelCatalog(); await click('Подключить API');
        await connectApi(`http://127.0.0.1:${server.address().port}/v1`);
        await selectCatalogModel('interface-test');
        await input('#chat-prompt', 'Проверка действий чата'); await click('Отправить сообщение');
        await until("return !!document.querySelector('.message.assistant') && !document.querySelector('button[title=\"Остановить ответ\"]');", 'Чат не получил ответ');
        await checkChatControls();
        await require('./check-ui-features.cjs').chatMenu({evaluate,wait,click,check,until,resize});
        const beforeEdit = requests.length;
        if (windowId) { resize(390); await wait(350); }
        const originalBubbleWidth = await evaluate("return document.querySelector('.message.user .message-bubble').offsetWidth;");
        await click('Изменить сообщение');
        await check('Текст редактируется на месте: без внутренней рамки и с прежним размером пузыря', `
            const field=document.querySelector('.message.user .message-bubble .message-edit-field');
            const bubble=field?.closest('.message-bubble');
            return !!field && field===document.activeElement && !document.querySelector('.modal-backdrop')
                && !bubble.querySelector('.message-edit-actions') && !!bubble.parentElement.querySelector('.message-edit-actions')
                && parseFloat(getComputedStyle(field).borderWidth)===0 && Math.abs(bubble.offsetWidth-${originalBubbleWidth})<8
                && field.offsetHeight<35 && field.getBoundingClientRect().right<=innerWidth;
        `);
        await input('.message-edit-field', 'Не сохранять'); await click('Отмена');
        await check('Отмена возвращает исходный текст сообщения', "return document.querySelector('.message.user .message-bubble').innerText==='Проверка действий чата';");
        await click('Изменить сообщение'); await input('.message-edit-field', 'Сохранённая правка'); await click('Сохранить');
        await until("return document.querySelector('.message.user .message-bubble')?.innerText==='Сохранённая правка';", 'Правка не сохранилась');
        await check('Сохранение не убирает следующий ответ', "return !!document.querySelector('.message.assistant') && !document.querySelector('.message-edit-field');");
        assert.equal(requests.length, beforeEdit, 'Сохранение не должно запускать новый запрос');
        await wait(600); await stop(); await start();
        await check('Правка сообщения переживает перезапуск', "return document.querySelector('.message.user .message-bubble')?.innerText==='Сохранённая правка' && !!document.querySelector('.message.assistant');");
        const beforeBranch = requests.length;
        await click('Live — голосовой разговор');
        await check('Live открывается без захвата, панель и все кнопки помещаются в окне', `
            const panel=document.querySelector('.live-panel');
            return panel?.querySelector('video').hidden && panel.querySelector('video').srcObject===null
                && panel.querySelector('.live-stage').textContent==='Микрофон выключен'
                && !!panel.querySelector('[data-live-source="camera"]') && !!panel.querySelector('[data-live-source="screen"]')
                && [...panel.querySelectorAll('button')].every(button=>button.getBoundingClientRect().right<=innerWidth);
        `);
        const captureAvailability = await evaluate(`return {
            camera: typeof navigator.mediaDevices?.getUserMedia === 'function',
            screen: typeof navigator.mediaDevices?.getDisplayMedia === 'function',
        };`);
        await check('Кнопки захвата отражают возможности этой версии WebKit', `
            const camera=document.querySelector('[data-live-source="camera"]');
            const screen=document.querySelector('[data-live-source="screen"]');
            return !!camera && !!screen && camera.disabled===${!captureAvailability.camera}
                && screen.disabled===${!captureAvailability.screen};
        `);
        console.log(`API захвата в WebKit: камера — ${captureAvailability.camera ? 'есть' : 'нет'}, экран — ${captureAvailability.screen ? 'есть' : 'нет'}`);
        await check('Live оставляет расшифровку в чате', `
            return getComputedStyle(document.getElementById('chat-prompt')).display==='none'
                && !document.querySelector('.live-captions') && !!document.querySelector('.live-avatar');
        `);
        await click('Перебивать');
        await check('Перебивание отключается до начала разговора', "return [...document.querySelectorAll('.live-tool')].some(b=>b.textContent.includes('Перебивать') && b.getAttribute('aria-pressed')==='false');");
        await click('Голос');
        await check('Голос в Live можно выключить без запуска микрофона', `
            return document.querySelector('.live-tool[aria-label="Голос"]').getAttribute('aria-pressed')==='false'
                && document.querySelector('.live-stage').textContent==='Микрофон выключен' && !document.querySelector('.live-captions');
        `);
        await evaluate(`const button=document.querySelector('.message.user .message-action-menu > button');button.scrollIntoView({block:'nearest'});setTimeout(()=>button.click(),0);return true;`);
        await click('Создать ветку отсюда');
        await until('return !document.querySelector(".message.assistant");', 'Ветка с одной пользовательской репликой не открылась');
        await until('return !document.querySelector(".live-panel");', 'Live остался открыт после смены чата');
        await check('Ветка копирует выбранную реплику без следующего ответа и закрывает Live', "return document.querySelector('.message.user .message-bubble')?.innerText==='Сохранённая правка' && document.body.innerText.includes('Ветка №');");
        assert.equal(requests.length, beforeBranch, 'Ветка и открытие Live не должны запускать запрос');
        await input('#chat-prompt', 'Проверка кода\n\n```rhai\nlet value = 42;\n```');
        await check('Черновик ветки принимает многострочный текст', "return document.querySelector('#chat-prompt')?.value.includes('```rhai');");
        await click('Отправить сообщение');
        await until('return !!document.querySelector(".message.assistant") && !document.querySelector(\'button[title="Остановить ответ"]\');', 'Ветка не получила ответ');
        await check('Код в пользовательской реплике форматируется, контекст и скорость видны', `
            const code=document.querySelector('.message.user pre code');
            const metrics=document.querySelector('.chat-header .chat-generation-metrics');
            return !!code && code.textContent.includes('let value = 42;') && !code.textContent.includes(String.fromCharCode(96).repeat(3))
                && !!metrics && metrics.textContent.includes('ток.') && metrics.textContent.includes('ток/с');
        `);
        await evaluate("const summary=document.querySelector('.chat-header .chat-generation-metrics summary');setTimeout(()=>summary.click(),0);return true;");
        await check('Оценка чата учитывает лимит провайдера, фактический вход показан отдельно', `
            const metrics=document.querySelector('.chat-header .chat-generation-metrics');
            const meter=metrics?.querySelector('.progress-track[role=progressbar]');
            const estimate=Number(metrics.querySelector('.chat-metric-section p').textContent.replace(/[^0-9]/g,''));
            return !!meter && metrics.open && estimate>0 && Number(meter.getAttribute('aria-valuenow'))===estimate/8192*100
                && getComputedStyle(metrics.querySelector('summary')).listStyleType==='none'
                && metrics.querySelector('summary').innerText.includes('≈') && metrics.querySelector('.chat-metric-detail').innerText.includes('Вход для основного ответа: 128')
                && metrics.querySelector('.chat-metric-detail').innerText.includes('12,5 ток/с');
        `);
        screenshot('chat-context');
        console.log(`${results.length} проверок действий чата пройдено. Артефакты: ${root}`);
        return;
    }
    if (process.env.XOPILOT_CHAT_TEST_ONLY) {
        await openModelCatalog(); await click('Подключить API');
        await connectApi(`http://127.0.0.1:${server.address().port}/v1`);
        await selectCatalogModel('interface-test');
        await replySeries.run({evaluate,wait,click,input,check,until,start,stop,requests,screenshot,resize:windowId ? resize : null});
        console.log('Сценарии серии реплик пройдены');
        return;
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
            if(windowId)execFileSync('niri',['msg','action','screenshot-window','--id',String(windowId),'--path',path.join(root,'desktop-themed-select.png')]);
            await click('Аква · тёмная');
            await check('Тема применяется в открытом окне', "return document.querySelector('.app').dataset.theme === 'dark';");
            await click('Тема оформления'); await click('Аква · светлая');
            await click('Память обо мне');
            await input('.dialog textarea', 'Инструкции UI-проверки');
            await click('Сохранить инструкции'); await close();
            await check('Память возвращает в персонализацию', "return document.querySelector('#dialog-title').textContent === 'Персонализация';");
        }
        if(windowId)execFileSync('niri',['msg','action','screenshot-window','--id',String(windowId),'--path',path.join(root,'desktop-section-'+['Профиль и аккаунт','Персонализация','Модели','История','Обновления','О приложении'].indexOf(section)+'.png')]);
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
    await menu(); await click('Canvas');
    await input('.dialog input', 'Canvas UI-проверки');
    await input('.dialog textarea', '# Сохранённый Canvas');
    await click('Рядом');
    await check('Canvas показывает редактор и предпросмотр одновременно', "return document.querySelector('#canvas-content').getClientRects().length && document.querySelector('.canvas-preview h1')?.textContent==='Сохранённый Canvas';");
    await evaluate("document.querySelector('#canvas-content').setSelectionRange(2, 13);return true;");
    await click('Жирный текст');
    await until("return document.querySelector('.canvas-preview strong')?.textContent==='Сохранённый';", 'Форматирование не появилось в Canvas');
    await input('.dialog textarea', '# Сохранённый Canvas');
    await click('Сохранить');
    await click('Документ'); await click('Новый документ');
    await check('Пункт «Новый документ» действительно открывает пустой Canvas', "return document.querySelector('.dialog input').value === '' && document.querySelector('.dialog textarea').value === '';");
    await click('Документ'); await click('Canvas UI-проверки');
    await check('Сохранённый Canvas открывается по выбору из списка', "return document.querySelector('.dialog textarea').value === '# Сохранённый Canvas';");
    await input('.dialog textarea', 'Несохранённая правка'); await close();
    await click('Остаться'); await click('Сохранить');
    await click('Действия Canvas'); await click('Удалить Canvas'); await click('Подтвердить удаление Canvas');
    await click('Документ');
    await check('Canvas удаляется только после подтверждения', "return document.querySelectorAll('[role=listbox] [role=option]').length === 1 && document.querySelector('.dialog textarea').value === '';");
    await click('Новый документ');
    await close();
    await menu();
    await check('Меню появляется после позиционирования', `
        const menu = document.querySelector('.floating-menu[data-positioned]');
        if (!menu) return false;
        const style = getComputedStyle(menu);
        const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches;
        return style.visibility === 'visible' && style.animationName === (reduced ? 'none' : 'surface-enter');
    `);
    await click('Шаблоны запросов'); await click('Создать');
    await input('.dialog .section input', 'Шаблон UI-проверки'); await input('.dialog textarea', 'Первый текст шаблона');
    await click('Добавить шаблон'); await click('Изменить шаблон'); await input('.dialog textarea', 'Исправленный шаблон'); await click('Сохранить шаблон');
    await check('Шаблон редактируется без создания дубликата', "return document.querySelectorAll('.dialog .list .section').length === 1 && document.querySelector('.dialog .list').innerText.includes('Исправленный шаблон');");
    await click('Вставить в сообщение');
    await check('Шаблон дополняет черновик без отправки', `return document.querySelector('#chat-prompt').value === ${JSON.stringify('Черновик первого чата\n\nИсправленный шаблон')};`);
    await openModelCatalog(); await click('Подключить API');
    await input('.dialog input[type=password]', 'test-key-only'); await click('OpenRouter');
    await check('Смена провайдера очищает прежний ключ', "return document.querySelector('.dialog input[type=password]').value === '';");
    await close(); await click('Остаться');
    await connectApi(`http://127.0.0.1:${server.address().port}/v1`);
    await selectCatalogModel('interface-test');
    await input('#chat-prompt', 'Вопрос UI-проверки'); await click('Отправить сообщение');
    await until("return document.querySelector('.message.assistant')?.innerText.includes('Потоковый ответ');", 'Первый SSE-фрагмент не появился');
    await check('Ответ отображается по мере получения SSE', "return !!document.querySelector('button[title="+JSON.stringify('Остановить ответ')+"]') && document.querySelector('.message.assistant').innerText.includes('Потоковый ответ');");
    await check('Можно писать пока ИИ отвечает', "return !document.querySelector('#chat-prompt').disabled;");
    await input('#chat-prompt', 'Следующий запрос из очереди');
    await click('Отправить сообщение');
    await check('Сообщение из очереди сразу видно в истории', "return [...document.querySelectorAll('.message-turn .user .message-bubble')].some(x=>x.innerText==='Следующий запрос из очереди');");
    await input('#chat-prompt', 'Новый черновик во время ответа');
    await until("return !document.querySelector('button[title="+JSON.stringify('Остановить ответ')+"]');", 'Ответ не завершился');
    await check('Ответы не стирают новый черновик', "return document.querySelector('#chat-prompt').value === 'Новый черновик во время ответа';");
    assert(requests.some(request => request.messages.some(message => message.role === 'user' && message.content === 'Следующий запрос из очереди')), 'Очередь не отправлена на сервер');
    await check('Уточнение из очереди завершает ответ', "return document.querySelectorAll('.message.assistant').length === 1 && document.querySelector('.message.assistant').innerText.includes('окончание ответа');");
    await input('#chat-prompt', '');
    await click('Действия сообщения'); await click('Изменить');
    await input('textarea[aria-label="Текст сообщения"]', 'Правка, которую отменили'); await click('Отмена');
    await click('Действия сообщения'); await click('Изменить');
    await check('Отмена редактирования восстанавливает сохранённое сообщение', "return document.querySelector('textarea[aria-label="+JSON.stringify('Текст сообщения')+"]').value.includes('окончание ответа');");
    await click('Отмена'); await click('Действия сообщения'); await click('В закладки');
    await menu(); await click('Закладки');
    await check('Закладки показывают только отмеченные сообщения', "return document.querySelectorAll('.message').length === 1 && document.querySelector('.message').classList.contains('assistant');");
    await input('input[aria-label="Поиск по сообщениям"]', 'ничегонесовпадает');
    await check('Поиск без совпадений объясняет пустую ленту', "return document.querySelector('.search-empty')?.innerText.includes('Ничего не найдено');");
    await click('Закрыть поиск');
    await checkChatControls();
    await menu();
    const notificationStarted = Date.now();
    await click('Экспортировать чат');
    assert(fs.readdirSync(path.join(root, 'data', 'exports')).some(name => name.endsWith('.md')));
    await check('Уведомление показывается перед автоматическим закрытием', "return !!document.querySelector('.snackbar');");
    await until("return !document.querySelector('.snackbar');", 'Уведомление не исчезло через 3 секунды', 4300);
    assert(Date.now() - notificationStarted >= 2600 && Date.now() - notificationStarted < 4500);
    await check('Уведомление закрывается через 3 секунды', "return !document.querySelector('.snackbar');");
    await input('#chat-prompt', 'Ответ для отмены'); await click('Отправить сообщение'); await click('Остановить ответ');
    await until("return !document.querySelector('button[title="+JSON.stringify('Остановить ответ')+"]');", 'Отмена не завершилась');
    await check('После остановки ввод снова доступен', "return !document.querySelector('#chat-prompt').disabled;");
    await click('Открыть меню'); await click('Новый чат'); await input('#chat-prompt', 'Черновик после перезапуска');
    await wait(700); await stop(); await start();
    await check('Черновик переживает перезапуск приложения', "return document.querySelector('#chat-prompt').value === 'Черновик после перезапуска';");
    if (windowId) {
        resize(390); await wait(350);
        await click('Открыть меню'); await click('Настройки');
        for (const section of ['Профиль и аккаунт','Персонализация','Модели','История','Обновления','О приложении']) {
            await click(section);
            await check('Узкий экран: ' + section, "return document.documentElement.scrollWidth <= innerWidth && document.querySelector('.dialog').getBoundingClientRect().right <= innerWidth;");
            await click('Назад к настройкам');
        }
        await close();
        for (const section of ['Рабочие пространства','Чаты','Материалы','Защищённые чаты']) {
            await click('Открыть меню');
            await click(section);
            if (section === 'Рабочие пространства') await click('Все проекты');
            if (section === 'Чаты') await click('Все чаты');
            await check('Узкий экран: ' + section, "return document.documentElement.scrollWidth <= innerWidth && !!document.querySelector('.dialog');");
            await close();
        }
        await click('Открыть меню');
        await wait(300);
        execFileSync('niri', ['msg', 'action', 'screenshot-window', '--id', String(windowId), '--path', path.join(root, 'mobile-drawer.png')]);
        await click('Настройки'); await click('Профиль и аккаунт');
        await click('Изменить имя'); await input('input.profile-name-input', 'Имя на узком экране');
        screenshot('mobile-profile-name');
        await evaluate("setTimeout(()=>{const active=document.activeElement;document.querySelector('.dialog-account')?.focus({preventScroll:true});if(document.activeElement===active&&active?.blur)active.blur();},0);return true;");
        await until("return document.querySelector('.profile-name span:first-child')?.textContent==='Имя на узком экране';", 'Ник не сохранился в узком окне');
        await close();
        resize(1000); await wait(350);
        await menu(); await click('Закладки');
        execFileSync('niri', ['msg', 'action', 'screenshot-window', '--id', String(windowId), '--path', path.join(root, 'desktop-empty-bookmarks.png')]);
    }
    await require('./check-ui-features.cjs')({root,evaluate,wait,click,input,close,check,until,resize,requests,modelDirectory,screenshot});
    // Общие с APK сценарии выполняются тем же модулем, без второй реализации проверок.
    await close().catch(()=>{});
    await require('./ui/offline.cjs')(require('./ui/client.cjs')(evaluate,results));
    if(!process.env.XOPILOT_TEST_MODEL) {
        await require('./ui/agent_modes.cjs')({evaluate,wait,click,input,check,until,screenshot});
        await click('Открыть меню'); await click('Новый чат');
        await replySeries.run({evaluate,wait,click,input,check,until,start,stop,requests});
    }
    fs.writeFileSync(path.join(root, 'result.json'), JSON.stringify({checks:results, httpRequests:requests.length, viewportWidths:windowId?[1000,390]:[1060], platform:'Linux WebKitGTK; Android device not tested'}, null, 2));
    console.log(`${results.length} проверок пройдено. Артефакты: ${root}`);
})().catch(async error => {
    console.error(error);
    try {
        const state = await evaluate("return {focus:document.activeElement?.outerHTML.slice(0,500),error:document.querySelector('.snackbar')?.innerText,drawer:document.querySelector('.drawer-layer')?.outerHTML.slice(0,500),dialog:document.querySelector('.dialog')?.innerText,confirmation:document.querySelector('[role=alertdialog]')?.innerText};");
        fs.writeFileSync(path.join(root, 'failure.json'), JSON.stringify(state, null, 2));
    } catch (_) {}
    console.error('Артефакты: ' + root);
    process.exitCode=1;
}).finally(async () => {await stop(); server.close();});
