// Описание: Целевые прогоны: snippets и model-catalog.
const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const replySeries = require('./reply_series.cjs');

module.exports = async function run(ctx) {
    const {
        root, server, requests, results, catalogLoads, getWindowId, modelDirectory,
        evaluate, until, click, input, check, close, screenshot, preview, menu,
        openModelCatalog, connectApi, selectCatalogModel, checkChatControls,
        start, stop, resize, wait,
    } = ctx;
    const windowId = getWindowId();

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
            await evaluate(`
                const card=${rhai}, label=${JSON.stringify(text)};
                const button=[...card.querySelectorAll('button,[role=button]')].find(x=>x.textContent.trim()===label || x.getAttribute('aria-label')===label);
                if(!button || button.disabled || !button.getClientRects().length) throw Error('Кнопка недоступна: '+label);
                button.scrollIntoView({block:'nearest'});
                const r=button.getBoundingClientRect();
                if(!button.contains(document.elementFromPoint(r.left+r.width/2,r.top+r.height/2))) throw Error('Кнопка перекрыта: '+label);
                setTimeout(()=>button.click(),0);return true;
            `);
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
        await check('При несохранённых правках нельзя запустить старую версию', `const card=${rhai};return ![...card.querySelectorAll('button:enabled')].some(b=>['Запустить','▶ Запустить'].includes(b.getAttribute('aria-label') || b.textContent.trim())) && card.innerText.includes('Сохранить и запустить');`);
        await evaluate("Object.defineProperty(navigator,'clipboard',{configurable:true,value:{writeText:async text=>{window.snippetCopy=text;}}});return true;");
        await within('Копировать код');
        await check('Копируется текущая правка до сохранения', "return window.snippetCopy==='print(42);';");
        await evaluate('delete navigator.clipboard;delete window.snippetCopy;return true;');
        await evaluate("setTimeout(()=>document.querySelector('.chat-code-input').dispatchEvent(new KeyboardEvent('keydown',{key:'s',code:'KeyS',ctrlKey:true,bubbles:true,cancelable:true})),0);return true;");
        await until(`return ${rhai}.querySelector('.chat-code-bar small')?.textContent==='Версия 1';`, 'Ctrl+S не сохранил код');
        await within('Закрыть редактор');
        await within('Свернуть код');
        await check('В свёрнутом блоке нельзя случайно запустить код', `return !${rhai}.querySelector('.chat-code-actions,.chat-code-source');`);
        await within('Развернуть код'); await within('Запустить');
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
        await check('Все действия доступны сразу без горизонтальной прокрутки карточки шириной 320px', `
            const c=${rhai}, r=c.getBoundingClientRect(), actions=c.querySelector('.chat-code-actions');
            const buttons=[...c.querySelectorAll('.chat-code-bar button')];
            return actions.scrollWidth<=actions.clientWidth+1 && r.width<=321 &&
                ['В Canvas','Копировать код','История версий','Исправить с ИИ','Закрыть редактор'].every(name=>buttons.some(b=>b.getAttribute('aria-label')===name)) &&
                [...buttons,...c.querySelectorAll('.snippet-fields textarea')].every(b=>{
                    const bounds=b.getBoundingClientRect();
                    return bounds.width>0 && bounds.left>=r.left-1 && bounds.right<=r.right+1;
                });
        `);
        await input('.chat-code-card:has(.chat-code-input) .snippet-fields textarea:first-of-type','example');
        await input('.chat-code-card:has(.chat-code-input) .snippet-fields label:last-child textarea','42');
        await input('.chat-code-input','print(argv[0] + stdin);');
        await within('Сохранить и запустить');
        await until(`return ${rhai}.querySelector('.chat-code-result pre')?.textContent.trim()==='example42';`, 'Не переданы аргументы и ввод');
        await evaluate(`${rhai}.style.maxWidth='';return true;`);
        if (windowId) {
            resize(390); await wait(350);
            await check('Редактор кода использует всю ширину реплики в узком окне', `
                const card=${rhai}, rect=card.getBoundingClientRect();
                return rect.right<=innerWidth && Math.abs(rect.left-(innerWidth-rect.right))<=6 &&
                    card.scrollWidth<=card.clientWidth+1 && rect.width>=innerWidth-56;
            `);
        }
        await input('.chat-code-input','print(73);');
        await evaluate(`${rhai}.scrollIntoView({block:'start'});return true;`);
        screenshot('snippet-editor');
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
        return true;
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
        const verifyJump = async (selector, label) => {
            await evaluate(`const list=document.querySelector('${selector}');list.scrollTop=0;return true;`);
            await until(`return !!document.querySelector('${selector} [aria-posinset="1"]');`, 'Не вернулась первая строка');
            await evaluate(`const list=document.querySelector('${selector}');list.scrollTop=list.scrollHeight;return true;`);
            // Папки с одинаковым адресом сортируются по ID подключения. После Extra 319
            // в каталоге может находиться ещё одна папка.
            await until(`const list=document.querySelector('${selector}');return list.textContent.includes('Extra 319');`, 'Не показан конец списка');
            // Дождаться следующего scroll, если движок скорректировал смещение при замене строк.
            await wait(180);
            await check(label, `
                const list=document.querySelector('${selector}'), last=list.querySelector('[role=listitem]:last-child');
                const bounds=list.getBoundingClientRect(), row=last.getBoundingClientRect();
                return list.textContent.includes('Extra 319') && list.scrollTop>0
                    && Math.abs(list.scrollHeight-list.clientHeight-list.scrollTop)<2
                    && row.top>=bounds.top && row.bottom<=bounds.bottom+1
                    && last.getAttribute('aria-posinset')===last.getAttribute('aria-setsize')
                    && list.querySelectorAll('[role=listitem]').length<20;
            `);
        };
        await verifyJump('.model-library .virtual-model-list', 'Каталог удерживает последнюю строку при резком переходе');
        await close(); await click('Выбор модели');
        await until(`return !!document.querySelector('#composer-model-menu [data-model-count="322"]');`, 'Быстрый выбор не обновился');
        await verifyJump('#composer-model-menu .virtual-model-list', 'Последняя модель доступна и в быстром выборе');
        assert.equal(catalogLoads.get('/beta/v1/models'), 2, 'Обновление делает один запрос каталога');
        console.log(`${results.length} проверок каталога и быстрого выбора пройдено. Артефакты: ${root}`);
        return true;
    }
    return false;
};
