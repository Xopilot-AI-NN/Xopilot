// Описание: Целевые прогоны: chat-controls и chat-test.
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

    if (process.env.XOPILOT_TIMER_ONLY) {
        await openModelCatalog(); await click('Подключить API');
        await connectApi(`http://127.0.0.1:${server.address().port}/v1`);
        await selectCatalogModel('interface-test');
        await input('#chat-prompt', 'Черновик');
        await menu(); await click('Таймер ИИ');
        await check('Таймер копирует черновик', "return document.querySelector('#timer-prompt').value==='Черновик'");
        await input('#timer-unit', '1'); await input('#timer-amount', '0');
        await check('Нулевой интервал запрещён', "return document.querySelector('.prompt-timer .primary').disabled");
        await input('#timer-amount', '3');
        await input('#timer-prompt', 'Пропустить этот запрос');
        await click('Запланировать');
        await click('Запланированные запросы'); await click('Отменить таймер');
        await input('#timer-prompt', 'Задача нового режима про облака');
        await click('Запланировать');
        assert.equal(requests.length, 0);
        await until("return !!document.querySelector('.message.assistant') && !document.querySelector('button[title=\"Остановить ответ\"]')", 'Нет ответа по таймеру', 16000);
        await check('Таймер отправляет ровно один запрос и сохраняет черновик', `
            const sent = document.querySelectorAll('.message.user');
            return sent.length===1 && sent[0].innerText.includes('про облака')
                && document.querySelector('#chat-prompt').value==='Черновик'
                && !document.querySelector('.timer-badge');`);
        assert(!JSON.stringify(requests).includes('Пропустить этот запрос'));
        await evaluate("document.querySelector('.message.assistant .message-action-menu button').click();return true");
        await click('Запланировать запрос');
        await check('Ответ модели можно проверить до отправки', "return document.querySelector('#timer-prompt').value==='Ответ расширенного режима'");
        await input('#timer-prompt', 'Задача нового режима для исходного чата');
        await input('#timer-amount', '4');
        await click('Запланировать');
        await click('Новый чат');
        await until("return !document.querySelector('.message.user')", 'Нет нового чата');
        await until("return !document.querySelector('.timer-badge')", 'Таймер не сработал');
        await wait(1500);
        assert(requests.some(r => JSON.stringify(r.messages).includes('для исходного чата')));
        await check('При смене чата таймер остаётся у исходного диалога', "return !document.querySelector('.message.user')");
        // Even with no messages or draft, a scheduled chat has an owner.
        await input('#chat-prompt', '');
        const original = await evaluate("return document.querySelector('.recent-chat.active').id");
        await menu(); await click('Таймер ИИ');
        await input('#timer-unit', '1'); await input('#timer-amount', '8');
        await input('#timer-prompt', 'Не отправлять после удаления');
        await click('Запланировать');
        const due = Date.now() + 8500;
        await click('Новый чат');
        await until(`return document.querySelector('.recent-chat.active')?.id !== ${JSON.stringify(original)}
            && document.querySelector('.recent-chat.active') && !!document.querySelector('.timer-badge')`,
            'Пустой чат с таймером использован повторно');
        await click('Открыть меню');
        await until("return !!document.querySelector('.drawer-layer.open')", 'Меню не открылось');
        await evaluate(`document.getElementById(${JSON.stringify(original)}).click();return true`);
        await until(`return document.querySelector('.recent-chat.active')?.id === ${JSON.stringify(original)}
            && !document.querySelector('.drawer-layer.open')`, 'Чат с таймером не открылся');
        await menu(); await click('Удалить чат'); await click('Удалить');
        await until("return !document.querySelector('.timer-badge') && !document.querySelector('[role=alertdialog]')", 'Остался таймер удалённого чата');
        await wait(Math.max(0, due - Date.now()));
        assert(!JSON.stringify(requests).includes('Не отправлять после удаления'));
        await check('Удаление чата убирает таймер и не запускает ответ в пустом чате',
            "return !document.querySelector('.message.user, .snackbar.error')");
        return true;
    }

    if (process.env.XOPILOT_CHAT_CONTROLS_ONLY) {
        await openModelCatalog(); await click('Подключить API');
        await connectApi(`http://127.0.0.1:${server.address().port}/v1`);
        await selectCatalogModel('interface-test');
        await input('#chat-prompt', 'Проверка действий чата'); await click('Отправить сообщение');
        await until("return !!document.querySelector('.message.assistant') && !document.querySelector('button[title=\"Остановить ответ\"]');", 'Чат не получил ответ');
        await checkChatControls();
        await require('../check-ui-features.cjs').chatMenu({evaluate,wait,click,check,until,resize});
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
        return true;
    }
    if (process.env.XOPILOT_CHAT_TEST_ONLY) {
        await openModelCatalog(); await click('Подключить API');
        await connectApi(`http://127.0.0.1:${server.address().port}/v1`);
        await selectCatalogModel('interface-test');
        await replySeries.run({evaluate,wait,click,input,check,until,start,stop,requests,screenshot,resize:windowId ? resize : null});
        console.log('Сценарии серии реплик пройдены');
        return true;
    }
    return false;
};
