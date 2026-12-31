// Описание: Целевые прогоны: canvas-stream, pins, navigation, requests, project-code, workspace-runtime, desktop-features.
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
        return true;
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
        return true;
    }
    if (process.env.XOPILOT_NAVIGATION_UI_ONLY) {
        await check('Фон виден под чатом, при отключении возвращается заливка', `
            const layout = document.querySelector('.app > .layout');
            const chat = layout.querySelector('main.main');
            const color = () => getComputedStyle(chat).backgroundColor;
            const original = color();
            const layer = document.createElement('div');
            layer.className = 'custom-background-layer';
            layout.before(layer);
            let transparent;
            try {
                transparent = color() === 'rgba(0, 0, 0, 0)';
            } finally {
                layer.remove();
            }
            return transparent && color() === original && original !== 'rgba(0, 0, 0, 0)';
        `);
        await openModelCatalog(); await click("Подключить API");
        await connectApi(`http://127.0.0.1:${server.address().port}/v1`);
        await selectCatalogModel("interface-test");
        await click('Настройки');
        await click('Персонализация');
        await click('Язык интерфейса');
        await click('English');
        await until("return document.querySelector('#dialog-title').textContent==='Personalization';", 'Не сменился язык окна');
        await check('Интерфейс переключился на английский без отдельной настройки языка ИИ', "return !document.querySelector('#language-choice') && document.querySelector('#chat-prompt').placeholder==='Write a message…';");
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
        await check('Android — профиль закреплён внизу при короткой и длинной истории', `
            const host = document.createElement('div');
            host.className = 'app';
            host.dataset.platform = host.dataset.os = 'android';
            host.style.cssText = 'position:fixed;left:-500px;width:390px;visibility:hidden';
            const drawer = document.querySelector('.drawer-layer.open .drawer').cloneNode(true);
            host.append(drawer);
            document.body.append(host);
            try {
                const list = drawer.querySelector('.recent-chats');
                const row = list.querySelector('.recent-chat-row');
                const footer = drawer.querySelector('.drawer-account-row');
                const pinned = () => Math.abs(drawer.clientHeight - footer.offsetTop -
                    footer.offsetHeight - parseFloat(getComputedStyle(drawer).paddingBottom)) <= 1;
                host.style.height = '840px';
                if (!pinned()) return false;
                for (let i = 0; i < 24; i++) list.append(row.cloneNode(true));
                host.style.height = '390px';
                list.scrollTop = list.scrollHeight;
                return pinned() && list.scrollTop > 0 && drawer.scrollHeight <= drawer.clientHeight;
            } finally {
                host.remove();
            }
        `);
        await until("return !document.querySelector('.recent-chats').getAnimations().length;", 'Список чатов не завершил появление');
        await check('Чат и его действия доступны отдельными кнопками', `
            const row=document.querySelector('.recent-chat-row');
            const open=row.querySelector('button.recent-chat'), more=row.querySelector('button.recent-chat-more');
            const bounds=more.getBoundingClientRect();
            return !open.contains(more) && !open.hasAttribute('aria-haspopup') &&
                more.tabIndex===0 && more.getAttribute('aria-label').includes(open.querySelector('strong').innerText) &&
                bounds.width>=38 && bounds.height>=38 && bounds.left>=open.getBoundingClientRect().right-1 &&
                row.scrollWidth<=row.clientWidth;
        `);
        screenshot('drawer-chats');
        const actionsOpen = "return !!document.querySelector('#drawer-chat-actions') && document.querySelector('.recent-chat-more').getAttribute('aria-expanded')==='true';";
        await click('Действия чата');
        await until(actionsOpen, 'Многоточие не открыло меню чата');
        await click('Удалить чат');
        await click('Отмена');
        await check('Отмена удаления оставляет чат в открытом меню', "return !!document.querySelector('.drawer-layer.open .recent-chat') && !document.querySelector('#drawer-chat-actions');");
        await evaluate(`const row=document.querySelector('.recent-chat'); row.focus();
            setTimeout(()=>row.dispatchEvent(new KeyboardEvent('keydown',{key:'F10',code:'F10',shiftKey:true,bubbles:true,cancelable:true})),0);return true;`);
        await until(actionsOpen, 'Shift+F10 не открыл меню чата');
        await until("return !!document.activeElement.closest('#drawer-chat-actions');", 'Меню действий не получило фокус');
        await evaluate("setTimeout(()=>document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true})),0);return true;");
        await until("return !document.querySelector('#drawer-chat-actions') && document.activeElement.matches('.recent-chat-more');", 'Escape не вернул фокус кнопке действий');
        await evaluate("setTimeout(()=>document.querySelector('.recent-chat').dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,button:2})),0);return true;");
        await until(actionsOpen, 'Правый клик не открыл меню чата');
        await click('Редактировать чат');
        await click('Отмена');
        await click('Открыть меню');
        await until("return document.activeElement.classList.contains('drawer');", 'Меню не открылось повторно');
        await evaluate(`const row=document.querySelector('.recent-chat');
            setTimeout(()=>row.dispatchEvent(new PointerEvent('pointerdown',{pointerType:'touch',bubbles:true})),0);return true;`);
        await until(actionsOpen, 'Долгое нажатие не открыло меню чата');
        await evaluate(`const row=document.querySelector('.recent-chat');
            row.dispatchEvent(new PointerEvent('pointerup',{pointerType:'touch',bubbles:true}));row.click();return true;`);
        await check('После долгого нажатия меню не закрывается случайным кликом', actionsOpen);
        await click('Открыть');
        await check('Выбор чата закрывает оба меню', "return !document.querySelector('.drawer-layer.open, .floating-menu, .chat-edit-dialog');");
        await click('Открыть меню');
        await until("return document.activeElement.classList.contains('drawer');", 'Меню не открылось для перехода в чат');
        await evaluate("setTimeout(()=>document.querySelector('.recent-chat').click(),0);return true;");
        await until("return !document.querySelector('.drawer-layer.open, .floating-menu');", 'Клик по названию не открыл чат напрямую');
        console.log(`${results.length} проверок навигации. Артефакты: ${root}`);
        return true;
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
        await check('Обычный чат не показывает разрешения адаптивного агента', "return document.querySelectorAll('#agent-mode-menu .agent-mode-group').length===1 && document.querySelector('#agent-mode-menu [aria-pressed=true]')?.textContent.includes('Обычный чат');");
        await click('Адаптивный агент');
        await click('Агентность');
        await check('Меню агентности группирует режимы и отмечает текущий', "return document.querySelectorAll('#agent-mode-menu .agent-mode-group').length===2 && document.querySelectorAll('#agent-mode-menu [aria-pressed=true]').length===2;");
        screenshot('agent-menu');
        await click('Безопасный режим'); await click('Агентность');
        await until("return document.querySelector('#agent-mode-menu [aria-label=\"Разрешения\"] button[aria-pressed=\"true\"]')?.textContent.includes('Безопасный режим');", 'Безопасный режим разрешений не включился');
        await click('Адаптивный агент');
        await input('#chat-prompt', 'Создай Canvas для проверки'); await click('Отправить сообщение');
        await until("return document.querySelector('#chat-approval-title')?.textContent==='Создание Canvas';", 'Не показано подтверждение записи');
        await check('Безопасный режим показывает название и код до записи Canvas', `
            const details=document.querySelector('.chat-approval .approval-details')?.textContent;
            return details.includes('Rhai UI') && details.includes('print(7);')
                && !document.querySelector('[data-tool=create_canvas][data-state=completed]')
                && ![...document.querySelectorAll('.action-canvas-link')].some(button=>button.textContent.includes('Rhai UI'));
        `);
        await click('Разрешить действие');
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
        await check('Новый чат запускается из проекта, разделы и обзор доступны рядом', `
            const tabs = [...document.querySelectorAll('.workspaces-sections button')];
            return document.querySelector('.workspaces-start .primary')?.innerText.includes('Новый чат в проекте') &&
                tabs.length === 4 && ['Обзор','Чаты','Файлы','Настройки'].every((name,i)=>tabs[i].innerText.includes(name)) &&
                tabs[0].getAttribute('aria-pressed') === 'true' &&
                document.querySelector('.workspaces-overview-grid')?.innerText.includes('Инструкции для модели');
        `);
        screenshot('workspace');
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
        return true;
    }
    if (process.env.XOPILOT_PROJECT_CODE_ONLY) {
        await click('Открыть меню'); await click('Рабочие пространства'); await click('Все проекты');
        await click('Новое пространство');
        await input('.workspaces-form input[required]', 'Без папки');
        await click('Создать пространство');
        await click('Настройки');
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
        return true;
    }
    if (process.env.XOPILOT_WORKSPACE_RUNTIME_ONLY) {
        await require('./workspace_runtime.cjs')({root, evaluate, until, click, input, check});
        console.log(`${results.length} проверок Workspace Runtime. Артефакты: ${root}`);
        return true;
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
        return true;
    }
    return false;
};
