const fs = require('node:fs');
const path = require('node:path');

module.exports = async function panels({root, click, input, check, until, wait, evaluate}) {
    if (!process.env.XOPILOT_PANELS_ONLY) return false;
    const project = path.join(root, 'panels');
    fs.mkdirSync(project);
    fs.mkdirSync(path.join(project, 'Archive'));
    for (let n = 100; n <= 304; n++) fs.writeFileSync(path.join(project, 'Archive', n + '.txt'), '');
    fs.writeFileSync(path.join(project, 'README.md'), 'Test');
    fs.writeFileSync(path.join(project, 'index.html'), '<p>Preview</p>');
    await click('Настройки');
    await click('Подключить API');
    await check('По умолчанию показана только форма API', "return !!document.querySelector('.api-fields-card') && !document.querySelector('.api-codex-card, .claude-code')");
    await click('OpenAI Codex');
    await check('Codex заменяет форму ключа', "return !!document.querySelector('.api-codex-card') && !document.querySelector('.api-fields-card')");
    await click('Новое подключение');
    await check('Обычная форма восстановлена', "return !!document.querySelector('.api-fields-card') && !document.querySelector('.api-codex-card')");
    await click('Назад к настройкам');
    await click('Закрыть окно');
    await click('Открыть меню');
    await click('Рабочие пространства');
    await input('.drawer-history input', 'project');
    await evaluate("document.querySelector('.drawer-scrim').click(); return true");
    await until("return !document.querySelector('.drawer-layer.open')", 'Меню не закрылось');
    await check('При закрытии сохраняется вкладка проектов', "return document.querySelector('.drawer-history input')?.value === 'project'");
    await click('Открыть меню');
    await check('Поиск проектов сохранился после открытия', "return document.querySelector('.drawer-history input')?.value === 'project'");
    await input('.drawer-history input', '');
    await click('Все проекты');
    await click('Новое пространство');
    await input('.workspaces-form input[required]', 'Test Panels');
    await input('.workspaces-form input[placeholder="/home/user/project"]', project);
    await click('Создать пространство');
    await click('Новый чат в проекте');
    await click('Открыть меню');
    await click('Рабочие пространства');
    await until("return document.querySelector('.drawer-history .recent-chats')?.innerText.includes('Test Panels')", 'Список проектов не обновился');
    await click('Все проекты');
    await click('Test Panels');
    await click('Открыть рабочую область');
    await until("return document.fonts.check('20px MaterialIcons')", 'Не загрузились значки');
    await check('Панель проекта использует Material Symbols', `
        const icon = document.querySelector('[data-icon="right_panel_close"]');
        return !!icon && icon.textContent.codePointAt(0) === 0xf705 &&
            ![...document.querySelectorAll('.material-icons')].some(el => el.textContent.codePointAt(0) === 0xe14e);
    `);
    await click('Archive');
    const last = `return !!document.querySelector('[title="Archive/304.txt"]')`;
    await check('Большие папки раскрываются порциями', 'return !' + last.slice(7));
    await evaluate("document.querySelector('.workbench-tree .workbench-tree > li:last-child button').click(); return true");
    await until(last, 'Последний файл не появился');
    await click('Свернуть все папки');
    await click('README.md');
    await until("return !!document.querySelector('.workbench-editor .cm-content')", 'Редактор не открыл файл');
    await click('Файлы проекта');
    const recent = `document.querySelector('.workbench-recent [title="README.md"]')`;
    await check('Файл появился в недавних', 'return !!' + recent);
    fs.unlinkSync(path.join(project, 'README.md'));
    await click('Обновить список');
    await until('return !' + recent, 'Удалённый файл остался в недавних');
    await click('Терминал проекта');
    const width = "document.querySelector('.workbench-panels').clientWidth";
    const initial = await evaluate("return " + width);
    await click('Файлы проекта');
    await check('Ширина панели сохраняется', "return " + width + " === " + initial);
    await click('Терминал проекта');
    await click('Открыть терминал');
    await until("return !!document.querySelector('.xterm-rows')?.textContent.trim()", 'Нет приглашения оболочки');
    const type = async data => evaluate(`
        const field = document.querySelector('.xterm-helper-textarea');
        field.focus();
        field.dispatchEvent(new InputEvent('input', {data: ${JSON.stringify(data)}, inputType:'insertText', bubbles:true}));
        return true;
    `);
    await type('test -t 0 && test -z "$XOPILOT_UI_SOCKET" && echo $$ > shell.pid\r');
    const shellFile = path.join(project, 'shell.pid');
    for (let i=0;i<50 && !fs.existsSync(shellFile);i++) await wait(50);
    const shellPid = Number(fs.readFileSync(shellFile, 'utf8').trim());
    if (!Number.isSafeInteger(shellPid) || shellPid <= 1) throw Error('Нет PID оболочки');
    await click('Команды');
    // Exercise both grid modes without depending on a particular window manager.
    await evaluate("document.querySelector('.workbench-frame').style.maxWidth = '702px'; return true");
    await check('Панель проекта не перекрывает кнопки чата', `
        const tools = document.querySelector('.composer-tools');
        const chat = document.querySelector('.workbench-chat').getBoundingClientRect();
        return tools.scrollWidth <= tools.clientWidth &&
            [...tools.querySelectorAll('button')].filter(b => b.offsetWidth).every(b => b.getBoundingClientRect().right <= chat.right);
    `);
    await evaluate("const frame = document.querySelector('.workbench-frame'); frame.style.maxWidth = '390px'; frame.style.maxHeight = '550px'; return true");
    await check('В коротком окне остаётся место для вывода и ввода команд', `
        const output = document.querySelector('.workbench-terminal-output');
        const panel = document.querySelector('.workbench-panels');
        return output.clientHeight >= 72 && panel.scrollHeight <= panel.clientHeight &&
            output.scrollHeight <= output.clientHeight;
    `);
    await evaluate("const frame = document.querySelector('.workbench-frame'); frame.style.maxWidth = ''; frame.style.maxHeight = ''; return true");
    await input('.workbench-terminal-input', 'echo panel-test');
    await click('Выполнить');
    const output = "return document.querySelector('.term-out')?.textContent === 'panel-test'";
    await until(output, 'Нет вывода терминала');
    await click('Предпросмотр');
    await click('Локальный сервер');
    await input('.workbench-preview input', '65536');
    await click('Открыть');
    await check('Порт вне диапазона отклонён', "return !!document.querySelector('.workbench-preview [role=alert]')");
    await input('.workbench-preview input', 'http://example.org:8000/');
    await click('Открыть');
    await check('Внешний адрес не загружен в WebView', "return !!document.querySelector('.workbench-preview [role=alert]') && !document.querySelector('.workbench-preview iframe')");
    await click('HTML-файл');
    await click('Открыть');
    await until("return document.querySelector('.workbench-preview iframe')?.getAttribute('sandbox') === ''", 'Нет изолированного превью');
    await click('Терминал проекта');
    await click('Предпросмотр');
    fs.writeFileSync(path.join(project, 'other.html'), '<p>Other</p>');
    await input('.workbench-preview input', 'other.html');
    await click('Открыть');
    const html = "return document.querySelector('.workbench-preview iframe')?.srcdoc.includes";
    await until(html + "('<p>Other</p>')", 'Вторая страница не открылась');
    await click('Назад по истории');
    await until(html + "('<p>Preview</p>')", 'Не работает возврат');
    await click('Вперёд по истории');
    await until(html + "('<p>Other</p>')", 'Не работает переход вперёд');
    await click('Терминал проекта');
    await check('Терминал сохранил вывод после переключения', output);
    const inputReady = "return !document.querySelector('.workbench-terminal-input').disabled";
    await until(inputReady, 'Первая команда не завершилась');
    await input('.workbench-terminal-input', 'exec >/dev/null 2>&1; sleep 15');
    await click('Выполнить');
    await wait(300);
    await click('Стоп');
    await until(inputReady, 'Стоп не прервал процесс после закрытия stdout и stderr', 2500);
    await check('Стоп сработал после закрытия потоков', "return document.querySelector('.term-sys')?.textContent === 'Команда остановлена'");
    await input('.workbench-terminal-input', 'test -z "$XOPILOT_UI_SOCKET" && test -z "$XOPILOT_DATA_DIR" && echo after-stop');
    await click('Выполнить');
    await until("return [...document.querySelectorAll('.term-out')].some(el => el.textContent === 'after-stop')", 'Терминал остался заблокирован или унаследовал служебное окружение');
    await until(inputReady, 'Терминал не готов');
    await input('.workbench-terminal-input', 'sleep 15 & echo $! > child.pid; wait');
    await click('Выполнить');
    const pidFile = path.join(project, 'child.pid');
    for (let i = 0; i < 50 && !fs.statSync(pidFile, {throwIfNoEntry:false})?.size; i++) await wait(50);
    const pid = Number(fs.readFileSync(pidFile, 'utf8').trim());
    if (!Number.isSafeInteger(pid) || pid <= 1) throw Error('Нет PID тестового процесса');
    await click('Выйти из режима проекта');
    for (let i = 0; i < 50 && fs.existsSync('/proc/' + shellPid); i++) await wait(50);
    if (fs.existsSync('/proc/' + shellPid)) throw Error('Оболочка не закрылась');
    for (let i = 0; i < 50; i++) {
        try {
            if (fs.readFileSync('/proc/' + pid + '/stat', 'utf8').includes(') Z ')) return true;
        } catch (error) {
            if (error.code === 'ENOENT') return true;
            throw error;
        }
        await wait(50);
    }
    throw Error('Дочерний процесс остался работать после закрытия проекта');
};
