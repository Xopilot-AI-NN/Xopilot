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
const repository = path.resolve(__dirname, '..');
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
        if (pathname.endsWith('/models')) {
            response.writeHead(200, {'Content-Type':'application/json'});
            response.end(JSON.stringify({data:[{id:'interface-test', context_length:1000000}]}));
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
    if (process.env.XOPILOT_REQUEST_UI_ONLY && message.messages[0]?.content?.includes('You are the Xopilot agent')) {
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
    if((process.env.XOPILOT_ADAPTIVE_AGENT_ONLY || latest.includes('Задача нового режима')) && system.includes('You coordinate a team')) {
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
    if(message.messages[0]?.content?.includes('You are the Xopilot agent')){
        const turn=agentRequests++,step=turn%3,run=Math.floor(turn/3);
        const answer=step===0?{tool:'read_project_file',arguments:{path:'example.txt'}}:
            step===1?{tool:'write_project_file',arguments:{path:'example.txt',content:run===0?'Изменено агентом':'Эта правка отклонена'}}:
                {final:run===0?'Файл изменён агентом':'Действие отклонено'};
        await wait(450);
        response.writeHead(200,{'Content-Type':'application/json'});
        response.end(JSON.stringify({choices:[{message:{content:JSON.stringify(answer)}}]}));return;
    }
    if (process.env.XOPILOT_COMPOSER_STATUS_ONLY && latest === 'Проверка этапов ответа') {
        response.writeHead(200, {'Content-Type':'text/event-stream'});
        await wait(300);
        if (response.destroyed) return;
        response.write('data: ' + JSON.stringify({choices:[{delta:{content:'Начало ответа.'}}]}) + '\n\n');
        await wait(1800);
        if (!response.destroyed) response.end('data: '+JSON.stringify({choices:[{delta:{content:' **Markdown** и окончание ответа.'}}],usage:{prompt_tokens:120,completion_tokens:30}})+'\n\ndata: [DONE]\n\n');
        return;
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
    if (process.env.XOPILOT_REQUEST_UI_ONLY) {
        await openModelCatalog(); await click('Подключить API');
        await input('.dialog input[placeholder="https://example.com/v1"]', `http://127.0.0.1:${server.address().port}/v1`);
        await input('.dialog input[placeholder="Идентификатор из каталога провайдера"]', 'interface-test');
        await click('Сохранить модель');
        await until("return document.querySelector('.dialog [role=status]')?.textContent==='Настройки модели сохранены';", 'Подключение не сохранилось');
        await close(); await close(); await openModelCatalog();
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
        await click('Агентность'); await click('Автоматический режим разрешений');
        await until("return document.querySelector('#agent-mode-menu [role=switch]')?.getAttribute('aria-checked')==='true';", 'Автоматический режим разрешений не включился');
        await click('Адаптивный агент');
        await input('#chat-prompt', 'Создай Canvas для проверки'); await click('Отправить сообщение');
        await until("return !!document.querySelector('.action-canvas-link') && !document.querySelector('button[title=\"Остановить ответ\"]');", 'Агент не создал Canvas');
        assert.equal(requests[0].model, 'updated-model');
        await evaluate("document.querySelector('.action-canvas-link').closest('.chat-work-log').open=true; return true;");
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
        await click('Рабочие пространства'); await click('Новое пространство');
        await input('.dialog input:not([placeholder])', 'Проверка проекта');
        await click('Сохранить проект');
        await check('Новый чат запускается из проекта, разделы и обзор доступны рядом', "return !!document.querySelector('.workspaces-start .primary') && document.querySelector('.workspaces-sections').innerText.includes('Инструкции') && document.querySelector('.workspaces-context').innerText.includes('Обзор проекта');");
        screenshot('workspace');
        await click('Инструкции');
        await click('Добавить инструкции');
        await input('.workspaces-form textarea', 'Проверка инструкций');
        await click('Сохранить проект');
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
    if (process.env.XOPILOT_WORKSPACE_RUNTIME_ONLY) {
        await require('./ui/workspace_runtime.cjs')({root, evaluate, until, click, input, check});
        console.log(`${results.length} проверок Workspace Runtime. Артефакты: ${root}`);
        return;
    }
    if (process.env.XOPILOT_DESKTOP_FEATURES_ONLY) {
        await openModelCatalog();
        await evaluate("setTimeout(()=>document.querySelector('.model-images-api summary').click(),0);return true;");
        await until("const details=document.querySelector('.model-images-api');return details?.open;", 'Форма Images API не открылась');
        await check('Images API использует поля темы и отдельную подпись для каждого значения', `
            const form=document.querySelector('.model-images-form');
            const fields=[...form.querySelectorAll('label.field')];
            return fields.length===3&&getComputedStyle(form).display==='grid'
                && fields.every(field=>field.querySelector('input').getBoundingClientRect().top>field.getBoundingClientRect().top);
        `);
        screenshot('models-images-api');
        await input('.model-images-form input[type=url]', 'https://images.example.com/v1');
        await input('.model-images-form input:not([type])', 'image-test');
        await input('.model-images-form input[type=password]', 'fixture-key');
        await click('Сохранить и включить');
        await until("return document.querySelector('.model-images-api [role=status]')?.textContent.includes('image-test');", 'Режим Images API не включился');
        await click('Выключить и удалить ключ');
        await until("return document.querySelector('.model-images-api summary small')?.textContent==='Выключена';", 'Режим Images API не выключился');
        await click('Подключить API');
        await input('.dialog input[placeholder="https://example.com/v1"]', `http://127.0.0.1:${server.address().port}/v1`);
        await input('.dialog input[placeholder="Идентификатор из каталога провайдера"]', 'interface-test');
        await click('Сохранить модель');
        await until("return document.querySelector('.dialog [role=status]')?.textContent==='Настройки модели сохранены';", 'Подключение не сохранилось');
        await close(); await close();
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
        const folder = path.join(root, 'pc-fixture');
        fs.mkdirSync(folder); fs.writeFileSync(path.join(folder, 'visible-fixture.txt'), 'fixture');
        await click('Действия чата');
        await click('Управление ПК');
        await check('Действие выбора папки выровнено с полем пути', `
            const picker=document.querySelector('.pc-session-picker');
            const field=picker.querySelector('input').getBoundingClientRect();
            const button=picker.querySelector('button').getBoundingClientRect();
            return Math.abs(field.top-button.top)<1&&field.right<=button.left;
        `);
        screenshot('pc-folder-access');
        await input('input[aria-label="Папка для управления ПК"]', folder);
        await click('Разрешить команды на 5 минут');
        await until(`return !!document.querySelector('.pc-session[data-active="true"]');`, 'Не выданы права сессии');
        await input('#chat-prompt', 'PC разрешённое действие'); await click('Отправить сообщение');
        await until(`return document.querySelector('.pc-session pre')?.textContent.includes('visible-fixture.txt')===true;`, 'Нет вывода разрешённой команды');
        await check('Команда прошла без повторного подтверждения', 'return !document.querySelector("[role=alertdialog]");');
        await input('#chat-prompt', 'PC запрещённое действие'); await click('Отправить сообщение');
        await until(`return document.querySelector('.pc-session pre')?.textContent.includes('Отклонено:')===true;`, 'Запрещённое действие не отклонено');
        await check('Запрещённая команда не изменила выданные права и папку', `return document.querySelector('.pc-session').dataset.active==='true';`);
        assert.equal(fs.readFileSync(path.join(folder, 'visible-fixture.txt'), 'utf8'), 'fixture');
        const beforeStop = await evaluate(`return document.querySelector('.pc-session pre').textContent.split('Начато:').length;`);
        await input('#chat-prompt', 'PC запоздалый вызов'); await click('Отправить сообщение');
        await click('Стоп: управление ПК'); await wait(2200);
        await check('Стоп отзывает права и поздний ответ модели не выполняет действие', `
            const session=document.querySelector('.pc-session');
            const log=session.querySelector('pre').textContent;
            return session.dataset.active==='false' && log.includes('Права отозваны') && log.split('Начато:').length===${beforeStop};
        `);
        console.log(`${results.length} проверок новых функций. Артефакты: ${root}`);
        return;
    }
    if (process.env.XOPILOT_SNIPPETS_ONLY) {
        await openModelCatalog(); await click('Подключить API');
        await input('.dialog input[placeholder="https://example.com/v1"]', `http://127.0.0.1:${server.address().port}/v1`);
        await input('.dialog input[placeholder="Идентификатор из каталога провайдера"]', 'interface-test');
        await click('Сохранить модель'); await close(); await close();
        await click('Агентность'); await click('Обычный чат');
        await input('#chat-prompt', 'Проверка редактируемого кода'); await click('Отправить сообщение');
        await until("return document.querySelectorAll('.chat-code-card').length===2;", 'Блоки не появились');
        await check('Неподдерживаемый Python не запускается', "const python=[...document.querySelectorAll('.chat-code-card')].find(x=>x.querySelector('.chat-code-language').textContent==='python');return python.querySelector('button').disabled && python.innerText.includes('нельзя запускать');");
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
        await check('При несохранённых правках нельзя запустить старую версию', `const card=${rhai};return card.querySelector('.chat-code-actions button').disabled&&card.innerText.includes('Сохранить и запустить');`);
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
        if (windowId) {
            resize(390); await wait(350);
            await check('Редактор кода помещается в узком окне', `const card=${rhai};return card.getBoundingClientRect().right<=innerWidth && card.scrollWidth<=card.clientWidth+1;`);
        }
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
        const saveApi = async (endpoint, name, key) => {
            await input('.dialog input[placeholder="https://example.com/v1"]', endpoint);
            await input('.dialog input[placeholder="Идентификатор из каталога провайдера"]', name);
            await input('.dialog input[type=password]', key);
            await click('Сохранить модель');
            await until("return document.querySelector('.dialog [role=status]')?.textContent==='Настройки модели сохранены';", 'Подключение не сохранилось');
        };
        await saveApi('https://openrouter.ai/api/v1', 'Beta API', 'fixture-beta');
        await click('Новое подключение');
        await check('Новое подключение не переносит ключ из предыдущего', "return document.querySelector('.dialog input[type=password]').value==='';");
        await saveApi('https://generativelanguage.googleapis.com/v1beta/openai', 'Alpha API', 'fixture-alpha');
        await close(); await click('API');
        await until("return document.querySelectorAll('.model-api-card').length===2;", 'Две API-модели не появились в каталоге');
        await check('API-модели показывают облако и провайдера, но не ключ', "return !!document.querySelector('.model-api-card svg') && document.querySelector('.model-library-list').innerText.includes('Google AI Studio') && !document.querySelector('.model-library-list').innerText.includes('fixture-');");
        await input('#model-search', 'openrouter');
        await click('Выбрать');
        await until("return document.querySelector('.model-api-card .button.primary')?.textContent==='Выбрана';", 'Сохранённая модель не выбрана');
        await close(); await wait(600); await stop(); await start();
        await openModelCatalog(); await click('API');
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
        await check('Активная модель отображается на кнопке и подсвечена в списке', "return document.querySelector('#composer-model-trigger .model-name').textContent==='Beta API' && !!document.querySelector('.quick-model-option[aria-pressed=true] > .material-icons');");
        await input('#quick-model-search', 'Google');
        await check('Выпадающий поиск фильтрует готовые модели по провайдеру', "const buttons=document.querySelectorAll('.quick-model-option');return buttons.length===1 && buttons[0].querySelector('strong').textContent==='Alpha API';");
        await click('Alpha API');
        await until("return !document.querySelector('#composer-model-menu') && document.querySelector('#composer-model-trigger .model-name').textContent==='Alpha API';", 'Название модели не обновилось');
        await check('Выбор модели не сбрасывает черновик', "return document.querySelector('#chat-prompt').value==='Черновик при смене модели';");
        await click('Выбор модели');
        await until("return document.querySelector('.quick-model-option[aria-pressed=true] strong')?.textContent==='Alpha API';", 'Новая активная модель не выделилась');
        await check('Список моделей остаётся внутри видимой области', "const r=document.querySelector('#composer-model-menu').getBoundingClientRect();return r.left>=0 && r.right<=innerWidth && r.top>=0 && r.bottom<=innerHeight;");
        await evaluate("setTimeout(()=>document.querySelector('#quick-model-search').dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true})),0);return true;");
        await until("return !document.querySelector('#composer-model-menu') && document.activeElement?.id==='composer-model-trigger';", 'Escape не вернул фокус кнопке модели');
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
        await check('Очистка поиска восстанавливает список настроек', "return document.querySelectorAll('.settings-overview button').length===10 && !document.querySelector('#settings-search-input').value;");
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
        await input('.dialog input[placeholder="https://example.com/v1"]', `http://127.0.0.1:${server.address().port}/v1`);
        await input('.dialog input[placeholder="Идентификатор из каталога провайдера"]', 'interface-test');
        await click('Сохранить модель');
        await until("return document.querySelector('.dialog [role=status]')?.textContent==='Настройки модели сохранены';", 'Подключение не сохранилось');
        await close(); await close();
        if (process.env.XOPILOT_COMPOSER_STATUS_ONLY) {
            await click('Агентность'); await click('Обычный чат');
            if (windowId) { resize(390); await wait(400); }
            await check('Пустой ввод показывает Live вместо отправки', "return !!document.querySelector('.composer-tools .live-toggle') && !document.querySelector('button[title=\"Отправить сообщение\"]');");
            await input('#chat-prompt', 'Проверка этапов ответа');
            await check('Черновик заменяет Live кнопкой отправки', "return !document.querySelector('.composer-tools .live-toggle') && !!document.querySelector('button[title=\"Отправить сообщение\"]');");
            await click('Отправить сообщение');
            await until("return !!document.querySelector('button[title=\"Остановить ответ\"]') && !document.querySelector('.composer-tools .live-toggle');", 'Во время ответа Live не заменена остановкой');
            await until("return document.querySelector('.agent-inline-label')?.textContent.includes('Жду ответ модели') && !document.querySelector('.reply-in-flight article');", 'Статус ожидания модели не виден');
            await until("return document.querySelector('.agent-inline-label')?.textContent.includes('Получаю ответ') && document.querySelector('.reply-in-flight article')?.textContent.includes('Начало ответа');", 'Первый SSE-фрагмент не обновил статус');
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
                    && context.includes('Лимит контекста: 1\u202f000\u202f000') && context.includes('Свободно до ответа: 999\u202f880') && context.includes('Клиент не задаёт резерв')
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
            await click('Мышление');
            await check('Для неизвестного провайдера нет имитации режима мышления', "const menu=document.querySelector('#reasoning-menu');return menu?.textContent.includes('ручной режим недоступен')&&!menu.querySelector('button[aria-pressed]');");
            await evaluate("setTimeout(()=>document.querySelector('#reasoning-trigger').click(),0);return true;");
            await until("return !document.querySelector('#reasoning-menu');", 'Меню мышления не закрылось');
            const reasoningTitle = await evaluate("return document.querySelector('#reasoning-trigger').title;");
            await check('Проверки ответа доступны в строке ввода', "return !!document.querySelector('.composer-tools #verification-trigger');");
            await click('Проверки ответа'); await click('3 прохода');
            await check('Число проверок меняется независимо от мышления', `return document.querySelector('#verification-trigger').title==='Проверки ответа: 3 прохода' && document.querySelector('#reasoning-trigger').title===${JSON.stringify(reasoningTitle)};`);
            await input('#chat-prompt', 'Проверка карточки размышления'); await click('Отправить сообщение');
            await until("return !!document.querySelector('.work-service-step[data-tool=work_step_v1][data-state=running]');", 'Проход проверки не начался');
            await until("return document.querySelectorAll('.work-service-step[data-tool=work_step_v1][data-state=completed] p').length===3 && !document.querySelector('button[title=\"Остановить ответ\"]');", 'Проверки не завершились', 20000);
            await check('Результаты проверок не выдаются за мышление', "const entry=document.querySelector('.work-service-step[data-tool=work_step_v1]');return !!entry && !entry.closest('.chat-work-log').open && entry.textContent.includes('Проверю данные') && !document.querySelector('.reasoning-trace');");
            await wait(450); await stop(); await start();
            await check('История этапов и число проверок пережили перезапуск', "return !!document.querySelector('.work-service-step[data-tool=work_step_v1]') && document.querySelector('#verification-trigger').title==='Проверки ответа: 3 прохода';");
            await click('Проверки ответа'); await click('Без проверок');
            await check('Ручные проверки можно выключить', "return document.querySelector('#verification-trigger').title==='Проверки ответа: Без проверок';");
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
    if (process.env.XOPILOT_CHAT_CONTROLS_ONLY) {
        await openModelCatalog(); await click('Подключить API');
        await input('.dialog input[placeholder="https://example.com/v1"]', `http://127.0.0.1:${server.address().port}/v1`);
        await input('.dialog input[placeholder="Идентификатор из каталога провайдера"]', 'interface-test');
        await click('Сохранить модель');
        await until("return document.querySelector('.dialog [role=status]')?.textContent==='Настройки модели сохранены';", 'Подключение не сохранилось');
        await close(); await close();
        await input('#chat-prompt', 'Проверка действий чата'); await click('Отправить сообщение');
        await until("return !!document.querySelector('.message.assistant') && !document.querySelector('button[title=\"Остановить ответ\"]');", 'Чат не получил ответ');
        await checkChatControls();
        await require('./check-ui-features.cjs').chatMenu({evaluate,wait,click,check,resize});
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
        await check('Live заменяет строку ввода и включает субтитры по умолчанию', `
            return getComputedStyle(document.getElementById('chat-prompt')).display==='none'
                && !!document.querySelector('.live-captions') && document.querySelector('.live-tool[aria-label="Субтитры"]').getAttribute('aria-pressed')==='true';
        `);
        await click('Субтитры');
        await check('Субтитры можно скрыть', "return !document.querySelector('.live-captions');");
        await click('Субтитры'); await click('Голос');
        await check('Голос в Live можно выключить без запуска микрофона', `
            return document.querySelector('.live-tool[aria-label="Голос"]').getAttribute('aria-pressed')==='false'
                && document.querySelector('.live-stage').textContent==='Микрофон выключен' && !!document.querySelector('.live-captions');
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
            const metrics=document.querySelector('.composer-generation-metrics');
            return !!code && code.textContent.includes('let value = 42;') && !code.textContent.includes(String.fromCharCode(96).repeat(3))
                && !!metrics && metrics.textContent.includes('ток.') && metrics.textContent.includes('ток/с');
        `);
        await evaluate("const summary=document.querySelector('.composer-generation-metrics summary');setTimeout(()=>summary.click(),0);return true;");
        await check('Контекстное окно показывает размер и заполнение из данных провайдера', `
            const metrics=document.querySelector('.composer-generation-metrics');
            const meter=metrics?.querySelector('.progress-track[role=progressbar]');
            return !!meter && metrics.open && Number(meter.getAttribute('aria-valuenow'))===128/8192*100
                && getComputedStyle(metrics.querySelector('summary')).listStyleType==='none'
                && metrics.querySelector('summary').innerText.includes('12,5 ток/с');
        `);
        screenshot('composer-context');
        console.log(`${results.length} проверок действий чата пройдено. Артефакты: ${root}`);
        return;
    }
    if (process.env.XOPILOT_CHAT_TEST_ONLY) {
        await openModelCatalog(); await click('Подключить API');
        await input('.dialog input[placeholder="https://example.com/v1"]', `http://127.0.0.1:${server.address().port}/v1`);
        await input('.dialog input[placeholder="Идентификатор из каталога провайдера"]', 'interface-test');
        await click('Сохранить модель'); await close(); await close();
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
    await click('Рабочие пространства'); await click('Новое пространство');
    await input('.dialog input:not([placeholder])', 'Проект UI-проверки');
    await input('.dialog textarea', 'Инструкции тестового проекта');
    await input('.dialog input[placeholder="/home/user/project"]', project);
    await close(); await click('Остаться'); await click('Сохранить проект');
    await click('Чаты');
    await click('Привязать текущий чат');
    await check('Привязка проекта обновляет заголовок чата', "return document.querySelector('.header-title').innerText.includes('Проект UI-проверки');");
    await click('Новый чат в проекте');
    await check('Новый чат сразу получает контекст проекта и чистый черновик', "return !document.querySelector('.dialog') && document.querySelector('.header-title').innerText.includes('Проект UI-проверки') && document.querySelector('#chat-prompt').value==='';");
    await click('Рабочие пространства'); await click('Проект UI-проверки');
    await click('Чаты');
    await evaluate("setTimeout(()=>document.querySelector('.workspaces-chat[aria-current=false]').click(),0);return true;");
    await until("return document.querySelector('#chat-prompt').value==='Черновик первого чата';", 'Старый черновик проекта не восстановлен');
    await click('Рабочие пространства'); await click('Проект UI-проверки');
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
    await check('Вне чата уведомление находится сверху справа, вне диалога', "const item=document.querySelector('.activity-corner .snackbar.error'),r=item?.getBoundingClientRect();return !!r&&!item.closest('.dialog')&&r.top<100&&r.right<=innerWidth&&r.left>innerWidth/2;");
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
    await input('.dialog input[placeholder="https://example.com/v1"]', `http://127.0.0.1:${server.address().port}/v1`);
    await input('.dialog input[placeholder="Идентификатор из каталога провайдера"]', 'interface-test');
    await click('Сохранить модель'); await close(); await close();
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
            await click('Открыть меню'); await click(section);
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
