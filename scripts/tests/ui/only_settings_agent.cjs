// Описание: Целевые прогоны: memory, settings-search, offline, profile, agent-activity, cancel.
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
        return true;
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
        return true;
    }
    if (process.env.XOPILOT_OFFLINE_TEST_ONLY) {
        await until("return !!document.querySelector('.chat-welcome .primary');", 'Не появилось приглашение выбрать модель');
        await check('Подпись выбора модели помещается в строку ввода', `
            const label=document.querySelector('.model-name');
            return label.clientWidth>0 && label.scrollWidth<=label.clientWidth;
        `);
        if (windowId) { resize(390); await wait(400); }
        await check('Оба действия первого запуска видны между заголовком и вводом', `
            const actions=document.querySelectorAll('.chat-welcome button');
            const header=document.querySelector('.chat-header').getBoundingClientRect();
            const composer=document.querySelector('.composer').getBoundingClientRect();
            return actions.length===2 && [...actions].every(button=>{
                const r=button.getBoundingClientRect();
                return r.left>=0 && r.right<=innerWidth && r.top>=header.bottom && r.bottom<=composer.top
                    && button.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2));
            });
        `);
        screenshot('first-launch');
        const baseHeight = await evaluate("return document.querySelector('#chat-prompt').clientHeight;");
        await input('#chat-prompt', 'Строка\n'.repeat(16));
        await until(`const field=document.querySelector('#chat-prompt');
            return field.clientHeight>${baseHeight} && field.scrollHeight>field.clientHeight;`,
            'Поле не выросло до ограничения высоты');
        await input('#chat-prompt', 'Мой вопрос');
        await until(`return document.querySelector('#chat-prompt').clientHeight===${baseHeight};`,
            'После сокращения текста ввод остался растянутым');
        await click('Выбрать модель');
        await until("return !!document.querySelector('.model-library #model-search');", 'Не открылся каталог моделей');
        await close();
        await click('Подключить API');
        await until("return !!document.querySelector('.api-settings');", 'Не открылись подключения');
        await close();
        await check('После обоих переходов остаётся черновик', "return document.querySelector('#chat-prompt').value==='Мой вопрос';");
        assert.equal(requests.length, 0, 'Выбор способа подключения не должен отправлять черновик');
        await input('#chat-prompt', '');
        if (windowId) { resize(1000); await wait(400); }
        await require('./offline.cjs')(require('./client.cjs')(evaluate,results));
        console.log(`${results.length} офлайн-проверок пройдено. Артефакты: ${root}`);
        return true;
    }
    if (process.env.XOPILOT_PROFILE_TEST_ONLY) {
        await click('Настройки'); await click('Персонализация');
        await click('Тема оформления'); await click('Лес'); await close();
        await require('../check-ui-features.cjs').profile({evaluate,wait,click,input,close,check,until,resize,requests,screenshot});
        console.log(`${results.length} проверок профиля пройдено. Артефакты: ${root}`);
        return true;
    }
    if (process.env.XOPILOT_AGENT_ACTIVITY_ONLY) {
        await openModelCatalog(); await click('Подключить API');
        await connectApi(`http://127.0.0.1:${server.address().port}/v1`);
        await selectCatalogModel('interface-test');
        if (process.env.XOPILOT_COMPOSER_STATUS_ONLY) {
            await click('Агентность'); await click('Обычный чат');
            if (windowId) { resize(390); await wait(400); }
            await check('В новом чате с моделью доступны шаблоны, Canvas и таймер', `
                const buttons=[...document.querySelectorAll('.chat-welcome button')];
                return buttons.length===3 && buttons.every(button=>{
                    const r=button.getBoundingClientRect();
                    return r.left>=0 && r.right<=innerWidth && button.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2));
                });
            `);
            screenshot('new-chat-tools');
            await click('Шаблоны');
            await until("return document.querySelector('#dialog-title')?.textContent==='Мои шаблоны';", 'Не открылись шаблоны');
            await close();
            await check('Пустой ввод показывает Live вместо отправки', "return !!document.querySelector('.composer-tools .live-toggle') && !document.querySelector('button[title=\"Отправить сообщение\"]');");
            await input('#chat-prompt', 'Проверка этапов ответа');
            await check('Черновик заменяет Live кнопкой отправки', "return !document.querySelector('.composer-tools .live-toggle') && !!document.querySelector('button[title=\"Отправить сообщение\"]');");
            await click('Отправить сообщение');
            await until("return !!document.querySelector('button[title=\"Остановить ответ\"]') && !document.querySelector('.composer-tools .live-toggle');", 'Во время ответа Live не заменена остановкой');
            await until("return document.querySelector('.agent-inline-label')?.textContent==='Подключение · жду ответ модели…' && !document.querySelector('.reply-in-flight article');", 'Статус ожидания модели не виден');
            await until("return document.querySelector('.agent-inline-label')?.textContent.includes('Получаю ответ') && document.querySelector('.reply-in-flight article')?.textContent.trim()==='Начало ответа.';", 'Первый SSE-фрагмент не обновил статус');
            await check('Индикатор набора встроен в последнюю строку и учитывает ограничение движения', `
                const end=document.querySelector('[data-reply-tail] > p:last-child');
                const reduced=matchMedia('(prefers-reduced-motion: reduce)').matches;
                return !!end && getComputedStyle(end,'::after').animationName===(reduced?'none':'reply-tail-glimmer')
                    && !document.querySelector('#chat-reply-effects');`);
            await check('Поток виден до завершения запроса', "return document.querySelector('.agent-inline-label')?.dataset.working==='true' && !!document.querySelector('.work-service-step[data-tool=model_step_v1][data-state=running]') && !document.querySelector('.reasoning-trace');");
            if (windowId) await check('Узкая шапка показывает итог и хранит разбивку в доступном описании', `
                const summary=document.querySelector('.chat-generation-metrics summary');
                return innerWidth===390 && !summary.innerText.includes('+') && summary.getAttribute('aria-label').includes('+');
            `);
            await check('В обычном чате один компактный статус с таймером и доступом к шагам', `
                const log=document.querySelector('.reply-progress:not([open])');
                const clock=log?.querySelector('summary .reply-clock');
                return !!clock && log.getBoundingClientRect().height <= 44
                    && !document.querySelector('.work-active-bar, .chat-request-status, .reply-in-flight .reply-clock');
            `);
            screenshot('chat-stream-status');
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
            await require('./pc_access.cjs')({root,click,input,check,until,requests,start,stop,resize:windowId ? resize : null,wait,screenshot});
        } else if (process.env.XOPILOT_ADAPTIVE_AGENT_ONLY) {
            await require('./agent_modes.cjs')({evaluate,click,input,check,until,screenshot,start,stop,resize:windowId ? resize : null,wait});
        } else {
            await require('../check-ui-features.cjs').agentActivity({root,evaluate,wait,click,input,close,check,until,screenshot});
        }
        console.log(`${results.length} проверок агента. Артефакты: ${root}`);
        return true;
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
        return true;
    }
    return false;
};
