const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');
const {execFileSync} = require('node:child_process');

module.exports = async function workspaceRuntime({root, evaluate, until, click, input, check}) {
    const project = path.join(root, 'workspace-runtime');
    const name = 'Workspace Runtime P0.2';
    const entry = 'scripts/update.py';
    const helper = 'scripts/format_update.py';
    const slow = 'scripts/wait.py';
    const interactive = 'scripts/interactive.py';
    const noisy = 'scripts/noisy.py';
    const expected = 'expected.txt';
    const original = 'original content\n';
    const proposed = 'proposed: two words\n';
    const external = 'external edit\n';
    const expectedPath = path.join(project, expected);
    fs.mkdirSync(path.join(project, 'scripts'), {recursive: true});
    fs.writeFileSync(expectedPath, original);
    fs.writeFileSync(path.join(project, '.env'), 'NOT_EXPOSED=fixture\n');
    fs.writeFileSync(path.join(project, 'not-selected.txt'), 'not in snapshot\n');
    fs.writeFileSync(path.join(project, noisy), 'print("x" * (64 * 1024), end="", flush=True)\n');
    fs.writeFileSync(path.join(project, interactive), `import sys
print("waiting for EOF", flush=True)
print("stdin:" + sys.stdin.read(), flush=True)
`);
    fs.writeFileSync(path.join(project, helper), 'def format_update(value):\n    return f"proposed: {value}\\n"\n');
    fs.writeFileSync(path.join(project, entry), `from pathlib import Path
import sys
from format_update import format_update

assert Path.cwd() == Path('/workspace')
assert not Path('/home').exists() and not Path('.env').exists()
assert not Path('not-selected.txt').exists()
file = Path(${JSON.stringify(expected)})
print("workspace stdout: " + file.read_text(encoding="utf-8").rstrip(), flush=True)
print("workspace stderr: " + sys.argv[1], file=sys.stderr, flush=True)
file.write_text(format_update(sys.argv[1]), encoding="utf-8")
`);
    fs.writeFileSync(path.join(project, slow), `import sys
import time
import os

if os.fork() == 0:
    os.setsid()
    time.sleep(30)
    os._exit(0)
print("waiting stdout", flush=True)
print("waiting stderr", file=sys.stderr, flush=True)
time.sleep(30)
print("wait finished", flush=True)
`);

    await click('Открыть меню'); await click('Рабочие пространства'); await click('Все проекты');
    await click('Новое пространство');
    await input('.workspaces-form input[required]', name);
    await input('.workspaces-form input[placeholder="/home/user/project"]', project);
    await click('Создать пространство');
    await until(`return document.querySelector('.workspaces-context code')?.textContent === ${JSON.stringify(project)};`, 'Не подключена временная папка проекта');
    await click('Новый чат в проекте');
    await until(`return !document.querySelector('.dialog') && document.querySelector('.header-title')?.innerText.includes(${JSON.stringify(name)});`, 'Не открылся новый чат проекта');
    await click('Открыть меню'); await click('Рабочие пространства'); await click('Все проекты');
    await click(name);
    await click('Открыть рабочую область');
    await until("return !document.querySelector('.dialog') && !!document.querySelector('.workbench-panels');", 'Рабочая область не открылась');
    await click('Запуск / Терминал');
    const panel = '.workspaces-runs';
    const form = `${panel} .workspaces-form`;
    const detail = `${panel} .workspaces-run-detail`;
    const history = `${panel} .workspaces-run-history`;
    const changes = `${panel} .workspaces-run-changes`;
    const change = `${changes} details`;
    await until(`return document.querySelector('${panel} .workspaces-empty')?.textContent.includes('ещё не было запусков') === true;`, 'Не загрузилась пустая история нового чата');
    await check('Панель запусков открыта в новом чате временного проекта', `
        return document.querySelector('${panel} h3')?.textContent === 'Запуски проекта';
    `);

    async function launch(script, files, args = []) {
        await click('Новый запуск Python');
        await input(`${form} input[placeholder="scripts/main.py"]`, script);
        await input(`${form} textarea:not([placeholder])`, files.join('\n'));
        await input(`${form} textarea[placeholder]`, JSON.stringify(args));
        await click('Запустить Python');
        await until(`
            const error = document.querySelector('${form} [role=alert]')?.textContent;
            if (error) throw Error(error);
            return document.querySelector('${detail} > h4')?.textContent === ${JSON.stringify(script)};
        `, `Не открылись сведения о запуске ${script}`);
    }

    function outputIs(stdout, stderr) {
        return `document.querySelector('${detail} pre[aria-label="stdout"]')?.textContent === ${JSON.stringify(stdout)}
            && document.querySelector('${detail} pre[aria-label="stderr"]')?.textContent === ${JSON.stringify(stderr)}`;
    }

    async function waitForStatus(status, extra = 'true') {
        await until(`
            const detail = document.querySelector('${detail}');
            const status = detail?.querySelector(':scope > p:nth-of-type(2)')?.textContent || '';
            if (status.startsWith(${JSON.stringify(status)})) return (${extra});
            if (/^(Ошибка|Завершён|Превышено время|Прерван) ·/.test(status)) throw Error(detail.innerText);
            return false;
        `, `Запуск не показал «${status}» с ожидаемыми данными`, 12000);
    }

    await launch(entry, [entry, helper, expected], ['two words']);
    const updatedOutput = outputIs('workspace stdout: original content\n', 'workspace stderr: two words\n');
    await waitForStatus('Завершён ·', updatedOutput);
    await check('Python завершился с кодом 0: stdout и stderr показаны отдельно', `
        return document.querySelector('${detail} > p:nth-of-type(2)')?.textContent.includes('Код выхода: 0')
            && (${updatedOutput});
    `);
    await click('Предложенные изменения');
    await until(`
        const summary = document.querySelector('${change} summary');
        if (!summary) return false;
        summary.scrollIntoView({block:'nearest'});
        const rect = summary.getBoundingClientRect();
        if (!summary.contains(document.elementFromPoint(rect.x + rect.width/2, rect.y + rect.height/2))) return false;
        setTimeout(() => summary.click(), 0);
        return true;
    `, 'Предложение изменения файла недоступно');
    await until(`return !!document.querySelector('${change}[open]');`, 'Предложение не раскрылось');
    const proposalIsCorrect = `
        document.querySelectorAll('${change}').length === 1
        && document.querySelector('${change} summary code')?.textContent === ${JSON.stringify(expected)}
        && document.querySelector('${change} pre[aria-label="До (снимок)"]')?.textContent === ${JSON.stringify(original)}
        && document.querySelector('${change} pre[aria-label="Предложено"]')?.textContent === ${JSON.stringify(proposed)}
    `;
    assert.equal(fs.readFileSync(expectedPath, 'utf8'), original, 'Запуск изменил оригинал');
    await check('Единственное предложение содержит снимок и новый текст; оригинал не изменён', `
        return !!document.querySelector('${change}[open]') && (${proposalIsCorrect})
            && !document.querySelector('${change} summary')?.textContent.includes('Конфликт');
    `);

    fs.writeFileSync(expectedPath, external);
    await click('Предложенные изменения');
    await click('Предложенные изменения');
    await until(`return document.querySelector('${change} summary')?.textContent.includes('Конфликт с текущим файлом');`, 'После внешней правки не показан конфликт');
    assert.equal(fs.readFileSync(expectedPath, 'utf8'), external, 'Просмотр перезаписал внешнюю правку');
    await check('После внешней правки показан конфликт, снимок и предложение сохранены', `
        return (${proposalIsCorrect}) && document.querySelector('${change} summary')?.textContent.includes('Конфликт с текущим файлом');
    `);

    await launch(slow, [slow]);
    const waitingOutput = outputIs('waiting stdout\n', 'waiting stderr\n');
    await waitForStatus('Выполняется ·', waitingOutput);
    await check('Долгий Python показывает оба потока до завершения и доступен для отмены', `
        return (${waitingOutput}) && [...document.querySelectorAll('${detail} button')]
            .some(button => button.textContent === 'Остановить' && !button.disabled);
    `);
    const slowId = await evaluate(`return document.querySelector('${detail} > p:first-of-type code')?.textContent || '';`);
    const unit = `xopilot-workspace-${slowId}.scope`;
    function controlGroup(name) {
        return execFileSync('/usr/bin/systemctl', ['--user', 'show', name, '--property=ControlGroup', '--value'], {encoding: 'utf8'}).trim();
    }
    const group = controlGroup(unit);
    assert(group.startsWith('/'));
    const cgroup = path.join('/sys/fs/cgroup', group);
    for (const [file, value] of Object.entries({'cpu.max':'100000 100000', 'memory.max':'536870912', 'memory.swap.max':'0', 'pids.max':'32'})) {
        assert.equal(fs.readFileSync(path.join(cgroup, file), 'utf8').trim(), value, file);
    }
    assert(Number(fs.readFileSync(path.join(cgroup, 'pids.current'), 'utf8')) > 2);
    await launch(interactive, [interactive]);
    await waitForStatus('Выполняется ·', outputIs('waiting for EOF\n', 'Нет вывода'));
    const interactiveId = await evaluate(`return document.querySelector('${detail} > p:first-of-type code')?.textContent || '';`);
    const otherGroup = controlGroup(`xopilot-workspace-${interactiveId}.scope`);
    assert(interactiveId !== slowId && otherGroup && otherGroup !== group && fs.existsSync(cgroup));
    await evaluate(`document.querySelector('${detail} details').open=true; return true;`);
    await input(`${detail} details textarea`, 'two chunks');
    await click('Передать stdin');
    await input(`${detail} details textarea`, ' and EOF');
    await click('Закрыть stdin (EOF)');
    await waitForStatus('Завершён ·', outputIs('waiting for EOF\nstdin:two chunks and EOF\n', 'Нет вывода'));
    await check('Две сессии работают в отдельных cgroup; две записи stdin и EOF дошли до Python', `return (${outputIs('waiting for EOF\nstdin:two chunks and EOF\n', 'Нет вывода')});`);
    await click(slow);
    await waitForStatus('Выполняется ·', waitingOutput);
    await click('Остановить');
    await waitForStatus('Прерван ·', `detail.innerText.includes('Остановлено по запросу') && (${waitingOutput})`);
    await until(`
        const rows = [...document.querySelectorAll('${history} button')];
        return rows.length === 3
            && rows.some(row => row.querySelector('strong')?.textContent === ${JSON.stringify(entry)} && row.querySelector('small')?.textContent.startsWith('Завершён ·'))
            && rows.some(row => row.querySelector('strong')?.textContent === ${JSON.stringify(slow)} && row.querySelector('small')?.textContent.startsWith('Прерван ·'));
    `, 'История не показала оба запуска с итоговыми статусами');
    assert(!fs.existsSync(cgroup) || fs.readFileSync(path.join(cgroup, 'cgroup.events'), 'utf8').includes('populated 0'));
    await check('Отмена убирает группу с потомками и сохраняет вывод в истории чата', `
        return (${waitingOutput}) && document.querySelector('${history} [aria-pressed=true] strong')?.textContent === ${JSON.stringify(slow)}
            && document.querySelector('${detail}')?.innerText.includes('Остановлено по запросу');
    `);
    await launch(noisy, [noisy]);
    await waitForStatus('Ошибка ·', `detail.innerText.includes('Достигнут лимит stdout/stderr') && detail.querySelector('pre[aria-label=stdout]')?.textContent.length === 32768`);
    await check('Переполнение завершает запуск; сохранено ровно 32 КиБ вывода', `
        return document.querySelector('${detail}')?.innerText.includes('Достигнут лимит stdout/stderr');
    `);
};
