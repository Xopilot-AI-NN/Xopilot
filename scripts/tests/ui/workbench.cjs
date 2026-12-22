const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');

module.exports = async function workbench({
    root, evaluate, until, click, input, check, close, start, stop, wait, requests, apiUrl, resize,
}) {
    const q = JSON.stringify;
    const first = 'Workbench — первый проект';
    const second = 'Workbench — второй проект';
    const rust = 'src/main.rs';
    const md = 'README.md';
    const original = 'fn main() { println!("first"); }\n';
    const other = 'fn main() { println!("second"); }\n';
    const markdown = '# Заголовок Workbench\n\nТекст временного проекта.\n';
    const saved = 'fn main() { println!("saved"); }\n';
    const external = 'fn main() { println!("external"); }\n';
    const fileDraft = 'fn main() { println!("unsaved"); }\n';
    const firstMessage = 'Первое сообщение в чате Workbench';
    const chatDraft = 'Черновик чата Workbench после перезапуска';
    const model = 'workbench-ui-fixture';
    const files = '.workbench-files';
    const editor = '.workbench-editor';
    const toolbar = '.workbench-toolbar';
    const chat = '.workbench-chat';
    const doc = file => `.workbench-document[aria-label=${q(file)}]`;
    const field = file => `${doc(file)} [data-editor-mode=codemirror] .cm-content`;
    const valueIs = (selector, value) => `((node)=>node?.matches('.cm-content')
        ? [...node.querySelectorAll('.cm-line')].map(line=>line.textContent).join('\\n')===${q(value)}
        : node?.value===${q(value)})(document.querySelector(${q(selector)}))`;
    const readOnly = file => `document.querySelector(${q(field(file))})?.getAttribute('aria-readonly')==='true'`;
    async function paste(file, text) {
        await evaluate(`const field=document.querySelector(${q(field(file))});
            if(!field?.isContentEditable) throw Error('CodeMirror не готов к правке');
            const data=new DataTransfer();data.setData('text/plain',${q(text)});
            setTimeout(()=>{
                field.focus();
                field.dispatchEvent(new KeyboardEvent('keydown',{key:'a',code:'KeyA',ctrlKey:true,bubbles:true,cancelable:true}));
                field.dispatchEvent(new ClipboardEvent('paste',{clipboardData:data,bubbles:true,cancelable:true}));
            },0);return true;`);
        await until(`return ${valueIs(field(file), text)} && !!document.querySelector('.workbench-dirty');`, 'Вставка не дошла до черновика Rust');
    }
    const tabs = '[...document.querySelectorAll(".workbench-tab-name")].map(tab => tab.title)';
    const active = 'document.querySelector(".workbench-tab-name[aria-current=true]")?.title';
    const tabsAre = (...names) => `JSON.stringify(${tabs}) === ${q(q(names))}`;
    const ready = name => `document.querySelector('.workbench-frame')?.dataset.mode === 'project'
        && document.querySelector('.workbench-toolbar strong')?.textContent === ${q(name)}
        && !!document.querySelector('.workbench-files input[type=range]') && !document.querySelector('.dialog')`;
    const singleChat = `document.querySelectorAll('#chat-prompt').length === 1
        && document.querySelectorAll('.chat-body').length === 1
        && !!document.querySelector('${chat} .chat-body') && !!document.querySelector('${chat} #chat-prompt')`;
    const sameChatNodes = `window.workbenchPrompt === document.querySelector('#chat-prompt')
        && window.workbenchFeed === document.querySelector('.chat-body')`;
    const draftIsKept = `${valueIs('#chat-prompt', chatDraft)} && (${singleChat})`;
    const oneMessage = text => `[...document.querySelectorAll('.message.user .message-bubble')]
        .filter(bubble => bubble.innerText.trim() === ${q(text)}).length === 1`;
    const visible = selector => `!!document.querySelector(${q(selector)})?.getClientRects().length`;
    const step = async (label, condition) => {
        await until(`return (${condition});`, label);
        await check(label, `return (${condition});`);
    };

    const project = path.join(root, 'workbench-one');
    const otherProject = path.join(root, 'workbench-two');
    for (const [dir, content] of [[project, original], [otherProject, other]]) {
        const filename = path.join(dir, rust);
        fs.mkdirSync(path.dirname(filename), {recursive: true});
        fs.writeFileSync(filename, content);
    }
    fs.writeFileSync(path.join(project, md), markdown);

    async function createProject(name, folder) {
        await click('Открыть меню'); await click('Рабочие пространства'); await click('Все проекты');
        await click('Новое пространство');
        await input('.workspaces-form input[required]', name);
        await input('.workspaces-form input[placeholder="/home/user/project"]', folder);
        await click('Создать пространство');
        await until(`return document.querySelector('.workspaces-context code')?.textContent === ${q(folder)};`, `Не подключена папка «${name}»`);
    }
    async function openWorkbench(name) {
        await click('Открыть рабочую область', '.workspaces-start');
        await until(`return ${ready(name)};`, `Не открылась рабочая область «${name}»`);
    }
    async function openFile(file, content) {
        await click(file, files);
        await until(`return ${valueIs(field(file), content)} && ${visible(field(file))};`, `Не открыт текст ${file}`);
    }
    async function answered(count, text) {
        await until(`return document.querySelectorAll('.message.assistant').length === ${count}
            && document.querySelectorAll('.message.user').length === ${count} && ${oneMessage(text)}
            && !![...document.querySelectorAll('.message.assistant')].at(-1)?.innerText.includes('окончание ответа')
            && !document.querySelector('button[title="Остановить ответ"]');`, `Чат не завершил обмен №${count}: ${text}`, 12000);
    }

    await click('Выбор модели');
    await click('Каталог моделей');
    await click('Подключить API');
    await input('.dialog input[placeholder="https://example.com/v1"]', apiUrl);
    await click('Подключить провайдера');
    await until("return document.querySelector('.api-settings [role=status]')?.textContent.includes('Провайдер подключён');", 'Локальный API не подключён');
    await close();
    await input('#model-search', model);
    await click('Выбрать');
    await until("return document.querySelector('.model-api-card .button.primary')?.textContent==='Выбрана';", 'Локальная модель не выбрана');
    await close();

    await createProject(first, project);
    await click('Новый чат в проекте');
    await until(`return !document.querySelector('.dialog') && document.querySelector('.header-title')?.innerText.includes(${q(first)});`, 'Не открылся новый чат первого проекта');
    await click('Агентность');
    await click('Обычный чат');
    await input('#chat-prompt', firstMessage);
    await click('Отправить сообщение');
    await answered(1, firstMessage);
    await input('#chat-prompt', chatDraft);
    await evaluate(`window.workbenchPrompt = document.querySelector('#chat-prompt');
        window.workbenchFeed = document.querySelector('.chat-body'); return true;`);
    await click('Открыть меню'); await click('Рабочие пространства'); await click('Все проекты');
    await click(first, '.dialog');
    await click('Чаты', '.workspaces-sections');
    await until("return document.querySelectorAll('.workspaces-chat').length === 1 && !!document.querySelector('.workspaces-chat[aria-current=true]');", 'Каталог не показывает текущий чат первого проекта');
    await openWorkbench(first);
    await step('Рабочая область открылась с тем же живым чатом и черновиком', `${draftIsKept} && (${oneMessage(firstMessage)}) && (${sameChatNodes})`);
    await step('Дерево временного проекта показывает Rust и Markdown', `!!document.querySelector('${files} details summary')
        && !!document.querySelector('${files} button[title="${rust}"]') && !!document.querySelector('${files} button[title="${md}"]')`);

    const desktopWidth = await evaluate('return innerWidth;');
    const wide = '.workbench-wide-switch';
    await openFile(rust, original);
    await openFile(md, markdown);
    await click('Markdown', doc(md));
    await step('Markdown отображает предпросмотр исходного файла', `document.querySelector('.workbench-preview h1')?.textContent === 'Заголовок Workbench'
        && !document.querySelector(${q(field(md))})`);
    await click('Markdown', doc(md));
    await step('Возврат из Markdown показывает исходник без изменений', valueIs(field(md), markdown));
    await evaluate(`const source = document.querySelectorAll('.workbench-tab-name')[1];
        if (!source?.draggable) throw Error('Вкладка не поддерживает drag');
        const transfer = new DataTransfer();
        source.dispatchEvent(new DragEvent('dragstart', {bubbles:true, cancelable:true, dataTransfer:transfer}));
        setTimeout(() => document.querySelector('.workbench-tab').dispatchEvent(new DragEvent('drop',
            {bubbles:true, cancelable:true, dataTransfer:transfer})), 150);
        return true;`);
    await step('Вкладку можно переставить событием drag and drop', tabsAre(md, rust));
    await click(`Сдвинуть ${md} вправо`, editor);
    await click(`Сдвинуть ${md} влево`, editor);
    await click(rust, '.workbench-tabs');
    await input('.workbench-split-select select', md);
    await step('Вкладки переупорядочены, Rust активен, Markdown во второй панели только для чтения', `${tabsAre(md, rust)} && ${active} === ${q(rust)}
        && ${valueIs(field(rust), original)} && !(${readOnly(rust)})
        && ${valueIs(field(md), markdown)} && (${readOnly(md)})
        && document.querySelector('.workbench-documents')?.dataset.split === 'true'`);

    await click('Файлы', wide);
    await step('На широком экране панель файлов скрывается независимо от чата и редактора', `!(${visible(files)}) && ${visible(chat)} && ${visible(editor)}`);
    await click('Файлы', wide);
    await click('Редактор', wide);
    await step('На широком экране редактор скрывается независимо от файлов и чата', `${visible(files)} && ${visible(chat)} && !(${visible(editor)})`);
    await click('Редактор', wide);
    const fileSize = `${files} input[type=range]`;
    const editorSize = `${editor} input[type=range]`;
    const sizesAre = (left, right) => `${valueIs(fileSize, left)} && ${valueIs(editorSize, right)}
        && document.querySelector(${q(fileSize)})?.getAttribute('aria-valuetext') === '${left} пикселей'
        && document.querySelector(${q(editorSize)})?.getAttribute('aria-valuetext') === '${right} пикселей'`;
    const geometry = `return [${q(files)}, ${q(chat)}, ${q(editor)}].map(selector => {
        const {left, right, width} = document.querySelector(selector).getBoundingClientRect();
        return {left, right, width};
    });`;
    const initialGeometry = await evaluate(geometry);
    await input(fileSize, '200');
    await input(editorSize, '340');
    await until(`return ${sizesAre('200', '340')};`, 'Панели не приняли новые размеры');
    const desktopGeometry = await evaluate(geometry);
    const [left, middle, right] = desktopGeometry;
    assert(left.width > 0 && middle.width > 0 && right.width > 0 && left.right <= middle.left && middle.right <= right.left
        && left.width < initialGeometry[0].width && right.width < initialGeometry[2].width,
    `Три колонки не разложены рядом или размеры не изменились (${desktopWidth}px): ${q(desktopGeometry)}`);
    await check('Три колонки видны рядом; изменение размеров отразилось на геометрии WebKit', `return ${sizesAre('200', '340')};`);

    const rustPath = path.join(project, rust);
    await paste(rust, saved);
    await click('Сохранить', doc(rust));
    await step('После сохранения вкладка чистая и редактор показывает записанный текст', `${active} === ${q(rust)}
        && ${valueIs(field(rust), saved)} && !document.querySelector('.workbench-dirty')`);
    assert.equal(fs.readFileSync(rustPath, 'utf8'), saved, 'Сохранение не записало точный текст на диск');

    await paste(rust, fileDraft);
    // Эмуляция сохранения через временный файл и штатный rename внешнего редактора.
    const tempSave = `${rustPath}.tmp`;
    fs.writeFileSync(tempSave, external);
    fs.renameSync(tempSave, rustPath);
    const dirty = `.workbench-tab-name[aria-label=${q(`${rust}, не сохранён`)}]`;
    await step('Наблюдатель обнаружил атомарное сохранение; локальная правка осталась в грязной вкладке', `document.querySelector(${q(`${doc(rust)} .workbench-external-change [role=status]`)})?.textContent.includes('Файл изменён извне')
        && !!document.querySelector(${q(dirty)}) && ${valueIs(field(rust), fileDraft)}
        && document.querySelector('.workbench-exit')?.disabled`);
    await click('Сравнить с диском', doc(rust));
    await step('Конфликт показывает обе версии без записи на диск', `document.querySelector('.workbench-conflict-diff')?.textContent.includes('external') && document.querySelector('.workbench-conflict-diff')?.textContent.includes('unsaved')`);
    await click('Сохранить', doc(rust));
    await until(`return document.querySelector(${q(`${doc(rust)} [role=alert]`)})?.textContent.includes('Файл изменён извне');`, 'Сохранение не обнаружило конфликт');
    assert.equal(fs.readFileSync(rustPath, 'utf8'), external, 'Конфликт перезаписал внешнюю правку!');
    await click('Скрыть сравнение', doc(rust));
    await click('Открыть меню'); await click('Рабочие пространства'); await click('Все проекты');
    await step('Грязная вкладка блокирует смену проекта, но не закрытие каталога', `
        [...document.querySelectorAll('.workspaces-grid button')].some(button => button.textContent.includes(${q(first)}) && button.disabled)
        && [...document.querySelectorAll('.workspaces-ui button')].some(button => button.textContent.includes('Новое пространство') && button.disabled)`);
    await close();
    await until(`return ${valueIs(field(rust), fileDraft)};`, 'Закрытие каталога потеряло черновик файла');
    await click(`Закрыть ${rust}`, editor);
    await until(`return document.querySelector('.workbench-confirm [role=alert]')?.textContent.includes(${q(rust)});`, 'Закрытие грязной вкладки не запросило подтверждение');
    await click('Отмена', '.workbench-confirm');
    await step('Отмена закрытия сохраняет вкладку, несохранённый текст и черновик чата', `!document.querySelector('.workbench-confirm')
        && !!document.querySelector(${q(dirty)}) && ${valueIs(field(rust), fileDraft)} && (${draftIsKept})`);
    await click('Перечитать', doc(rust));
    await until(`return document.querySelector('.workbench-confirm [role=alert]')?.textContent.includes(${q(rust)}) && ${valueIs(field(rust), fileDraft)};`, 'Перечитывание не защитило несохранённый текст');
    await click('Перечитать с диска', '.workbench-confirm');
    await step('После подтверждения загружена внешняя версия без записи на диск', `${valueIs(field(rust), external)}
        && ${tabsAre(md, rust)} && !document.querySelector('.workbench-dirty,.workbench-confirm')`);
    assert.equal(fs.readFileSync(rustPath, 'utf8'), external);

    const missing = `document.querySelector(${q(`${doc(rust)} .workbench-hint[role=status]`)})?.textContent.includes('Исходный путь недоступен')`;
    const renamed = `${rustPath}.renamed`;
    fs.renameSync(rustPath, renamed);
    await step('Переименование извне оставляет открытый буфер и помечает исходный путь', `(${missing}) && ${valueIs(field(rust), external)}`);
    fs.renameSync(renamed, rustPath);
    await until(`return !(${missing});`, 'Наблюдатель не заметил возврат имени');
    fs.unlinkSync(rustPath);
    await step('Удаление извне не закрывает вкладку и не уничтожает её текст', `(${missing}) && ${valueIs(field(rust), external)}`);
    fs.writeFileSync(rustPath, external);
    await until(`return !(${missing});`, 'Наблюдатель не заметил восстановление файла');

    await createProject(second, otherProject);
    await openWorkbench(second);
    await step('Второй проект начинается без вкладок и с собственной раскладкой и чатом', `${tabsAre()} && ${sizesAre('240', '420')}
        && !!document.querySelector('${files} button[title="${rust}"]') && !document.querySelector('${files} button[title="${md}"]')
        && ${valueIs('#chat-prompt', '')}
        && (${singleChat}) && !document.querySelector('.message')`);
    await openFile(rust, other);
    await step('Одноимённый Rust-файл открывается из второго проекта, без буфера первого', `${tabsAre(rust)} && ${valueIs(field(rust), other)}`);
    await click('Открыть меню'); await click('Рабочие пространства'); await click('Все проекты');
    await click(first, '.dialog');
    await openWorkbench(first);
    const restored = `${draftIsKept} && ${oneMessage(firstMessage)} && ${tabsAre(md, rust)} && ${active} === ${q(rust)}
        && ${sizesAre('200', '340')} && ${valueIs(field(rust), external)} && ${valueIs(field(md), markdown)}
        && (${readOnly(md)}) && document.querySelector('.workbench-documents')?.dataset.split === 'true'`;
    await step('Возврат в первый проект восстановил его размеры, вкладки, содержимое и черновик чата', restored);

    const viewportWidths = [desktopWidth];
    const skipped = [];
    if (resize) {
        const narrow = '.workbench-narrow-switch';
        resize(390);
        try {
            await until(`return innerWidth === 390 && ${visible(narrow)};`, 'Niri не выставил реальный viewport WebKit 390px');
            viewportWidths.push(await evaluate('return innerWidth;'));
            await evaluate(`window.workbenchPrompt = document.querySelector('#chat-prompt');
                window.workbenchFeed = document.querySelector('.chat-body'); return true;`);
            for (const [pane, label] of [['files', 'Файлы'], ['editor', 'Редактор'], ['chat', 'Чат']]) {
                await click(label, narrow);
                const panelVisibility = Object.entries({files, editor, chat}).map(([name, selector]) =>
                    name === pane ? visible(selector) : `!(${visible(selector)})`).join(' && ');
                await step(`390px: видна только панель «${label}», тот же чат остаётся в DOM`, `innerWidth === 390
                    && document.documentElement.scrollWidth <= innerWidth && ${panelVisibility}
                    && document.querySelector('.workbench-panels')?.dataset.pane === ${q(pane)}
                    && document.querySelector('${narrow} [aria-pressed=true]')?.textContent === ${q(label)}
                    && (${draftIsKept}) && (${sameChatNodes})
                    ${pane === 'editor' ? `&& ${valueIs(field(rust), external)}` : ''}`);
            }
        } finally {
            resize(1000);
        }
        await until(`return innerWidth === ${desktopWidth} && ${visible(wide)};`, 'Не восстановилась исходная ширина WebKit');
    } else {
        skipped.push('390px: нет Niri для изменения размера реального окна');
        console.log('SKIP ' + skipped.at(-1));
    }

    // Дать завершиться фоновой записи с debounce перед остановкой процесса.
    await wait(650);
    await stop();
    await start();
    await step('После перезапуска восстановились режим проекта, обе ширины, порядок и split вкладок, тот же чат и черновик', `${ready(first)} && (${restored})
        && ${visible(files)} && ${visible(editor)} && ${visible(chat)}`);
    assert.deepEqual(await evaluate(geometry), desktopGeometry, 'После перезапуска изменилась фактическая геометрия колонок');
    await click('Отправить сообщение', chat);
    await answered(2, chatDraft);
    const latestUser = request => request.messages.findLast(message => message.role === 'user')?.content;
    const chatRequests = requests.filter(request => [firstMessage, chatDraft].includes(latestUser(request)));
    assert.deepEqual(chatRequests.map(request => [request.model, latestUser(request)]), [[model, firstMessage], [model, chatDraft]],
        'Каждое сообщение должно вызвать ровно один запрос чата к локальной модели');
    assert(chatRequests[1].messages.some(message => message.role === 'user' && message.content === firstMessage)
        && chatRequests[1].messages.some(message => message.role === 'assistant' && message.content.includes('окончание ответа')),
        'Отправленный после перезапуска черновик не сохранил контекст того же чата');
    await step('Из восстановленного Workbench черновик отправляется в тот же чат; история и ввод не задвоены', `${singleChat}
        && ${oneMessage(firstMessage)} && ${oneMessage(chatDraft)} && ${valueIs('#chat-prompt', '')}`);
    return {viewportWidths, skipped, chatRequests: chatRequests.length};
};
