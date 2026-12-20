// Проверяет реальный Bubblewrap через WebKit; ответы модели подаёт только локальный стенд.
const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');

module.exports = async function pcAccess({root, click, input, check, until, requests, stop, start, resize, wait, screenshot}) {
    const folder = path.join(root, 'pc-fixture');
    const basename = 'visible-fixture.txt';
    fs.mkdirSync(folder);
    fs.writeFileSync(path.join(folder, basename), 'fixture');
    const switchLabel = 'Управление устройством';
    const openPc = async () => {
        await click('Действия чата');
        await click(switchLabel, '#chat-tools-menu');
    };
    const closePc = () => click('Закрыть журнал ПК', '#pc-access-panel');
    const flag = "document.querySelector('#pc-access-toggle')?.getAttribute('aria-checked')";
    await openPc();
    await check('В обычном чате доступ к ПК выключен', `return ${flag}==='false' && document.querySelector('#pc-access-toggle').disabled;`);
    await closePc();
    await click('Агентность');
    await click('Адаптивный агент');
    const send = async (prompt) => {
        await input('#chat-prompt', prompt);
        await click('Отправить сообщение');
    };
    const finished = async (reply) => {
        try {
            await until(`return !document.querySelector('button[title="Остановить ответ"]') && document.querySelector('.message.assistant .message-bubble')?.innerText.includes(${JSON.stringify(reply)});`, `Нет ответа: ${reply}`);
        } catch (error) {
            const last = requests.slice(-4).map(r=>r.messages.findLast(m=>m.role==='user')?.content);
            throw Error(`${error.message}; последние запросы стенда: ${JSON.stringify(last)}`, {cause:error});
        }
    };
    const journal = 'document.querySelector(".pc-session pre")?.textContent';
    const requested = (goal) => requests.find(r => r.messages[0]?.content?.includes('You are the Xopilot agent')
        && r.messages.findLast(m => m.role==='user')?.content?.split('\n')[0].replace(/^Текущая просьба: /, '') === goal);

    await send('PC вызов без прав');
    await finished('Команда отклонена');
    assert(!requested('PC вызов без прав').messages[0].content.includes('inspect_computer_folder'));
    await check('Прямой вызов без разрешения отклонён в backend', "return document.querySelector('.agent-action[data-state=failed]')?.textContent.includes('Управление компьютером выключено');");
    await openPc();
    await check('Вне проекта управление ПК недоступно, в композере нет подключения папки', `return ${flag}==='false' && document.querySelector('#pc-access-toggle').disabled && !document.querySelector('.composer #pc-access-toggle') && !document.querySelector('.composer').innerText.includes('Подключить папку проекта');`);
    await closePc();
    await click('Открыть меню'); await click('Рабочие пространства'); await click('Все проекты');
    await click('Новое пространство');
    await input('.workspaces-form input[required]', 'Проект проверки ПК');
    await input('.workspaces-form input[placeholder="/home/user/project"]', folder);
    await click('Создать пространство');
    await until(`return document.querySelector('.workspaces-context code')?.textContent === ${JSON.stringify(folder)};`, 'Папка проекта не сохранена');
    await click('Чаты', '.workspaces-sections');
    await click('Привязать текущий чат');
    await click('Новый чат в проекте');
    await until("return !document.querySelector('.dialog') && !!document.querySelector('#chat-tools-toggle');", 'Не открылся чат проекта');
    if (resize) { resize(390); await wait(400); }
    await openPc();
    await check('Подпись и тумблер помещаются в панели действий', `
        const toggle = document.querySelector('#pc-access-toggle');
        const [label, track, value] = [...toggle.children].map(node => node.getBoundingClientRect());
        const panel = toggle.closest('#pc-access-panel').getBoundingClientRect();
        return !toggle.closest('.composer') && label.right < track.left && track.right < value.left
          && label.top < track.bottom && track.top < label.bottom && value.right <= panel.right && panel.right <= innerWidth;`);
    await click(switchLabel, '#pc-access-panel');
    await check('Первое включение даёт доступ к папке проекта без формы', `return ${flag}==='true' && !document.querySelector('.pc-session-picker');`);
    if (screenshot) screenshot('pc-toggle');
    await closePc();
    await send('PC разрешённое действие');
    await finished('Команда выполнена');
    assert(requested('PC разрешённое действие').messages[0].content.includes('inspect_computer_folder'));
    await send('PC обычный вопрос');
    await finished('Ответ без инструментов');
    await openPc();
    await check('Закрытие панели и обычный запрос не отзывают доступ', `return ${flag}==='true';`);
    await closePc();

    await send('PC запрещённое действие');
    await finished('Команда отклонена');
    await openPc();
    await until(`return ${journal}?.includes(${JSON.stringify(basename)}) && ${journal}?.includes('Отклонено:');`, 'В журнале нет результата и отказа');
    await check('Журнал показывает реальный вывод и отказ в доступе за пределами разрешения', `return ${flag}==='true' && ${journal}.split('Начато:').length===2;`);
    assert.equal(fs.readFileSync(path.join(folder, basename), 'utf8'), 'fixture');
    assert(!JSON.stringify(requests).includes(basename), 'Локальный вывод отправлен модели');
    await closePc();

    const delayed = 'PC запоздалый вызов';
    await send(delayed);
    for (let attempt = 0; attempt < 30 && !requested(delayed); ++attempt) {
        await new Promise(resolve => setTimeout(resolve, 40));
    }
    assert(requested(delayed), 'Не начался запрос с отложенным действием');
    await openPc();
    await click(switchLabel, '#pc-access-panel');
    await finished('Команда отклонена');
    await check('Отзыв блокирует запоздалое действие, не отменяя ответ чата', `return ${flag}==='false' && ${journal}?.includes('Права отозваны') && ${journal}.split('Начато:').length===2;`);
    await click(switchLabel, '#pc-access-panel');
    await check('Повторное включение для той же папки не требует формы', `return ${flag}==='true' && !document.querySelector('.pc-session-picker');`);
    await stop();await start();
    await openPc();
    await check('При перезапуске доступ к ПК не выдаётся автоматически', `return ${flag}==='false';`);
};
