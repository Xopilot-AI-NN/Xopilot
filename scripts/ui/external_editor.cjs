const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');
const {execFileSync} = require('node:child_process');

module.exports = async function externalEditor({
    root, repository, externalEditorTestKey, evaluate, until, click, input, check, close, start, stop, wait,
}) {
    const q = JSON.stringify;
    const projectName = 'External Editor W2';
    const project = path.join(root, 'project copy');
    const file = 'README.md';
    const editor = path.join(root, 'editor bin', 'test editor.cjs');
    const editorLog = path.join(root, 'editor.jsonl');
    const literal = 'two words ; $HOME';
    const args = ['{path}', literal];
    const hiddenEnv = ['XOPILOT_DATA_DIR', 'XOPILOT_MODELS_DIR', 'XOPILOT_UI_SOCKET', externalEditorTestKey];

    // Копируем только снимок HEAD, не затрагивая рабочее дерево и локальные файлы.
    fs.mkdirSync(project);
    const archive = execFileSync('git', ['--no-pager', 'archive', 'HEAD'], {cwd: repository, maxBuffer: 64 * 1024 * 1024});
    execFileSync('tar', ['-xf', '-', '-C', project], {input: archive});
    const projectPath = fs.realpathSync(project);
    const filePath = fs.realpathSync(path.join(projectPath, file));
    const node = fs.realpathSync(process.execPath);
    assert(!/\s/.test(node), `Путь Node не подходит для shebang: ${node}`);
    fs.mkdirSync(path.dirname(editor));
    fs.writeFileSync(editor, `#!${node}
const fs = require('node:fs');
const envPresent = Object.fromEntries(${q(hiddenEnv)}.map(key => [key, Object.hasOwn(process.env, key)]));
fs.appendFileSync(${q(editorLog)}, JSON.stringify({argv: process.argv.slice(2), cwd: process.cwd(), envPresent}) + '\\n');
`, {mode: 0o700});

    const choice = '#external-editor-choice';
    const card = `.preference-card:has(${choice})`;
    const programInput = `${card} input[placeholder="/usr/bin/my-editor"]`;
    const argsInput = `${card} textarea[aria-describedby="external-editor-argv-hint"]`;
    const toolbar = '.workbench-toolbar';
    const controls = `${toolbar} details.workbench-external`;
    const find = selector => `document.querySelector(${q(selector)})`;
    const choiceIs = label => `${find(`${choice} span`)}?.textContent === ${q(label)}`;
    const saveDisabled = `${find(`${card} button.primary`)}?.disabled === true`;
    const statusIs = (scope, text) => `[...document.querySelectorAll(${q(`${scope} [role=status]`)})].some(status => status.textContent.trim() === ${q(text)})`;
    const step = async (label, condition) => {
        await until(`return (${condition});`, label);
        await check(label, `return (${condition});`);
    };
    const assertNotRun = () => assert(!fs.existsSync(editorLog), 'Проверка или сохранение запустили тестовый редактор');
    const readLog = () => fs.readFileSync(editorLog, 'utf8').trimEnd().split('\n').map(line => JSON.parse(line));
    const expectedCall = target => ({
        argv: [target, literal], cwd: '/', envPresent: Object.fromEntries(hiddenEnv.map(key => [key, false])),
    });

    async function openPreferences() {
        await click('Настройки');
        await click('Персонализация');
        await until(`return !!${find(choice)};`, 'Нет списка редакторов в настройках «Персонализация»');
    }

    await openPreferences();
    await step('В «Персонализации» видна карточка «Внешний редактор» с выбором встроенного редактора', `
        ${find(`${card} .preference-heading strong`)}?.textContent === 'Внешний редактор'
        && ${find(choice)}?.getAttribute('role') === 'combobox' && (${choiceIs('Встроенный редактор')})`);
    await click('Редактор по умолчанию', card);
    await click('Свой редактор', '#external-editor-choice-options');
    await until(`return !!${find(argsInput)};`, 'Нет полей своего редактора');
    await input(programInput, editor);
    await input(argsInput, q(args));
    await click('Проверить наличие', card);
    const detected = statusIs(card, `Найден исполняемый файл: ${editor}`);
    await until(`return ${detected};`, 'Проверка наличия не показала путь к тестовому редактору');
    await wait(350);
    assertNotRun();
    await check('Проверка наличия нашла тестовый редактор и не запустила его', `return ${detected};`);
    await click('Сохранить', card);
    await step('Сохранение подтвердило настройку своего редактора', `${statusIs(card, 'Настройка редактора сохранена.')} && ${saveDisabled}`);
    assertNotRun();
    await close();

    await click('Открыть меню'); await click('Рабочие пространства'); await click('Все проекты');
    await click('Новое пространство');
    await input('.workspaces-form input[required]', projectName);
    await input('.workspaces-form input[placeholder="/home/user/project"]', projectPath);
    await click('Создать пространство');
    await until(`return ${find('.workspaces-context code')}?.textContent === ${q(projectPath)};`, 'Не подключена временная копия проекта');

    async function openWorkbench() {
        await click('Открыть рабочую область', '.workspaces-start');
        await until(`return ${find(`${toolbar} strong`)}?.textContent === ${q(projectName)} && !document.querySelector('.dialog');`, 'Не открылась рабочая область временного проекта');
    }
    async function openControls() {
        await until(`
            const summary = ${find(`${controls} > summary`)};
            if (!summary || summary.textContent.trim() !== 'Внешний редактор') return false;
            if (summary.parentElement.open) return true;
            summary.scrollIntoView({block: 'nearest'});
            const {x, y, width, height} = summary.getBoundingClientRect();
            if (!summary.contains(document.elementFromPoint(x + width / 2, y + height / 2))) return false;
            setTimeout(() => summary.click(), 0);
            return true;
        `, 'В toolbar недоступно меню «Внешний редактор»');
        // Не нажимаем кнопки запуска, если выбран пресет, а не сохранённый custom.
        await until(`return !!${find(`${controls}[open]`)} && ${find(`${controls} select`)}?.value === 'preferred';`, 'Не открыты действия для редактора «По настройкам»');
    }
    const success = statusIs(controls, 'Запрос передан внешнему редактору.');
    const alert = find(`${controls} [role=alert]`);
    async function launch(label, calls, name) {
        await click(label, controls);
        await until(`
            const error = ${alert}?.textContent;
            if (error) throw Error(error);
            return ${success};
        `, `Не получено подтверждение: ${label}`);
        assert.deepEqual(readLog(), calls, label);
        await check(name, `return ${success};`);
    }
    const openFile = 'Открыть файл во внешнем редакторе';
    const openFolder = 'Открыть папку во внешнем редакторе';
    await openWorkbench();
    const files = '.workbench-files';
    await until(`return !!${find(`${files} input[type=search]`)};`, 'Не открылась панель файлов');
    await input(`${files} input[type=search]`, file);
    await until(`return !!${find(`${files} button[title=${q(file)}]`)};`, 'В копии проекта не найден корневой README.md');
    await click(file, files);
    await until(`return ${find('.workbench-tab-name[aria-current=true]')}?.title === ${q(file)};`, 'Файл из копии проекта не стал активным');
    await openControls();
    assertNotRun();
    const fileCall = expectedCall(filePath);
    const calls = [fileCall, expectedCall(projectPath)];
    await launch(openFile, [fileCall], 'Файл: отдельные аргументы с абсолютным путём и литералом; cwd=/, тестовые переменные не унаследованы');
    await launch(openFolder, calls, 'Папка: отдельные аргументы с абсолютным путём и литералом; cwd=/, тестовые переменные не унаследованы');

    await click('Выйти из режима проекта', toolbar);
    await until(`return !${find(toolbar)};`, 'Не удалось выйти из Workbench перед перезапуском');
    await stop();
    await start();
    await openPreferences();
    await step('После перезапуска восстановились тип редактора, абсолютный путь и JSON-аргументы', `
        (${choiceIs('Свой редактор')}) && ${find(programInput)}?.value === ${q(editor)}
        && ${find(argsInput)}?.value === ${q(q(args))} && ${saveDisabled}`);

    fs.renameSync(editor, `${editor}.missing`);
    await click('Проверить наличие', card);
    await step('Проверка исчезнувшего редактора объясняет, что файл по указанному пути не найден',
        statusIs(card, 'По указанному пути не найден исполняемый файл.'));
    await close();
    await click('Открыть меню'); await click('Рабочие пространства'); await click('Все проекты');
    await click(projectName, '.dialog');
    await openWorkbench();
    await openControls();
    await click(openFolder, controls);
    const missing = `${alert}?.textContent === 'Исполняемый файл внешнего редактора не найден вне проекта'`;
    await until(`return ${missing};`, 'Workbench не показал понятную ошибку отсутствующего редактора');
    await wait(350);
    assert.deepEqual(readLog(), calls, 'Проверка или попытка открытия исчезнувшего редактора запустили процесс');
    await check('Workbench сообщает об отсутствующем редакторе и не запускает его', `return ${missing};`);

    return {project: projectPath, file: filePath, editor, editorLog, calls};
};
