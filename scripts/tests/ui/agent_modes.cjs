// Проверяю единый адаптивный режим и потоковое уточнение через локальный совместимый API стенда.
module.exports=async({evaluate,click,input,check,until,screenshot,start,stop,resize,wait})=>{
 const cards = "[...document.querySelectorAll('details.team-inline')]";
 let previousCardId;
 await click('Агентность');
 await check('В меню только два режима', "return document.querySelectorAll('#agent-mode-menu [aria-label=\"Режим работы\"] .agent-mode-option').length===2;");
 await click('Адаптивный агент');
 for(const [index, mode] of ['с подтверждением','безопасный режим'].entries()){
  if(index) {
   await click('Агентность');await click('Безопасный режим');
   await click('Агентность');
   await until("return document.querySelector('#agent-mode-menu [aria-label=\"Разрешения\"] button[aria-pressed=\"true\"]')?.textContent.includes('Безопасный режим');", 'Политика разрешений не обновилась');
   await click('Адаптивный агент');
  }
  await input('#chat-prompt','Задача нового режима: проверь документы');await click('Отправить сообщение');
  await until("return document.querySelector('.agent-inline-label')?.textContent.includes('Координатор · оценка задачи');", 'Фаза координатора не отображается во время планирования');
  await until(`return !document.querySelector('button[title="Остановить ответ"]') && ${cards}.length===${index+1};`,'Адаптивный агент не завершился или задублировал карточку',30000);
  await check('Выполнен режим: '+mode,"return document.querySelector('.message.assistant .message-bubble')?.innerText.includes('Ответ расширенного режима');");
  const card = `${cards}.find(card=>card.closest('.message-turn').id!==${JSON.stringify(previousCardId ?? '')})`;
  await check('Карточка показывает компактный итог команды: '+mode, `const card=${card};return card.querySelector('summary .claude-inline-title').textContent==='Команда · 2/2' && card.dataset.state==='completed';`);
  await check('Журнал команды свёрнут по умолчанию', `const card=${card};return !card.open && card.offsetHeight<=card.querySelector('summary').offsetHeight+2;`);
  await evaluate(`const log=${card};setTimeout(()=>log.querySelector('summary').click(),0);return true;`);
  await until(`const card=${card};return card.open && card.offsetHeight>card.querySelector('summary').offsetHeight+2;`, 'Состав команды не раскрылся');
  await check('Раскрываются статусы, поручения и результат специалистов', `const details=(${card}).querySelector('.team-card-details');const rows=[...details.querySelectorAll('.team-member-row')];return rows.length===2 && rows.every(row=>row.dataset.state==='completed') && rows[0].innerText.includes('Архитектор') && rows[1].innerText.includes('Аналитик') && details.innerText.includes('Проверить документы') && details.innerText.includes('Проверенный список документов прочитан');`);
  if(screenshot) screenshot('agent-mode-'+index);
  if (!index) {
   previousCardId = await evaluate(`const log=${card};log.open=false;return log.closest('.message-turn').id;`);
  }
 }
 if (resize) {
  resize(390);await wait(350);
  await check('Карточка команды не переполняет узкое окно', "const card=document.querySelector('.team-inline[open]');return card.getBoundingClientRect().right<=innerWidth && card.scrollWidth<=card.clientWidth+1;");
  resize(1000);await wait(350);
 }
 if (stop && start) {
  await stop();await start();
  await check('Обе карточки восстановлены после перезапуска без активных специалистов', `return ${cards}.length===2 && ${cards}.every(card=>card.querySelector('summary .claude-inline-title').textContent==='Команда · 2/2' && !card.open && !card.querySelector('.team-card-stop') && card.querySelectorAll('.team-member-row[data-state=completed]').length===2);`);
 }
 await click('Агентность');await click('Обычный чат');
 await input('#chat-prompt','Исходный запрос для уточнения');await click('Отправить сообщение');
 await until("return document.querySelector('button[title=\"Остановить ответ\"]')&&document.querySelector('.message.assistant')?.innerText.includes('Потоковый ответ');",'Нет потокового ответа');
 await input('#chat-prompt','Уточнение пользователя');await click('Отправить сообщение');
 await until("return !document.querySelector('button[title=\"Остановить ответ\"]');",'Уточнение не завершилось',15000);
 await check('Уточнение текущей задачи сохранено',"return [...document.querySelectorAll('.message.user')].some(x=>x.innerText.includes('Уточнение пользователя'));");
 await check('ИИ учёл уточнение до окончательного ответа',"return document.querySelector('.message.assistant .message-bubble').innerText.includes('Уточнение учтено');");
 await check('В ответе доступна кнопка озвучивания',"return !!document.querySelector('button[title=\"Озвучить ответ\"]');");
 if (stop && start) {
  for (const [prompt, label, cancel] of [['Проверка отмены SSE','Ответ остановлен',true],['Проверка обрыва SSE','Поток прерван',false]]) {
   await input('#chat-prompt',prompt);await click('Отправить сообщение');
   await until("return !!document.querySelector('button[title=\"Остановить ответ\"]') && document.querySelector('.message.assistant')?.innerText.includes('Первый фрагмент SSE');",'Первый фрагмент не показан до завершения');
   if (cancel) await click('Остановить ответ');
   await until(`return !document.querySelector('button[title="Остановить ответ"]') && document.querySelector('.message.assistant')?.innerText.includes(${JSON.stringify(label)});`, 'Частичный ответ не сохранён');
   await check(`${label}: полученный текст остался в истории`, "const answer=document.querySelector('.message.assistant');return answer.innerText.includes('неполный ответ') && answer.innerText.includes('Первый фрагмент SSE');");
  }
  await stop();await start();
  await check('Оба неполных ответа сохранились после перезапуска', "return [...document.querySelectorAll('.message.assistant')].filter(m=>m.innerText.includes('неполный ответ') && m.innerText.includes('Первый фрагмент SSE')).length===2;");
 }
};
