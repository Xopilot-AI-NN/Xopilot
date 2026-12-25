// Описание: Новые сценарии агента, автоматического профиля и настоящей локальной Gemma.
const fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict');
async function checkChatMenu({evaluate,wait,click,check,until,resize}) {
    resize(1000);await wait(350);
    if(await evaluate("return !!document.querySelector('button[title=\"Закрыть поиск\"]');"))await click('Закрыть поиск');
    await click('Действия чата');
    await until("return !!document.querySelector('#chat-tools-menu[data-positioned]') && !!document.activeElement?.closest('#chat-tools-menu');", 'Меню действий чата не получило фокус');
    await check('Фокус меню пропускает скрытую кнопку нового чата', "return document.activeElement?.lastChild?.textContent.trim()==='Редактировать и перенести чат';");
    resize(390);await wait(350);
    await check('Открытое меню следует за кнопкой действий при изменении ширины', "const menu=document.querySelector('#chat-tools-menu').getBoundingClientRect(),anchor=document.querySelector('#chat-tools-toggle').getBoundingClientRect();return menu.left>=0&&menu.right<=innerWidth&&menu.top>=anchor.bottom;");
    if (await evaluate("return innerWidth<600;")) {
        await evaluate("document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:'Home',bubbles:true}));return true;");
        await check('На узком экране новый чат доступен и с клавиатуры', "return document.activeElement?.lastChild?.textContent.trim()==='Новый чат' && document.activeElement.getBoundingClientRect().height>=44;");
    }
    await evaluate("setTimeout(()=>document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true})),0);return true;");await wait(200);
    await check('Escape закрывает меню и возвращает фокус кнопке действий', "return !document.querySelector('#chat-tools-menu') && document.activeElement?.id==='chat-tools-toggle';");
    resize(1000);await wait(350);
}

async function checkAgentActivity({root,evaluate,wait,click,input,close,check,until,screenshot}) {
    const project=path.join(root,'agent-project');fs.mkdirSync(project);fs.writeFileSync(path.join(project,'example.txt'),'До действий агента');
    await click('Открыть меню'); await click('Рабочие пространства'); await click('Все проекты');await click('Новое пространство');
    await input('.workspaces-form input[required]','Проект агента');await input('.dialog input[placeholder="/home/user/project"]',project);await click('Создать пространство');await click('Чаты','.workspaces-sections');await click('Привязать текущий чат');await close();
    await click('Агентность');
    await until("return !!document.querySelector('#agent-mode-menu[data-positioned]');", 'WebKit не разместил меню агента');
    await check('Меню агента помещается в экран',"const r=document.querySelector('#agent-mode-menu').getBoundingClientRect();return r.left>=0&&r.top>=0&&r.right<=innerWidth&&r.bottom<=innerHeight;");
    await click('Адаптивный агент');await input('#chat-prompt','Измени example.txt');await click('Отправить сообщение');await click('Пауза');
    await check('Текущий этап и пауза размещены в ленте', "return !!document.querySelector('.messages .agent-inline')&&!document.querySelector('.composer-area .agent-status');");
    await wait(650);
    await check('Пауза удерживает следующие действия агента',"return !document.querySelector('.chat-approval')&&!![...document.querySelectorAll('button')].find(x=>x.innerText.includes('Продолжить'));");
    assert.equal(fs.readFileSync(path.join(project,'example.txt'),'utf8'),'До действий агента');
    await click('Продолжить');await until("return !!document.querySelector('.chat-approval');",'Нет подтверждения чтения или записи');
    if (await evaluate("return !!document.querySelector('.agent-action[data-tool=read_project_file][data-state=approval]');")) {
        await click('Разрешить действие');
        await until("return !!document.querySelector('.agent-action[data-tool=write_project_file][data-state=approval]');",'Нет подтверждения записи');
    }
    await check('Журнал показывает чтение и ожидание записи конкретного файла', `
        const read = document.querySelector('.agent-action[data-tool=read_project_file][data-state=completed]');
        const write = document.querySelector('.agent-action[data-tool=write_project_file][data-state=approval]') || document.querySelector('.chat-approval');
        return !!read?.textContent.includes('example.txt') && !!write?.textContent.includes('example.txt');
    `);
    await check('Подтверждение показывает конкретную запись до изменения файла',"return document.querySelector('.approval-details').innerText.includes('example.txt')&&document.querySelector('.approval-details').innerText.includes('Изменено агентом');");
    assert.equal(fs.readFileSync(path.join(project,'example.txt'),'utf8'),'До действий агента');
    await click('Разрешить действие');await until("return !document.querySelector('button[title=\"Остановить ответ\"]');",'Агент не завершился');
    assert.equal(fs.readFileSync(path.join(project,'example.txt'),'utf8'),'Изменено агентом');
    await check('Результат агента появляется после выполнения инструмента',"return document.querySelector('.message.assistant').innerText.includes('Файл изменён агентом');");
    await input('#chat-prompt','Ещё одна правка');await click('Отправить сообщение');await until("return !!document.querySelector('.chat-approval');",'Нет повторного подтверждения');await click('Отклонить');
    await until("return !document.querySelector('button[title=\"Остановить ответ\"]');",'Агент не обработал отказ');
    assert.equal(fs.readFileSync(path.join(project,'example.txt'),'utf8'),'Изменено агентом');
    await check('Отказ оставляет файл нетронутым',"return document.querySelector('.message.assistant').innerText.includes('Действие отклонено');");
    await check('Действия сохраняются в ленте без уведомления «Ответ готов»', `
        const action=document.querySelector('.agent-action[data-tool=read_project_file][data-state=completed]');
        const artifact=document.querySelector('.agent-action[data-tool=write_project_file][data-state=completed]');
        return !!action&&!action.open&&!action.querySelector('.action-technical')?.open
            && !!artifact?.querySelector('summary')?.textContent.includes('example.txt')
            && !!document.querySelector('.agent-action[data-tool=write_project_file][data-state=failed]')
            && !document.querySelector('.composer-area .task-completion,.agent-inline');
    `);
    const firstRead = "[...document.querySelectorAll('.agent-action[data-tool=read_project_file][data-state=completed]')].at(-1)";
    await evaluate(`setTimeout(()=>{const card=${firstRead};const log=card.closest('.chat-work-log');if(log)log.open=true;card.open=true;const tech=card.querySelector('.action-technical summary');if(tech)tech.click();},0);return true;`);
    await until(`const details=(${firstRead})?.querySelector('.action-technical');return !details||(details.open&&!!details.querySelector('pre')?.getClientRects().length);`, 'Технические детали действия не раскрылись');
    await check('Результат чтения и аргументы разделены', `const card=${firstRead};const res=card.querySelector('.work-tool-result pre');const tech=card.querySelector('.action-technical pre');return !res||res.textContent.includes('До действий агента')&&(!tech||tech.textContent.includes('example.txt'));`);
    await evaluate(`(${firstRead}).scrollIntoView({block:'center'});return true;`);
    await wait(240);
    screenshot('work-log-tool-result');
    await evaluate(`setTimeout(()=>{const card=${firstRead};const log=card.closest('.chat-work-log');if(log)log.querySelector('summary').click();else card.open=false;},0);return true;`);
    await until(`const card=${firstRead};const log=card.closest('.chat-work-log');return log?!log.open:!card.open;`, 'Журнал работы не свернулся');
    screenshot('desktop-agent-actions');
    await click('Агентность');await click('Обычный чат');
}

module.exports=async function({root,evaluate,wait,click,input,close,check,until,resize,requests,modelDirectory,screenshot}){
    await checkChatMenu({evaluate,wait,click,check,until,resize});
    await checkAgentActivity({root,evaluate,wait,click,input,close,check,until,screenshot});
    await input('#chat-prompt','Черновик автоматического профиля');
    const accountRequests=requests.length;
    await checkProfile({evaluate,wait,click,input,close,check,until,resize,requests,screenshot});
    await check('Карточки действий находятся в ленте и показывают результаты', `
        const completed = document.querySelector('.messages .agent-action[data-state=completed]');
        const failed = document.querySelector('.messages .agent-action[data-state=failed]');
        return !!completed && !!failed
            && !document.querySelector('.composer-area .chat-work-activity, .composer-area .chat-work-log, .composer-area .agent-action, .composer-area .agent-trace');
    `);
    const model=process.env.XOPILOT_TEST_MODEL;
    if(model){
        // Отдельный Rust-стенд проверяет тот же поток импорта; UI проверяет одиночный chooser.
        require('node:child_process').execFileSync('cargo',['run','-p','xopilot','--no-default-features','--example','model_import_smoke','--',model],{cwd:path.resolve(__dirname,'../..'),env:{...process.env,CARGO_BUILD_JOBS:'2',XOPILOT_MODELS_DIR:modelDirectory},stdio:'pipe',timeout:120000});
        await click('Выбор модели'); await click('Каталог моделей');
        await check('Импорт — один выбор файла без ручного пути и выбора Gemma', "return document.querySelectorAll('#model-file-picker').length===1&&document.querySelector('#model-file-picker').accept==='.litertlm'&&!document.querySelector('.model-import-panel');");
        await until("return !![...document.querySelectorAll('.model-card button')].find(x=>x.innerText==='Выбрать');",'Импорт модели не завершился',60000);
        await click('Выбрать');await close();await click('Новый чат');await input('#chat-prompt','What is 2 + 2? Reply with just the number.');await click('Отправить сообщение');
        await until("return !document.querySelector('button[title=\"Остановить ответ\"]')&&!!document.querySelector('.message.assistant');",'Локальная генерация не завершилась',90000);
        await check('Gemma отвечает в настоящем UI без API',"return document.querySelector('.message.assistant .message-bubble').innerText.trim()==='4'&&document.querySelector('.model-name').innerText.includes('Gemma4-e2b');");
        assert.equal(requests.length,accountRequests,'Локальная модель не должна обращаться к HTTP API');
        await click('Выбор модели');await click('Каталог моделей');await click('Освободить память');await close();
    }
};


module.exports.chatMenu = checkChatMenu;

async function checkProfile({evaluate,wait,click,input,close,check,until,resize,requests,screenshot}) {
    const accountRequests=requests.length;
    await click('Аккаунт');
    await check('Локальный профиль отделён от аккаунта', "return document.querySelector('.profile-device-badge')?.textContent==='На этом устройстве'&&document.querySelector('.account-connection')?.textContent==='Не подключён'&&!document.querySelector('.account-local-trigger,.local-account-panel');");
    await check('Размер диалога сохранён, ник и аватар редактируются напрямую', "const d=document.querySelector('.dialog-account'),r=d.getBoundingClientRect();return Math.abs(r.width-Math.min(798,innerWidth-64))<1&&Math.abs(r.height-Math.min(708,innerHeight-48))<1&&!!d.querySelector('button.profile-name')&&!!d.querySelector('label.profile-avatar-action input[type=file]')&&d.querySelectorAll('.profile-statistics .profile-stat').length===3;");
    screenshot('profile-desktop');
    const layout = await evaluate(`const body=document.querySelector('.dialog-account .dialog-body');return {viewport:innerHeight,height:body.clientHeight,scroll:body.scrollTop,cards:[...body.querySelectorAll('.profile-identity,.cloud-account-card,.profile-details,.profile-usage')].map(card=>card.getBoundingClientRect().toJSON())};`);
    await check('Заголовок профиля виден, четыре карточки выровнены', `
        const dialog=document.querySelector('.dialog-account');
        const body=dialog.querySelector('.dialog-body').getBoundingClientRect();
        const cards=[...dialog.querySelectorAll('.profile-identity,.cloud-account-card,.profile-details,.profile-usage')].map(card=>card.getBoundingClientRect());
        const title=dialog.querySelector('#profile-local-title').getBoundingClientRect();
        return cards.length===4 && cards[0].top>=body.top && title.top>=cards[0].top
            && cards[3].bottom<=body.bottom && cards.every(card=>Math.abs(card.left-cards[0].left)<1 && Math.abs(card.right-cards[0].right)<1);
    `).catch(error=>{throw Error(error.message+' '+JSON.stringify(layout));});
    const leaveField = async () => {
        await evaluate("setTimeout(()=>{const active=document.activeElement;document.querySelector('.dialog-account')?.focus({preventScroll:true});if(document.activeElement===active&&active?.blur)active.blur();},0);return true;");
        await wait(170);
    };
    await click('Изменить возраст');
    await check('Возраст редактируется в той же строке без дополнительных кнопок', `
        const field=document.querySelector('#profile-age-input');
        const row=document.querySelector('.profile-age-row');
        return !!field && document.activeElement===field && !row.querySelector('button') && row.clientHeight<=44;
    `);
    screenshot('profile-age-desktop');
    await input('.profile-age-input','131');
    await leaveField();
    await until("return !!document.querySelector('#profile-age-error');", 'Подсказка о неверном возрасте не появилась');
    await check('Неверный возраст остаётся в поле и подсвечивается', "return document.querySelector('#profile-age-error')?.textContent.includes('от 0 до 130')&&document.querySelector('#profile-age-input').value==='131';");
    await evaluate("document.querySelector('#profile-age-input').focus();return true;");
    await input('.profile-age-input','42');
    await leaveField();
    await check('При выходе из поля возраст сохраняется автоматически', "return document.querySelector('.profile-age-value').innerText.includes('42') && !document.querySelector('#profile-age-input');");
    await close();
    await click('Аккаунт');
    await check('Возраст сохранился после повторного открытия профиля', "return document.querySelector('.profile-age-value').innerText.includes('42');");
    await click('Изменить возраст');
    await input('.profile-age-input','');
    await leaveField();
    await check('Пустое поле при выходе удаляет возраст', "return document.querySelector('.profile-age-value').innerText.includes('Не указан');");
    await click('Изменить имя');
    await check('Ник редактируется на месте и сразу получает фокус', "return document.activeElement===document.querySelector('.profile-name-input')&&!document.querySelector('.profile-identity-copy button');");
    screenshot('profile-name-desktop');
    await input('.profile-name-input','   ');
    await leaveField();
    await check('Пустой ник не сохраняется', "return !!document.querySelector('#profile-name-error')&&!!document.querySelector('.profile-name-input');");
    await evaluate("document.querySelector('.profile-name-input').focus();return true;");
    await input('.profile-name-input','Ник UI-проверки');
    await leaveField();
    await check('Ник сохраняется при выходе из поля', "return document.querySelector('.profile-name span:first-child')?.textContent==='Ник UI-проверки'&&!document.querySelector('.profile-name-input');");
    await check('Кнопки входа одинаковые, регистрация отдельной строкой', "const a=document.querySelectorAll('.account-auth-actions button'),r=a[0].getBoundingClientRect(),s=a[1].getBoundingClientRect(),register=document.querySelector('.account-register');return a.length===2&&Math.abs(r.width-s.width)<1&&Math.abs(r.height-s.height)<1&&Math.abs(r.top-s.top)<1&&getComputedStyle(a[0]).backgroundColor===getComputedStyle(a[1]).backgroundColor&&register.getBoundingClientRect().top>=r.bottom&&register.innerText.includes('Нет аккаунта?');");
    await click('Создать аккаунт');
    await check('Регистрация по почте остаётся серверной', "return document.querySelector('.account-auth-form input[type=email]')!==null&&document.querySelectorAll('.account-auth-form input[type=password]').length===2;");
    await click('Отмена');
    let expectedName='Ник UI-проверки';
    resize(390);await wait(400);
    if(await evaluate("return innerWidth<=449;")){
        await check('На узком экране карточки профиля и кнопки входа помещаются по ширине', `
            const body=document.querySelector('.dialog-account .dialog-body');
            const buttons=[...body.querySelectorAll('.account-auth-actions button')].map(button=>button.getBoundingClientRect());
            return body.scrollWidth<=body.clientWidth && buttons[0].bottom<=buttons[1].top && Math.abs(buttons[0].width-buttons[1].width)<1;
        `);
        screenshot('profile-narrow');
        await click('Изменить возраст');
        await check('Поле возраста помещается в одну строку на узком экране', `
            const row=document.querySelector('.profile-age-row');
            const field=row.querySelector('#profile-age-input').getBoundingClientRect();
            const label=row.querySelector('label').getBoundingClientRect();
            return row.clientHeight<=44 && label.right<=field.left && field.right<=row.getBoundingClientRect().right;
        `);
        screenshot('profile-age-narrow');
        await input('.profile-age-input','21');
        await leaveField();
        await check('На узком экране возраст тоже сохраняется при выходе из поля', "return document.querySelector('.dialog-account .profile-age-value')?.innerText.includes('21')&&!document.querySelector('#profile-age-input');");
        await click('Изменить имя');
        await check('Поле ника помещается в карточке на узком экране', `
            const field=document.querySelector('.profile-name-input').getBoundingClientRect();
            const card=document.querySelector('.profile-identity').getBoundingClientRect();
            return field.left>=card.left && field.right<=card.right;
        `);
        screenshot('profile-name-narrow');
        expectedName='Ник на узком экране';
        await input('.profile-name-input',expectedName);
        await leaveField();
    }
    resize(1000);await wait(350);await close();
    await click('Настройки');
    await click('Профиль и аккаунт');
    await check('Из настроек открывается профиль с тем же оформлением', `
        const dialog=document.querySelector('.dialog-account');
        const age=dialog?.querySelector('.profile-age-value');
        const register=dialog?.querySelector('.account-register-link');
        const actions=dialog?.querySelector('.account-auth-actions');
        const header=dialog?.querySelector('.dialog-status');
        const local=dialog?.querySelector('.profile-identity')?.getBoundingClientRect();
        const body=dialog?.querySelector('.dialog-body')?.getBoundingClientRect();
        return !!age && !!register && !!header && local.top>=body.top
            && getComputedStyle(age).display==='inline-flex'
            && getComputedStyle(register).borderTopWidth==='0px'
            && getComputedStyle(actions).display==='grid'
            && getComputedStyle(header).display==='none';
    `);
    await check('Ник сохранился после повторного открытия профиля', `return document.querySelector('.profile-name span:first-child')?.textContent===${JSON.stringify(expectedName)};`);
    screenshot('profile-from-settings');
    await click('Назад к настройкам');
    await close();
    assert.equal(requests.length,accountRequests,'Профиль не должен обращаться к серверу без нажатия входа');
}

module.exports.profile = checkProfile;

module.exports.agentActivity = checkAgentActivity;
