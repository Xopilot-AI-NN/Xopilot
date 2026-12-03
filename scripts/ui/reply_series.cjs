const assert = require('node:assert/strict');

const unit = 'как запустить тест на unit2?';
const topic = 'Как собрать проект на Linux?';
const obsolete = 'Как включить обработку видео?';
const multi = 'Дай три разных совета для тестов';
const question = 'Сколько дней в феврале?';
const first = 'Начни с запуска unit2.';
const revised = 'Для unit2 выбери режим CPU.';
const kept = 'Для сборки проверь журнал компилятора.';
let releaseDraft;
let draftStarted;

function holdDraft() {
    draftStarted = true;
    return new Promise(resolve => {
        const timer = setTimeout(resolve, 6000);
        releaseDraft = () => { clearTimeout(timer); resolve(); };
    });
}

// Контролируем момент ответа API: пользователь успевает отправить уточнение, пока модель готовит черновик.
async function mock(system, messages, reply) {
    const input = messages.filter(message => message.role === 'user').at(-1)?.content;
    if (system.includes('следующую отдельную реплику ИИ в мессенджере')) {
        const context = JSON.parse(input.split('\n', 1)[0]);
        const plan = (decision, extra = {}) => reply(JSON.stringify({decision, ...extra}));
        const request = context.request?.text;
        const last = context.visible_history.at(-1)?.text;
        if (request === multi) {
            plan('send', {text: last === 'Первый совет.' ? 'Второй совет.' : 'Третий совет.', covered: []});
            return true;
        }
        if ([unit, topic, obsolete].includes(request) && !context.draft && context.incoming.length === 0 &&
            [first, 'Сначала установи зависимости.', 'Проверь формат ролика.'].includes(last)) {
            await holdDraft();
            const text = request === unit ? 'Для ускорения выбери CUDA.' :
                request === topic ? kept : 'Загрузи видео.';
            plan('send', {text, covered: []});
            return true;
        }
        if (context.draft && context.incoming.length) {
            if (request === unit && context.incoming[0].text === 'только на CPU') {
                assert.equal(context.draft.text, 'Для ускорения выбери CUDA.');
                plan('send', {text: revised, covered: [context.incoming[0].id]});
            } else if (request === topic) {
                plan('keep');
            } else if (request === obsolete) {
                plan('finish');
            } else {
                plan('finish');
            }
            return true;
        }
        plan('finish');
        return true;
    }
    const answers = new Map([
        [unit, first], [topic, 'Сначала установи зависимости.'], [obsolete, 'Проверь формат ролика.'],
        [multi, 'Первый совет.'], [question, 'В невисокосный год — 28.'],
        ['Отмена, видео больше не нужно.', 'Хорошо, остановимся.'],
        ['Повторная проверка\nОтвет на сообщение:\nНачни с запуска unit2.', 'Понял ссылку.'],
    ]);
    if (!answers.has(input)) return false;
    reply(answers.get(input));
    return true;
}

async function run({evaluate, wait, click, input, check, until, start, stop, requests}) {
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
    const replies = () => evaluate("return [...document.querySelectorAll('.message-turn .assistant .message-bubble')].reverse().map(x=>x.innerText);");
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
        try {
            await send(followUp);
            await check('Реплика записана, пока готовится черновик: ' + followUp,
                `return [...document.querySelectorAll('.message-turn .user .message-bubble')].at(0)?.innerText === ${JSON.stringify(followUp)} &&
                    document.querySelector('#chat-prompt').value === '' &&
                    !!document.querySelector('button[title="Остановить ответ"]');`);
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
    assert.equal(cpu.filter(request => request.messages.at(-1).content === 'только на CPU').length, 0,
        'Отвеченное уточнение повторно попало в генерацию');
    assert(cpu.some(request => request.messages.at(-1).content.includes(first)), 'Первая реплика отсутствует в контексте');

    const original = await evaluate(`return [...document.querySelectorAll('.message-turn')].find(x=>x.querySelector('.message-bubble')?.innerText===${JSON.stringify(first)}).id;`);
    await evaluate(`setTimeout(()=>document.querySelector('#'+${JSON.stringify(original)}+' [aria-label="Действия сообщения"]').click(),0); return true;`);
    await click('Ответить');
    await check('Привязка ответа видна над вводом', `return document.querySelector('.reply-draft').innerText.includes(${JSON.stringify(first)});`);
    await send('Повторная проверка');
    await idle();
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
    assert.deepEqual(await replies(), ['Сначала установи зависимости.', kept, 'В невисокосный год — 28.']);
    assert.equal(requests.slice(begin).filter(request => request.messages.at(-1).content === question).length, 1);

    await freshChat();
    await whileDraft(obsolete, 'Отмена, видео больше не нужно.');
    assert.deepEqual(await replies(), ['Проверь формат ролика.', 'Хорошо, остановимся.']);

    await freshChat();
    await send(multi);
    await idle();
    assert.deepEqual(await replies(), ['Первый совет.', 'Второй совет.', 'Третий совет.']);
    await check('Серия завершилась на третьей отдельной реплике', "return document.querySelectorAll('.message-turn .assistant').length === 3;");
}

module.exports = {mock, run};
