// Описание: UI-проверки SSE-потока, очереди, редактирования сообщения, закладок, экспорта и черновиков.
const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');

module.exports = async function chatStream({
    root, server, requests, menu, click, input, close, check, until, wait,
    openModelCatalog, connectApi, selectCatalogModel, checkChatControls, start, stop, preview,
}) {
    await openModelCatalog(); await click('Подключить API');
    await input('.dialog input[type=password]', 'test-key-only'); await click('OpenRouter');
    await check('Смена провайдера очищает прежний ключ', "return document.querySelector('.dialog input[type=password]').value === '';");
    await close(); await click('Остаться');
    await connectApi(`http://127.0.0.1:${server.address().port}/v1`);
    await selectCatalogModel('interface-test');
    await input('#chat-prompt', 'Вопрос UI-проверки'); await click('Отправить сообщение');
    await until("return document.querySelector('.message.assistant')?.innerText.includes('Потоковый ответ');", 'Первый SSE-фрагмент не появился');
    await check('Ответ отображается по мере получения SSE', "return !!document.querySelector('button[title=" + JSON.stringify('Остановить ответ') + "]') && document.querySelector('.message.assistant').innerText.includes('Потоковый ответ');");
    await check('Можно писать пока ИИ отвечает', "return !document.querySelector('#chat-prompt').disabled;");
    await input('#chat-prompt', 'Следующий запрос из очереди');
    await click('Отправить сообщение');
    await check('Сообщение из очереди сразу видно в истории', "return [...document.querySelectorAll('.message-turn .user .message-bubble')].some(x=>x.innerText==='Следующий запрос из очереди');");
    await input('#chat-prompt', 'Новый черновик во время ответа');
    await until("return !document.querySelector('button[title=" + JSON.stringify('Остановить ответ') + "]');", 'Ответ не завершился');
    await check('Ответы не стирают новый черновик', "return document.querySelector('#chat-prompt').value === 'Новый черновик во время ответа';");
    assert(requests.some(request => request.messages.some(message => message.role === 'user' && message.content === 'Следующий запрос из очереди')), 'Очередь не отправлена на сервер');
    await check('Уточнение из очереди завершает ответ', "return document.querySelectorAll('.message.assistant').length === 1 && document.querySelector('.message.assistant').innerText.includes('окончание ответа');");
    await input('#chat-prompt', '');
    await wait(200); preview('dioxus-main');
    await click('Изменить сообщение');
    await input('textarea[aria-label="Текст сообщения"]', 'Правка, которую отменили'); await click('Отмена');
    await click('Изменить сообщение');
    await check('Отмена редактирования восстанавливает сохранённое сообщение', "return document.querySelector('textarea[aria-label=" + JSON.stringify('Текст сообщения') + "]').value.includes('Следующий запрос из очереди');");
    await click('Отмена'); await click('Действия сообщения'); await click('В закладки');
    await menu(); await click('Закладки');
    await check('Закладки показывают только отмеченные сообщения', "return document.querySelectorAll('.message').length === 1 && document.querySelector('.message').classList.contains('assistant');");
    await input('input[aria-label="Поиск по сообщениям"]', 'ничегонесовпадает');
    await check('Поиск без совпадений объясняет пустую ленту', "return document.querySelector('.search-empty')?.innerText.includes('Ничего не найдено');");
    await click('Закрыть поиск');
    await checkChatControls();
    await menu();
    const notificationStarted = Date.now();
    await click('Экспортировать чат');
    assert(fs.readdirSync(path.join(root, 'data', 'exports')).some(name => name.endsWith('.md')));
    await check('Уведомление показывается перед автоматическим закрытием', "return !!document.querySelector('.snackbar');");
    await until("return !document.querySelector('.snackbar');", 'Уведомление не исчезло через 3 секунды', 4300);
    assert(Date.now() - notificationStarted >= 2600 && Date.now() - notificationStarted < 4500);
    await check('Уведомление закрывается через 3 секунды', "return !document.querySelector('.snackbar');");
    await input('#chat-prompt', 'Ответ для отмены'); await click('Отправить сообщение'); await click('Остановить ответ');
    await until("return !document.querySelector('button[title=" + JSON.stringify('Остановить ответ') + "]');", 'Отмена не завершилась');
    await check('После остановки ввод снова доступен', "return !document.querySelector('#chat-prompt').disabled;");
    await click('Открыть меню'); await click('Чаты'); await click('Новый чат'); await input('#chat-prompt', 'Черновик после перезапуска');
    await wait(700); await stop(); await start();
    await check('Черновик переживает перезапуск приложения', "return document.querySelector('#chat-prompt').value === 'Черновик после перезапуска';");
};
