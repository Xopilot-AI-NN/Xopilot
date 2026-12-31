const assert = require('node:assert/strict');

const unit = 'как запустить тест на unit2?';
const topic = 'Как собрать проект на Linux?';
const obsolete = 'Как включить обработку видео?';
const multi = 'Дай три разных совета для тестов';
const background = 'Подготовь два пункта в первом чате';
const code = 'Покажи полный пример на Rhai';
const question = 'Сколько дней в феврале?';
const first = 'Начни с запуска unit2.';
const revised = 'Для unit2 выбери режим CPU.';
const held = 'Задача со стримингом';
const note1 = 'Используй CPU';
const note2 = 'Проверь второй шаг';
const interrupt = 'Задача для остановки';
const disconnect = 'Задача для обрыва';
const queued = 'Ожидающее уточнение';
let releaseDraft;
let draftStarted;
let releaseStream;

function holdDraft(timeout = 6000) {
    draftStarted = true;
    return new Promise(resolve => {
        const timer = setTimeout(resolve, timeout);
        releaseDraft = () => { clearTimeout(timer); resolve(); };
    });
}

// Контролируем момент ответа API: пользователь успевает отправить уточнение, пока модель готовит черновик.
async function mock(system, messages, reply, response) {
    const input = messages.filter(message => message.role === 'user').at(-1)?.content;
    if ([held, interrupt, disconnect].includes(input)) {
        response.writeHead(200, {'Content-Type': 'text/event-stream'});
        const send = delta => response.write(`data: ${JSON.stringify({choices: [{delta}]})}\n\n`);
        send({reasoning_content: 'Приватный текст 1', reasoning: 'Приватный текст 2',
            reasoning_details: [
                {type: 'reasoning.text', text: 'Приватный текст 3'},
                {type: 'reasoning.summary', summary: '**Проверка условий**\n\nПроверяю условия. '},
            ]});
        send({reasoning_summary: 'Сверяю ограничения.'});
        if (input !== held) send({content: 'Доступный фрагмент.'});
        await new Promise(resolve => {
            releaseStream = resolve;
            response.once('close', resolve);
        });
        if (response.destroyed) return true;
        if (input === disconnect) {
            response.end();
        } else {
            send({content: 'Предварительный ответ.'});
            response.end('data: [DONE]\n\n');
        }
        return true;
    }
    if (system.includes('дополнительные реплики ИИ в мессенджере')) {
        const context = JSON.parse(input.split('\n', 1)[0]);
        const batch = (...replies) => reply(JSON.stringify({replies}));
        const request = context.request?.text;
        const last = context.visible_history.at(-1)?.text;
        if (request === background) {
            assert.equal(last, 'Первый пункт.');
            batch('Второй пункт.');
            return true;
        }
        if (request === multi) {
            assert.equal(last, 'Первый совет.');
            batch('Второй совет.', 'Третий совет.');
            return true;
        }
        if (request === code) {
            batch('Продолжение примера.\n\n```rhai\n}\n```');
            return true;
        }
        if ([unit, topic, obsolete].includes(request) && !context.draft && context.incoming.length === 0 &&
            [first, 'Сначала установи зависимости.', 'Проверь формат ролика.'].includes(last)) {
            await holdDraft(request === topic ? 15000 : 6000);
            const text = request === unit ? 'Для ускорения выбери CUDA.' :
                request === topic ? 'Для сборки проверь журнал компилятора.' : 'Загрузи видео.';
            if (!response.destroyed) batch(text);
            return true;
        }
        batch();
        return true;
    }
    if (input === background) {
        await holdDraft();
        if (!response.destroyed) reply('Первый пункт.');
        return true;
    }
    const answers = new Map([
        [unit, first], [topic, 'Сначала установи зависимости.'], [obsolete, 'Проверь формат ролика.'],
        [multi, 'Первый совет.'], [question, 'В невисокосный год — 28.'],
        [code, 'Пример:\n\n```rhai\nlet age = 30;\nprint(age);\n```'],
        ['только на CPU', revised], [note2, 'Оба уточнения учтены.'],
        [queued, 'Очередь продолжена.'],
        ['Отмена, видео больше не нужно.', 'Хорошо, остановимся.'],
        ['Повторная проверка\nОтвет на сообщение:\nНачни с запуска unit2.', 'Понял ссылку.'],
    ]);
    if (!answers.has(input)) return false;
    reply(answers.get(input));
    return true;
}

async function run({evaluate, wait, click, input, check, until, start, stop, requests, screenshot, resize}) {
    async function send(text) {
        await input('#chat-prompt', text);
        try {
            await click('Отправить сообщение');
        } catch (error) {
            const ui = await evaluate("return {value:document.querySelector('#chat-prompt')?.value, title:document.querySelector('.header-title')?.innerText, buttons:[...document.querySelectorAll('.composer-tools button')].map(x=>[x.title,x.disabled]), popup: document.querySelector('.floating-menu')?.innerText};");
            throw Error(`Отправка «${text}»: ${error.message}; ${JSON.stringify(ui)}`);
        }
    }
    const idle = () => until(
        'return !document.querySelector(\'button[title="Остановить ответ"]\');',
        'Серия реплик не завершилась',
    );
    const replies = () => evaluate("return [...document.querySelectorAll('.message-turn .assistant:not([aria-live]) .message-bubble')].reverse().map(x=>x.innerText);");
    const freshChat = async () => {
        await click('Открыть меню');
        await click('Новый чат');
        await until("return document.querySelector('.header-title strong')?.innerText==='Новый чат' && !document.querySelector('.message-turn') && document.querySelector('.drawer-layer').inert;", 'Новый чат не открылся');
    };
    async function whileDraft(request, followUp) {
        draftStarted = false;
        await send(request);
        for (let attempt = 0; !draftStarted && attempt < 75; attempt++) await wait(40);
        assert(draftStarted, 'Модель не начала готовить отдельную реплику');
        await check('Статус реплик отдельно от закрытого журнала', "return [...document.querySelectorAll('.chat-request-status')].some(node=>node.textContent.includes('Готовятся дополнительные реплики')) && document.querySelector('.chat-work-log:not([open])') && !document.querySelector('.chat-work-log .agent-inline-label');");
        const nextStart = requests.length;
        try {
            await send(followUp);
            const saved = `return document.querySelector('.message-turn .user .message-bubble')?.innerText === ${JSON.stringify(followUp)} &&
                document.querySelector('#chat-prompt').value === '';`;
            await until(saved, 'Уточнение не сохранилось до завершения черновика', 2000);
            await check('Реплика записана, пока готовится черновик: ' + followUp, saved);
            const startedNext = () => requests.slice(nextStart)
                .some(request => request.messages.at(-1)?.content === followUp);
            for (let attempt = 0; !startedNext() && attempt < 40; attempt++) await wait(40);
            assert(startedNext(), 'Новый запрос не должен ждать окончания отменённого черновика');
        } finally {
            releaseDraft();
        }
        await idle();
    }

    await send('Одиночный потоковый ответ');
    await until("return document.querySelector('.message.assistant[aria-live]')?.innerText.includes('Потоковый ответ');",
        'Первый SSE-фрагмент не показался до конца генерации');
    await idle();
    assert.deepEqual((await replies()).map(text => text.replace(/\s+/g, ' ')), ['Потоковый ответ. Markdown и окончание ответа.']);
    await freshChat();
    let begin = requests.length;
    await whileDraft(unit, 'только на CPU');
    assert.deepEqual(await replies(), [first, revised]);
    const cpu = requests.slice(begin);
    const next = cpu.filter(request => request.messages.at(-1).content === 'только на CPU');
    assert.equal(next.length, 1, 'Нужен один полноценный запрос вместо публикации устаревшего черновика');
    assert.equal(next[0].messages.at(-2).content, first, 'Первая реплика отсутствует перед уточнением');

    const original = await evaluate(`return [...document.querySelectorAll('.message-turn')].find(x=>x.querySelector('.message-bubble')?.innerText===${JSON.stringify(first)}).id;`);
    await evaluate(`setTimeout(()=>document.querySelector('#'+${JSON.stringify(original)}+' [aria-label="Действия сообщения"]').click(),0); return true;`);
    await click('Ответить');
    await check('Привязка ответа видна над вводом', `return document.querySelector('.reply-draft').innerText.includes(${JSON.stringify(first)});`);
    await send('Повторная проверка');
    await idle();
    const repeated = requests.findLast(request => request.messages.at(-1).content.startsWith('Повторная проверка'));
    assert.deepEqual(repeated.messages.slice(-5, -1).map(message => message.content), [unit, first, 'только на CPU', revised]);
    await stop();
    await start();
    await check('Ссылка на сообщение сохраняется после перезапуска',
        `return document.querySelector('.message.user .reply-preview').innerText===${JSON.stringify(first)};`);
    await evaluate(`
        const original = document.getElementById(${JSON.stringify(original)});
        const scroll = original.scrollIntoView.bind(original);
        original.scrollIntoView = options => { scroll(options); window.__chatJump = original.id + ':' + options.block; };
        return true;
    `);
    await click('Перейти к исходному сообщению');
    await until(`return window.__chatJump === ${JSON.stringify(original + ':center')};`, 'Цитата не перешла к оригиналу');

    await freshChat();
    begin = requests.length;
    await whileDraft(topic, question);
    assert.deepEqual(await replies(), ['Сначала установи зависимости.', 'В невисокосный год — 28.']);
    assert.equal(requests.slice(begin).filter(request => request.messages.at(-1).content === question).length, 1);

    await freshChat();
    await whileDraft(obsolete, 'Отмена, видео больше не нужно.');
    assert.deepEqual(await replies(), ['Проверь формат ролика.', 'Хорошо, остановимся.']);

    await freshChat();
    begin = requests.length;
    await send(multi);
    await idle();
    assert.deepEqual(await replies(), ['Первый совет.', 'Второй совет.', 'Третий совет.']);
    await check('Серия завершилась на третьей отдельной реплике', "return document.querySelectorAll('.message-turn .assistant').length === 3;");
    const replyRequests = requests.slice(begin).filter(request =>
        request.messages.at(-1)?.content === multi
        || request.messages[0]?.content?.includes('дополнительные реплики ИИ в мессенджере'));
    assert.equal(replyRequests.length, 2, 'Две дополнительные реплики должны приходить одним запросом');
    await send(question);
    await idle();
    const afterBatch = requests.findLast(request => request.messages.at(-1).content === question);
    assert.deepEqual(afterBatch.messages.slice(-5).map(message => message.content),
        [multi, 'Первый совет.', 'Второй совет.', 'Третий совет.', question]);

    await freshChat();
    draftStarted = false;
    await send(background);
    for (let attempt = 0; !draftStarted && attempt < 75; attempt++) await wait(40);
    assert(draftStarted, 'Первый чат не начал запрос');
    const source = await evaluate("return document.querySelector('.recent-chat.active').id");
    try {
        await freshChat();
        await input('#chat-prompt', 'Черновик второго чата');
    } finally {
        releaseDraft();
    }
    await click('Открыть меню');
    await until(`return document.getElementById(${JSON.stringify(source)})?.dataset.status==='unread';`,
        'Фоновая серия не оставила отметку непрочитанного чата');
    await check('Ответы фонового чата не заменяют чужую ленту и черновик',
        "return !document.querySelector('.message-turn') && document.querySelector('#chat-prompt').value==='Черновик второго чата';");
    await evaluate(`document.getElementById(${JSON.stringify(source)}).click();return true;`);
    await until(`return document.querySelector('.recent-chat.active')?.id===${JSON.stringify(source)}
        && !document.querySelector('.drawer-layer.open') && document.querySelectorAll('.message.assistant').length===2;`,
        'Обе фоновые реплики не появились после возврата');
    assert.deepEqual(await replies(), ['Первый пункт.', 'Второй пункт.']);
    await check('При возврате отметка прочтения и чужой черновик не остаются',
        "return !document.querySelector('.recent-chat.active[data-status]') && !document.querySelector('#chat-prompt').value;");

    await freshChat();
    draftStarted = false;
    await send(topic);
    for (let attempt = 0; !draftStarted && attempt < 75; attempt++) await wait(40);
    assert(draftStarted, 'Нет дополнительного ответа для проверки переключения');
    const paused = await evaluate("return document.querySelector('.recent-chat.active').id");
    const finish = releaseDraft;
    try {
        await freshChat();
        await send(question);
        await idle();
        await click('Открыть меню');
        await until(`return document.getElementById(${JSON.stringify(paused)})?.dataset.status==='busy';`, 'Первый чат не дождался возврата');
        await evaluate(`document.getElementById(${JSON.stringify(paused)}).click();return true;`);
        await until(`return document.querySelector('.recent-chat.active')?.id===${JSON.stringify(paused)}
            && !document.querySelector('.drawer-layer.open');`, 'Не удалось вернуться в первый чат');
    } finally {
        finish();
    }
    await until("return document.querySelectorAll('.message.assistant').length===2;", 'Ответ в другом чате отменил продолжение первого');
    assert.deepEqual(await replies(), ['Сначала установи зависимости.', 'Для сборки проверь журнал компилятора.']);

    await freshChat();
    begin = requests.length;
    await send(code);
    await idle();
    await check('Полный скрипт остаётся в одной реплике', `
        const messages = document.querySelectorAll('.message-turn .assistant');
        return messages.length === 1 && messages[0].querySelectorAll('.chat-code-card').length === 1
            && messages[0].querySelector('.chat-code-source').textContent.includes('print(age);');
    `);
    const codeRequests = requests.slice(begin);
    assert.ok(codeRequests.some(request => request.messages.at(-1)?.content === code
        && request.messages[0]?.content?.includes('let age = 30;')));
    assert.ok(!codeRequests.some(request =>
        request.messages[0]?.content?.includes('дополнительные реплики ИИ в мессенджере')));

    await freshChat();
    await check('Пустой черновик показывает Live', "return !!document.querySelector('.composer-tools .live-toggle');");
    await input('#chat-prompt', '   ');
    await check('Пробелы не заменяют Live кнопкой отправки', "return !document.querySelector('[title=\"Отправить сообщение\"]');");
    begin = requests.length;
    await send(held);
    await until("return document.querySelector('.work-reasoning-body')?.textContent.trimEnd().endsWith('Сверяю ограничения.');", 'Сводка не появилась в потоке');
    await check('Публичная сводка скрыта в свёрнутом журнале без утечки приватного текста', `
        const log=document.querySelector('.chat-work-activity .reasoning-trace:not([open])');
        return log && log.offsetHeight<=log.querySelector('summary').offsetHeight+2
            && !log.querySelector('summary').textContent.includes('Проверка условий')
            && !document.querySelector('.reply-in-flight article,.agent-inline-label')
            && !document.querySelector('.messages').textContent.includes('Приватный текст');
    `);
    await evaluate("document.querySelector('.reasoning-trace > summary').click(); return true;");
    await check('Сводка раскрывается за одно нажатие и сохраняет типографику Markdown', "return document.querySelector('.reasoning-trace[open] .work-reasoning-body p strong')?.textContent==='Проверка условий' && document.querySelectorAll('.chat-work-activity .claude-flow-item').length===1;");
    if (screenshot) screenshot('work-log-summary');
    if (resize) {
        resize(390); await wait(350);
        await check('Журнал и сводка помещаются при ширине 390 px', "const log=document.querySelector('.chat-work-activity');const summary=log.querySelector('.reasoning-trace[open]');return innerWidth<=400 && log.getBoundingClientRect().right<=innerWidth && summary.scrollWidth<=summary.clientWidth;");
        screenshot('work-log-summary-mobile');
        resize(1000); await wait(350);
    }
    await evaluate("document.querySelector('.reasoning-trace > summary').click(); return true;");
    await check('Сворачивание сводки сохраняет доступ к ней в ленте', "return document.querySelector('.chat-work-activity .reasoning-trace:not([open]) > summary')?.offsetHeight>0;");
    await send(note1);
    await send(note2);
    await check('Журнал не раскрывается, оба уточнения имеют статус без повтора статуса основного запроса', "return !document.querySelector('.reasoning-trace').open && document.querySelectorAll('.chat-request-status').length===2 && document.querySelectorAll('.message.user').length===3;");
    releaseStream();
    await idle();
    assert.deepEqual(await replies(), ['Оба уточнения учтены.']);
    assert.deepEqual(
        requests.slice(begin)
            .filter(request => !request.messages[0]?.content?.includes('название для этого чата'))
            .map(request => request.messages.filter(message => message.role === 'user').map(message => message.content)),
        [[held], [held, note1, note2]]
    );
    await stop(); await start();
    await check('Сводка пережила перезапуск отдельно от ответа', "return !document.querySelector('.reasoning-trace').open && document.querySelector('.work-reasoning-body').textContent.includes('Сверяю ограничения.') && !document.querySelector('.message.assistant').textContent.includes('Сверяю ограничения.') && !document.querySelector('.messages').textContent.includes('Приватный текст');");
    await check('Уточнения отмечены обработанными после перезапуска', "return [...document.querySelectorAll('.chat-request-status')].filter(status=>status.textContent==='Уточнение обработано').length===2;");

    await freshChat();
    await send(interrupt);
    await until("return document.querySelector('.reply-in-flight article')?.textContent.includes('Доступный фрагмент.');", 'Первый фрагмент не показан');
    await send(queued);
    await click('Остановить ответ');
    await idle();
    await check('Остановка сохраняет фрагмент и не запускает очередь', "return document.querySelector('.message.assistant').innerText.includes('неполный ответ') && [...document.querySelectorAll('.chat-request-status')].some(status=>status.textContent==='В очереди');");
    await stop(); await start();
    await click('Продолжить очередь');
    await idle();
    assert.deepEqual(await replies(), ['Доступный фрагмент.', 'Очередь продолжена.']);
    assert.equal(requests.filter(request => request.messages.at(-1).content === queued).length, 1);

    await freshChat();
    await send(disconnect);
    await until("return document.querySelector('.reply-in-flight article')?.textContent.includes('Доступный фрагмент.');", 'Фрагмент перед обрывом не показан');
    releaseStream();
    await idle();
    await check('EOF без признака завершения сохраняет неполный ответ', "return document.querySelector('.message.assistant').innerText.includes('Поток прерван · неполный ответ');");
}

module.exports = {mock, run};
