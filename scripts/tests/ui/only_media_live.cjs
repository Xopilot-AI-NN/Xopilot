// Описание: Целевые прогоны: avatar, web-tools, live-model, cache.
const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const replySeries = require('./reply_series.cjs');

module.exports = async function run(ctx) {
    const {
        repository, getAppPid,
        root, server, requests, results, catalogLoads, getWindowId, modelDirectory,
        evaluate, until, click, input, check, close, screenshot, preview, menu,
        openModelCatalog, connectApi, selectCatalogModel, checkChatControls,
        start, stop, resize, wait,
    } = ctx;
    const windowId = getWindowId();

    if (process.env.XOPILOT_AVATAR_UI_ONLY) {
        for (let i=0; i<6; i++) {
            if (windowId && i > 0 && i <= 3) {
                const width=i===3 ? 1000 : 390;
                resize(width, i===2 ? 565 : 767);
                await until(`return Math.abs(innerWidth-${width})<12;`, 'Не изменился размер окна Live');
            }
            await click('Live — голосовой разговор');
            await until("return !!document.querySelector('.live-avatar[data-ready=true]');", 'Модель не открылась').catch(async error=>{
                console.error(await evaluate("return [typeof window.xopilotAvatar, document.querySelector('.live-avatar output')?.textContent, !!document.createElement('canvas').getContext('webgl2')];"));
                throw error;
            });
            await check('Размер и положение Live', `
                const rect=document.querySelector('.live-panel').getBoundingClientRect();
                const canvas=document.querySelector('.live-avatar canvas');
                return canvas.width>0 && canvas.height>0 && rect.right<=innerWidth &&
                    (innerWidth<980 || innerHeight<580 || rect.left>=document.querySelector('.main').getBoundingClientRect().right);
            `);
            if (windowId && (i===1 || i===2)) {
                await until("return !!document.querySelector('#call-model-choice');", 'Не загрузился выбор модели Live');
                await check('Кнопки разговора и захвата видны сразу на узком экране', `
                    const panel=document.querySelector('.live-panel');
                    const controls=panel.querySelectorAll('.live-start,.live-tools button,.live-close,#call-model-choice');
                    const bounds=panel.getBoundingClientRect();
                    return controls.length===7 && !panel.scrollTop && panel.scrollWidth<=panel.clientWidth &&
                        bounds.bottom<=innerHeight && bounds.top>=0 && Array.from(controls).every(button=>{
                            const r=button.getBoundingClientRect();
                            return r.height>0 && r.top>=bounds.top && r.bottom<=bounds.bottom && r.right<=bounds.right;
                        });
                `);
                await check('Приветствие не перекрывает шапку и панель Live', `
                    const empty=document.querySelector('.chat-body > .empty');
                    if (!empty?.getClientRects().length) return true;
                    const top=document.querySelector('.chat-header').getBoundingClientRect().bottom;
                    const bottom=document.querySelector('.live-panel').getBoundingClientRect().top;
                    return Array.from(empty.children).every(child=>{
                        const r=child.getBoundingClientRect();
                        return !r.height || (r.top>=top && r.bottom<=bottom);
                    });
                `);
                screenshot(i===1?'live-mobile':'live-compact');
            }
            if (i===0) {
                await check('Проводник WebKit получает выбор VRM без подмены файла', `
                    const input=document.querySelector('.live-avatar input');
                    let intercepted=false;
                    const intercept=()=>{intercepted=true;};
                    window.addEventListener('click',intercept);
                    input.addEventListener('click',event=>event.preventDefault(),{once:true});
                    input.click();
                    window.removeEventListener('click',intercept);
                    return !intercepted;
                `);
                const {cat}=await import('../../../tools/live-avatar/cat.mjs');
                const model=await cat();
                await evaluate(`
                    const input=document.querySelector('.live-avatar input'), files=new DataTransfer();
                    files.items.add(new File([new Uint8Array([1,2,3])],'truncated.vrm'));
                    input.files=files.files;
                    input.dispatchEvent(new Event('change'));
                    return true;
                `);
                await until("return document.querySelector('.live-avatar output').textContent.includes('Не удалось открыть VRM');",'Нет ошибки формата VRM');
                await check('Нечитаемый VRM не заменяет питомца', "return !!document.querySelector('.live-avatar[data-ready=true][data-model=cat]') && document.querySelector('.live-avatar input').value==='';");
                await evaluate(`
                    const input=document.querySelector('.live-avatar input');
                    const files=new DataTransfer();
                    files.items.add(new File([Uint8Array.from(atob('${model}'), c=>c.charCodeAt(0))],'local.vrm'));
                    input.files=files.files;
                    input.dispatchEvent(new Event('change'));
                    return true;
                `);
                await until("return document.querySelector('.live-avatar')?.dataset.model==='custom';",'Локальная VRM не загружена');
                const runner=fs.readFileSync(path.join(repository,'App/services/agents/agent/runner.rs'),'utf8');
                const gestures=runner.match(/const GESTURES:[^=]+= &\[([^\]]+)\]/)[1].match(/[a-z_]+/g);
                assert.ok(gestures.includes('wave'));
                for(const name of gestures) {
                    assert.ok(await evaluate(`
                        const host=document.querySelector('.live-avatar');
                        host.dispatchEvent(new CustomEvent('live-gesture',{detail:${JSON.stringify(name)}}));
                        return host.dataset.gesture===${JSON.stringify(name)};
                    `),name);
                }
                await click('Рыжик');
                await until("return document.querySelector('.live-avatar')?.dataset.model==='cat';",'Не восстановлен питомец');
            }
            await evaluate("const host=document.querySelector('.live-avatar');window.lastLive=host;host.dispatchEvent(new CustomEvent('live-gesture',{detail:'nod'}));return true;");
            await check('Жест ИИ', "return window.lastLive.dataset.gesture==='nod';");
            await click('Помахать');
            await check('Взмах лапой', "return window.lastLive.dataset.gesture==='wave';");
            if (i===0 && await evaluate("return innerWidth>=980 && innerHeight>=580;")) {
                await click('Открыть Canvas рядом');
                await until("return !!document.querySelector('.dialog-canvas[role=complementary]');", 'Canvas не закрепился рядом с Live');
                await check('При открытом Canvas видны питомец и его кнопки', `
                    const stage=document.querySelector('.live-avatar');
                    const canvas=stage.querySelector('canvas').getBoundingClientRect();
                    const buttons=stage.querySelector('.live-avatar-tools').getBoundingClientRect();
                    const box=stage.getBoundingClientRect();
                    return canvas.height>=128 && buttons.top>=canvas.bottom-1 &&
                        buttons.bottom<=box.bottom && buttons.left>=box.left && buttons.right<=box.right;
                `);
                await close();
                await until("return !document.querySelector('.dialog-canvas') && !!document.querySelector('.live-avatar[data-ready=true]');", 'Питомец исчез после закрытия Canvas');
            }
            await click('Закрыть панель Live');
            await until("return !document.querySelector('.live-panel');",'Панель не закрылась');
            await check('Освобождение сцены', "const done=!window.lastLive.avatar;delete window.lastLive;return done;");
            console.log(fs.readFileSync('/proc/'+getAppPid()+'/status','utf8').match(/VmRSS:.*/)[0]);
        }
        assert.equal(requests.length,0,'Действия с аватаром не должны обращаться к модели');
        console.log(`${results.length} проверок Live. Артефакты: ${root}`);
        return true;
    }
    if (process.env.XOPILOT_WEB_TOOLS_ONLY) {
        for (let pass=0; pass<2; pass++) {
            await click('Настройки'); await click('Интеграции');
            await until("return !!document.querySelector('.web-tools select');",'Нет поисковых настроек');
            await check('MCP без ключа не влияет на поиск', "const el=document.querySelector('.web-tools select');return el.value==='duck' && el.options[1].disabled;");
            if (pass) {
                await check('Ручной режим поиска сохранился', "return !document.querySelector('.web-tools input[type=checkbox]').checked;");
                break;
            }
            await check('Выбор поиска подписан, переключатель доступен с клавиатуры', `
                const toggle=document.querySelector('.web-choice input');
                return document.querySelector('.search-service select').ariaLabel==='Поисковый сервис'
                    && toggle.labels.length===1 && toggle.tabIndex===0 && toggle.offsetWidth>=36;`);
            await check('Анимации учитывают системное ограничение движения', `
                const reduced=matchMedia('(prefers-reduced-motion: reduce)').matches;
                const page=getComputedStyle(document.querySelector('.integrations-list'));
                const knob=getComputedStyle(document.querySelector('.web-choice input'),'::before');
                return page.animationName===(reduced?'none':'fade-in')
                    && (reduced?parseFloat(knob.transitionDuration)===0:
                        knob.transitionProperty==='transform' && parseFloat(knob.transitionDuration)>0);`);
            await check('Интеграции помещаются на узком экране', `
                const node=document.querySelector('.integrations-list'),width=node.style.width;
                try {
                    return [260, 285, 360, 480].every(w=>{
                        node.style.width=w+'px';
                        return [...node.querySelectorAll('.web-tools,.web-choice,.search-service')].every(x=>x.scrollWidth<=x.clientWidth+1);
                    });
                }
                finally {node.style.width=width;}`);
            await evaluate("document.querySelector('.web-tools input[type=checkbox]').click();return true;");
            await wait(500);
            await close(); await stop(); await start();
        }
        return true;
    }
    if (process.env.XOPILOT_LIVE_MODEL_UI_ONLY) {
        await openModelCatalog();
        await click('Подключить API');
        const apiRoot = `http://127.0.0.1:${server.address().port}`;
        await connectApi(apiRoot + '/beta/v1', {key:'fixture-beta'});
        await click('Новое подключение');
        await connectApi(apiRoot + '/alpha/v1', {key:'fixture-alpha'});
        await selectCatalogModel('alpha-model-id');
        for (let pass=0; pass<2; pass++) {
            await click('Настройки');
            await click('Персонализация');
            if (!pass) {
                await click('Модель Live');
                await evaluate("const row=[...document.querySelectorAll('[role=option]')].find(el=>el.textContent.includes('beta-model-id'));setTimeout(()=>row.click(),0);return !!row;");
            }
            await until("return document.querySelector('#live-model-choice')?.textContent.includes('beta-model-id') && document.body.innerText.includes('alpha-model-id');",'Выбор моделей Live и чата не сохранён');
            if (!pass) { await close(); await wait(600); await stop(); await start(); }
        }
        await close();
        await click('Live — голосовой разговор');
        await until("return document.querySelector('#call-model-choice')?.textContent.includes('beta-model-id');",'В звонке отображается другая модель');
        await check('Live показывает адрес сервера без пути и параметров', `
            const name=document.querySelector('#call-model-choice').textContent;
            return name.includes(${JSON.stringify(apiRoot)}) && !name.includes('/beta/v1');
        `);
        await click('Модель Live');
        await click('Как в чате');
        await until("return document.querySelector('#call-model-choice')?.textContent.includes('alpha-model-id');",'Live не вернулся к модели чата');
        await click('Закрыть панель Live');
        await click('Настройки');
        await click('Персонализация');
        await until("return document.querySelector('#live-model-choice')?.textContent.includes('Как в чате');",'В настройках не виден выбор из панели звонка');
        return true;
    }
    if (process.env.XOPILOT_CACHE_UI_ONLY) {
        await openModelCatalog();
        await click('Подключить API');
        await connectApi(`http://127.0.0.1:${server.address().port}/v1`);
        await selectCatalogModel('interface-test');
        for (const [question, answer] of [['Привет','Добрый день!'],['Кто ты?','Я Xopilot.']]) {
            await input('#chat-prompt', question);
            await click('Отправить сообщение');
            await until(`return document.body.innerText.includes(${JSON.stringify(answer)}) && !document.querySelector('button[title="Остановить ответ"]');`, 'Нет ответа на '+question);
        }
        const calls = requests.filter(r=>r.messages[0].content.includes('Xopilot tool protocol'));
        assert.equal(calls.length, 2);
        assert.equal(requests.filter(r=>r.messages[0].content.includes('You coordinate task assessment')).length, 0);
        const first = calls[0].messages, next = calls[1].messages;
        assert.ok(JSON.stringify(next.slice(0, first.length))===JSON.stringify(first), 'Изменилось начало истории');
        assert.equal(next.length, first.length+2);
        assert.equal(next.at(-1).content,'Кто ты?');
        await until("return document.querySelector('.chat-metric-detail')?.textContent.includes('75%');", 'Не показана доля кеша API');
        const count = await evaluate("return document.querySelector('.chat-metric-count').textContent;");
        await wait(400);
        await stop();
        await start();
        await until(`return document.body.innerText.includes('Я Xopilot.') && document.querySelector('.chat-metric-count')?.textContent===${JSON.stringify(count)};`, 'Счётчик изменился после перезапуска');
        console.log('Повторное использование префикса, отсутствие дубликатов и счётчик кеша проверены');
        return true;
    }
    return false;
};
