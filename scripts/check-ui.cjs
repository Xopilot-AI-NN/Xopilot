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
const binary = path.join(repository, 'target/dx/xopilot/debug/linux/app/xopilot');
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
        connection.setTimeout(10000, () => { connection.destroy(); reject(Error('Нет ответа WebKit')); });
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
    requests.push(JSON.parse(body));
    const message=JSON.parse(body);
    const system=message.messages[0]?.content || '';
    const jsonReply=content=>{response.writeHead(200,{'Content-Type':'application/json'});response.end(JSON.stringify({choices:[{message:{content}}]}));};
    if(await replySeries.mock(system,message.messages,jsonReply))return;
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
    if (process.env.XOPILOT_MODEL_CATALOG_ONLY) {
        await click('Выбор модели');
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
        await click('Выбор модели'); await click('API');
        await until("return document.querySelectorAll('.model-api-card').length===2;", 'Сохранённые модели не восстановились');
        await check('После перезапуска сохраняется список и активный API', "return [...document.querySelectorAll('.model-api-card')].some(card=>card.innerText.includes('Beta API')&&card.querySelector('.button.primary').textContent==='Выбрана');");
        if (windowId) {
            resize(390); await wait(350);
            await check('Каталог моделей помещается в узком окне', "return [...document.querySelectorAll('.model-library-toolbar,.model-card')].every(node=>node.scrollWidth<=node.clientWidth+1&&node.getBoundingClientRect().right<=innerWidth);");
        }
        console.log(`${results.length} проверок каталога пройдено. Артефакты: ${root}`);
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
    if (process.env.XOPILOT_CHAT_CONTROLS_ONLY) {
        await click('Выбор модели'); await click('Подключить API');
        await input('.dialog input[placeholder="https://example.com/v1"]', `http://127.0.0.1:${server.address().port}/v1`);
        await input('.dialog input[placeholder="Идентификатор из каталога провайдера"]', 'interface-test');
        await click('Сохранить модель'); await close(); await close();
        await input('#chat-prompt', 'Проверка действий чата'); await click('Отправить сообщение');
        await until("return !!document.querySelector('.message.assistant') && !document.querySelector('button[title=\"Остановить ответ\"]');", 'Чат не получил ответ');
        await checkChatControls();
        await require('./check-ui-features.cjs').chatMenu({evaluate,wait,click,check,resize});
        console.log(`${results.length} проверок действий чата пройдено. Артефакты: ${root}`);
        return;
    }
    if (process.env.XOPILOT_CHAT_TEST_ONLY) {
        await click('Выбор модели'); await click('Подключить API');
        await input('.dialog input[placeholder="https://example.com/v1"]', `http://127.0.0.1:${server.address().port}/v1`);
        await input('.dialog input[placeholder="Идентификатор из каталога провайдера"]', 'interface-test');
        await click('Сохранить модель'); await close(); await close();
        await replySeries.run({evaluate,wait,click,input,check,until,start,stop,requests});
        console.log('Сценарии серии реплик пройдены');
        return;
    }
    await input('#chat-prompt', 'Черновик первого чата');
    await click('Открыть меню');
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
            await evaluate("setTimeout(()=>document.querySelector('.dialog-account').focus({preventScroll:true}),0);return true;");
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
    await click('Привязать текущий чат');
    await check('Привязка проекта обновляет заголовок чата', "return document.querySelector('.header-title').innerText.includes('Проект UI-проверки');");
    await click('Новый чат в проекте');
    await check('Новый чат сразу получает контекст проекта и чистый черновик', "return !document.querySelector('.dialog') && document.querySelector('.header-title').innerText.includes('Проект UI-проверки') && document.querySelector('#chat-prompt').value==='';");
    await click('Рабочие пространства'); await click('Проект UI-проверки');
    await evaluate("setTimeout(()=>document.querySelector('.workspaces-chat[aria-current=false]').click(),0);return true;");
    await until("return document.querySelector('#chat-prompt').value==='Черновик первого чата';", 'Старый черновик проекта не восстановлен');
    await click('Рабочие пространства'); await click('Проект UI-проверки');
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
    await click('Выбор модели'); await click('Подключить API');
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
    await check('Очередь запускается после первого ответа', "return document.querySelectorAll('.message.assistant').length === 2;");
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
        await evaluate("setTimeout(()=>document.querySelector('.dialog-account').focus({preventScroll:true}),0);return true;");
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
