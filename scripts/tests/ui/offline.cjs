// Один и тот же набор событий выполняется в настоящих WebKitGTK и Android WebView.
// Не подменяет хранилище: имя, Canvas и черновик проходят через Rust и SQLCipher.
module.exports = async function offline({
  evaluate,
  click,
  input,
  check,
  close,
  until,
}) {
  await until(
    "return document.querySelector('.app')?.dataset.ready==='true';",
    "История не открылась",
    20000,
  );
  await click("Агентность");
  // Android сначала измеряет и размещает меню: скрытый первый кадр не содержит innerText.
  await until("const menu=document.querySelector('#agent-mode-menu');return !!menu && getComputedStyle(menu).visibility==='visible';", "Меню агентностей не появилось");
  await check("В меню единый адаптивный режим и обычный чат", "const menu=document.querySelector('#agent-mode-menu');const modes=[...menu.querySelectorAll('.agent-mode-option .agent-mode-copy > span')].map(node=>node.textContent);return modes.join('|')==='Обычный чат|Адаптивный агент' && !menu.querySelector('#verification-trigger');");
  await click("Адаптивный агент");
  await check("Адаптивный агент выбран", "return document.querySelector('#agent-mode-trigger').textContent.includes('Агент');");
  await click("Агентность");await click("Обычный чат");
  await check("Обычный чат выбран", "return document.querySelector('#agent-mode-trigger').textContent.includes('Чат');");
  await input("#chat-prompt", "Черновик общего UI-теста");
  await click("Открыть меню");
  await click("Настройки");
  for (const section of [
    "Профиль и аккаунт",
    "Персонализация",
    "Модели",
    "История",
    "Обновления",
    "О приложении",
  ]) {
    await click(section);
    await check(
      "Открывается " + section,
      `return document.querySelector('#dialog-title')?.textContent===${JSON.stringify(section)};`,
    );
    await check(
      "Окно помещается в видимую область: " + section,
      "const r=document.querySelector('.dialog').getBoundingClientRect();return r.left>=-1&&r.right<=innerWidth+1&&r.top>=-1&&r.bottom<=innerHeight+1;",
    );
    if (section === "Профиль и аккаунт") {
      await click("Изменить имя");
      await input("input.profile-name-input", "UI Test");
      await evaluate("setTimeout(()=>document.querySelector('.dialog-account').focus({preventScroll:true}),0);return true;");
      await until("return document.querySelector('.profile-name span:first-child')?.textContent==='UI Test';", "Имя не сохранилось при выходе из поля");
      await check(
        "Имя сохранено через Rust",
        "return document.querySelector('.profile-name').textContent.includes('UI Test');",
      );
    }
    if (section === "Персонализация") {
      await click("Память обо мне");
      await click("Добавить запись");
      await input('input[aria-label="Запись памяти"]', "Предпочитаю короткие ответы");
      await click("Сохранить запись");
      await check("Запись появилась в редакторе памяти", "return document.querySelector('.dialog').innerText.includes('Предпочитаю короткие ответы');");
      await click("Изменить запись");
      await input('input[aria-label="Запись памяти"]', "Предпочитаю подробные ответы");
      await click("Сохранить запись");
      await check("Правка памяти сохранена", "return document.querySelector('.dialog').innerText.includes('Предпочитаю подробные ответы');");
      await close();
      await until("return document.querySelector('#dialog-title')?.textContent==='Персонализация' && !document.querySelector('.dialog [aria-label^=Изменить][aria-label$=запись]');", "Редактор памяти не закрылся");
    }
    if (section === "Модели")
      await check(
        "Кнопки моделей внутри карточек",
        "return [...document.querySelectorAll('.model-card')].every(c=>{const b=c.querySelector('button').getBoundingClientRect(),r=c.getBoundingClientRect();return b.right<=r.right+1&&b.bottom<=r.bottom+1;});",
      );
    if (section === "О приложении") {
      await click("Сохранить диагностику");
      await until(
        "return document.querySelector('.snackbar')?.innerText.includes('Диагностика сохранена');",
        "Диагностика не создана",
      );
      await check(
        "Диагностический архив создан",
        "return document.querySelector('.snackbar').innerText.includes('.zip');",
      );
    }
    await click("Назад к настройкам");
  }
  await click("Интеграции");
  await check("В настройках есть презентация интеграции OneFast", `
    return document.querySelector('#dialog-title')?.textContent === 'Интеграции'
      && document.querySelector('.integration-offer h2')?.textContent === 'Xopilot × OneFast'
      && document.querySelector('.integration-icon .material-icons[data-icon=hub_outlined]')?.textContent === String.fromCodePoint(0xe9f4)
      && document.querySelectorAll('.integration-benefits li').length === 2;
  `);
  await check("Карточка OneFast помещается на узком экране во всех семи темах", `
    const app = document.querySelector('.app');
    const theme = app.dataset.theme;
    const list = document.querySelector('.integrations-list');
    const card = list.querySelector('.integration-offer');
    list.style.maxWidth = '260px';
    try {
      return ['light', 'dark', 'midnight', 'ocean', 'forest', 'lavender', 'sunset'].every(name => {
        app.dataset.theme = name;
        const bounds = card.getBoundingClientRect();
        return getComputedStyle(card).backgroundImage.startsWith('linear-gradient')
          && parseFloat(getComputedStyle(card.querySelector('h2')).fontSize) >= 20
          && [...card.querySelectorAll('button, li')].every(node => {
            const rect = node.getBoundingClientRect();
            return rect.left >= bounds.left - 1 && rect.right <= bounds.right + 1;
          });
      });
    } finally {
      app.dataset.theme = theme;
      list.style.removeProperty('max-width');
    }
  `);
  await click("Показывать предложения интеграций");
  await check("Предложение можно скрыть, сохранив доступ к интеграции", `
    return !document.querySelector('.integration-offer')
      && document.querySelector('.integration-compact')?.textContent.includes('OneFast')
      && document.querySelector('.integration-offers[aria-checked=false] .preference-switch-track');
  `);
  await click("Показывать предложения интеграций");
  await click("Подключить OneFast");
  await until("return document.querySelector('input[type=url]')?.value === 'https://api.onefast.ai/v1' && !document.querySelector('.api-key-wrap input')?.disabled;", "Быстрое подключение не выбрало OneFast в общей форме");
  await click("OpenRouter");
  await input('.api-key-wrap input', 'fixture-key-for-openrouter');
  await click("OneFast");
  await until("return document.querySelector('.onefast-console-link') && !document.querySelector('.api-key-wrap input')?.disabled;", "Форма OneFast не открылась");
  await check("OneFast использует общую форму и очищает ключ прежнего провайдера", `
    const form = document.querySelector('.api-settings');
    const url = form.querySelector('input[type=url]');
    const key = form.querySelectorAll('.api-key-wrap input');
    return form.querySelector('.api-presets-grid .active strong')?.textContent === 'OneFast'
      && url?.value === 'https://api.onefast.ai/v1' && key.length === 1 && key[0].value === ''
      && !form.querySelector('input[placeholder="Идентификатор модели"]')
      && !form.querySelector('.onefast-card') && form.textContent.includes('Подключить провайдера');
  `);
  await click("Новое подключение");
  await click("Назад к настройкам");
  await click("Назад к настройкам");
  await close();
  await check(
    "Разделы не теряют черновик",
    "return document.querySelector('#chat-prompt').value==='Черновик общего UI-теста';",
  );
  if (
    await evaluate(
      "const b=document.querySelector('button[title=\"Действия чата\"]');return !!b&&b.getClientRects().length>0;",
    )
  ) {
    await click("Действия чата");
  }
  await click("Canvas");
  await input(".dialog input", "Общий UI Canvas");
  await input(".dialog textarea", "Текст, сохранённый общим UI-тестом");
  await click("Сохранить");
  for (const format of ["docx", "xlsx"]) {
    await click("Действия Canvas");
    await click("Экспорт ." + format);
    await until(
      `return document.querySelector('.dialog [role=status]')?.innerText.includes('.${format}');`,
      "Экспорт не завершился",
    );
    await check(
      "Canvas экспортирован в " + format,
      `return document.querySelector('.dialog [role=status]').innerText.includes('.${format}');`,
    );
  }
  await click("Новый Canvas");
  await until("return document.querySelector('.canvas-list .canvas-item[aria-current=true]')?.textContent.includes('Новый документ') && !document.querySelector('.dialog textarea')?.value;", "Новый документ не открылся");
  await click("Общий UI Canvas");
  await check(
    "Canvas сохранён и открыт повторно",
    "return document.querySelector('.dialog textarea').value==='Текст, сохранённый общим UI-тестом';",
  );
  await click("Новый Canvas");
  await input(".dialog input", "Рисунок UI-проверки");
  await click("Вид Canvas");
  await click("Рисунок");
  await until("return document.querySelector('[data-export]')?.disabled === false;", "Холст не загрузился");
  // Эмулируем последовательность касания в настоящем WebView и проверяем пиксели.
  await evaluate(`
    const canvas = document.querySelector('.drawing-surface');
    const rect = canvas.getBoundingClientRect();
    for (const [type, x] of [['pointerdown', .25], ['pointermove', .5], ['pointerup', .75]]) {
      canvas.dispatchEvent(new PointerEvent(type, {
        pointerId: 1, pointerType: 'touch', button: 0,
        clientX: rect.left + rect.width * x, clientY: rect.top + rect.height / 2,
      }));
    }
    return true;
  `);
  const hasInk = `const c=document.querySelector('.drawing-surface');
    return c.getContext('2d').getImageData(c.width/2,c.height/2,1,1).data[0]<100;`;
  await check("Canvas отображает штрих", hasInk);
  await click("Отменить штрих");
  await check("Отмена убирает штрих", `return !(() => { ${hasInk} })();`);
  await click("Вернуть штрих");
  await check("Повтор возвращает штрих", hasInk);
  await click("Сохранить");
  await until("return document.querySelector('.dialog [role=status]')?.innerText==='Canvas сохранён';", "Рисунок не сохранился");
  await click("Новый Canvas");
  await until("return !!document.querySelector('.canvas-list .canvas-item[title^=Рисунок]');", "Сохранённого рисунка нет в списке Canvas");
  await click("Рисунок UI-проверки");
  await check("Сохранённые штрихи Canvas открываются повторно", hasInk);
  await click("Экспорт PNG");
  await check("Рисунок экспортируется в PNG", "return document.querySelector('.dialog [role=status]')?.innerText.endsWith('.png');");
  await close();
};
