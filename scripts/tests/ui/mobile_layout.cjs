// Описание: Проверки вёрстки и навигации на узком экране (390px) и пустых закладок.
const path = require('node:path');
const { execFileSync } = require('node:child_process');

module.exports = async function mobileLayout({ root, windowId, resize, wait, click, input, close, check, until, evaluate, menu, screenshot, preview }) {
    if (!windowId) return;
    resize(390); await wait(350);
    if (preview) preview('dioxus-mobile');
    await click('Открыть меню'); await click('Настройки');
    await wait(250);
    if (preview) preview('dioxus-mobile-settings');
    for (const section of ['Профиль и аккаунт','Персонализация','Модели','История','Обновления','О приложении']) {
        await click(section);
        await check('Узкий экран: ' + section, "return document.documentElement.scrollWidth <= innerWidth && document.querySelector('.dialog').getBoundingClientRect().right <= innerWidth;");
        await click('Назад к настройкам');
    }
    await close();
    for (const section of ['Рабочие пространства','Чаты','Материалы','Защищённые чаты']) {
        await click('Открыть меню');
        await click(section);
        if (section === 'Рабочие пространства') await click('Все проекты');
        if (section === 'Чаты') await click('Все чаты');
        await check('Узкий экран: ' + section, "return document.documentElement.scrollWidth <= innerWidth && !!document.querySelector('.dialog');");
        await close();
    }
    await click('Открыть меню');
    await wait(300);
    execFileSync('niri', ['msg', 'action', 'screenshot-window', '--id', String(windowId), '--path', path.join(root, 'mobile-drawer.png')]);
    await click('Настройки'); await click('Профиль и аккаунт');
    await click('Изменить имя'); await input('input.profile-name-input', 'Имя на узком экране');
    screenshot('mobile-profile-name');
    await evaluate("setTimeout(()=>{const active=document.activeElement;document.querySelector('.dialog-account')?.focus({preventScroll:true});if(document.activeElement===active&&active?.blur)active.blur();},0);return true;");
    await until("return document.querySelector('.profile-name span:first-child')?.textContent==='Имя на узком экране';", 'Ник не сохранился в узком окне');
    await close();
    resize(1000); await wait(350);
    await menu(); await click('Закладки');
    execFileSync('niri', ['msg', 'action', 'screenshot-window', '--id', String(windowId), '--path', path.join(root, 'desktop-empty-bookmarks.png')]);
};
