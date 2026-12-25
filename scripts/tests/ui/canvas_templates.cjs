// Описание: UI-проверки редактора Canvas (боковая панель, форматирование, удаление) и шаблонов запросов.
module.exports = async function canvasAndTemplates({ menu, click, input, close, check, until, evaluate, wait, preview }) {
    await menu(); await click('Canvas');
    await input('.dialog input', 'Canvas UI-проверки');
    await input('.dialog textarea', '# Сохранённый Canvas');
    await click('Рядом');
    await check('Canvas показывает редактор и предпросмотр одновременно', "return document.querySelector('#canvas-content').getClientRects().length && document.querySelector('.canvas-preview h1')?.textContent==='Сохранённый Canvas';");
    await wait(200); preview('dioxus-canvas');
    await evaluate("document.querySelector('#canvas-content').setSelectionRange(2, 13);return true;");
    await click('Жирный текст');
    await until("return document.querySelector('.canvas-preview strong')?.textContent==='Сохранённый';", 'Форматирование не появилось в Canvas');
    await input('.dialog textarea', '# Сохранённый Canvas');
    await click('Сохранить');
    await click('Новый Canvas');
    await check('Кнопка «Новый Canvas» действительно открывает пустой Canvas', "return document.querySelector('.dialog input').value === '' && document.querySelector('.dialog textarea').value === '';");
    await click('Canvas UI-проверки');
    await check('Сохранённый Canvas открывается по выбору из списка', "return document.querySelector('.dialog textarea').value === '# Сохранённый Canvas';");
    await input('.dialog textarea', 'Несохранённая правка'); await close();
    await click('Остаться'); await click('Сохранить');
    await click('Действия Canvas'); await click('Удалить Canvas'); await click('Подтвердить удаление Canvas');
    await check('Canvas удаляется только после подтверждения', "return document.querySelectorAll('.canvas-list .canvas-item').length === 1 && document.querySelector('.dialog textarea').value === '';");
    await close();
    await menu();
    await check('Меню появляется после позиционирования', `
        const menu = document.querySelector('.floating-menu[data-positioned]');
        if (!menu) return false;
        const style = getComputedStyle(menu);
        const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches;
        return style.visibility === 'visible' && style.animationName === (reduced ? 'none' : 'surface-enter');
    `);
    await click('Шаблоны запросов'); await click('Создать');
    await input('.dialog .section input', 'Шаблон UI-проверки'); await input('.dialog textarea', 'Первый текст шаблона');
    await click('Добавить шаблон'); await click('Изменить шаблон'); await input('.dialog textarea', 'Исправленный шаблон'); await click('Сохранить шаблон');
    await check('Шаблон редактируется без создания дубликата', "return document.querySelectorAll('.dialog .list .section').length === 1 && document.querySelector('.dialog .list').innerText.includes('Исправленный шаблон');");
    await click('Вставить в сообщение');
    await check('Шаблон дополняет черновик без отправки', `return document.querySelector('#chat-prompt').value === ${JSON.stringify('Черновик первого чата\n\nИсправленный шаблон')};`);
};
