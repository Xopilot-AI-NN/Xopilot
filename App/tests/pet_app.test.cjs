// cargo build --locked -p xopilot --features dev-test
// node --test App/tests/pet_app.test.cjs
const { spawn } = require('node:child_process');
const { once } = require('node:events');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const net = require('node:net');
const os = require('node:os');
const path = require('node:path');
const { setTimeout: wait } = require('node:timers/promises');
const test = require('node:test');

const repo = path.resolve(__dirname, '../..');

test('desktop chat enables, hides, restores and disables the pet', async () => {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'xopilot-pet-app-'));
    const socket = path.join(root, 'ui.sock');
    const child = spawn(process.env.XOPILOT_APP_BINARY || path.join(repo, 'target/debug/xopilot'), [], {
        cwd: repo,
        env: { ...process.env, XOPILOT_UI_SOCKET: socket, GSETTINGS_BACKEND: 'memory',
            XOPILOT_DATA_DIR: path.join(root, 'data'), XOPILOT_MODELS_DIR: path.join(root, 'models') },
        stdio: ['ignore', 'pipe', 'pipe'],
    });
    let log = '';
    child.stdout.on('data', chunk => { log += chunk; });
    child.stderr.on('data', chunk => { log += chunk; });
    child.on('error', error => { log += error.message; });
    const evaluate = script => new Promise((resolve, reject) => {
        const connection = net.createConnection(socket);
        let response = '';
        connection.on('connect', () => connection.write(JSON.stringify(script) + '\n'));
        connection.on('error', reject);
        connection.on('data', data => {
            response += data;
            if (!response.includes('\n')) return;
            connection.end();
            const { value, error } = JSON.parse(response.trim());
            if (error || value?.__ui_error) reject(Error(error || value.__ui_error));
            else resolve(value);
        });
        connection.setTimeout(6000, () => connection.destroy(Error(`WebKit timeout: ${script.trim()}\n${log}`)));
    });
    async function until(script, label) {
        const deadline = Date.now() + 10000;
        while (Date.now() < deadline && child.pid && child.exitCode === null) {
            try {
                if (await evaluate(script)) return;
            } catch (error) {
                if (!['ENOENT', 'ECONNREFUSED'].includes(error.code)) throw error;
            }
            await wait(50);
        }
        assert.fail(`${label}\n${log}`);
    }
    const click = (label, scope = '.pet-menu-options') => evaluate(`
        const button = [...document.querySelectorAll(${JSON.stringify(scope)}+' button')]
            .find(button => button.textContent.trim() === ${JSON.stringify(label)}
                || button.getAttribute('aria-label') === ${JSON.stringify(label)}
                || [...button.childNodes].filter(node=>node.nodeType===Node.TEXT_NODE).map(node=>node.textContent).join('').trim() === ${JSON.stringify(label)}
                || button.querySelector('span:not(.material-icons)')?.textContent.trim() === ${JSON.stringify(label)});
        if (!button) throw Error('Missing button: ' + ${JSON.stringify(label)});
        setTimeout(() => button.click(), 0);
        return true;
    `);
    try {
        await until("return !!document.querySelector('.app[data-ready=true] [aria-label=\"Действия чата\"]');", 'Chat menu did not mount');
        await wait(200);
        assert(await evaluate("return !document.querySelector('.xopilot-pet-sprite, .xopilot-pet-controls');"));
        await click('Действия чата', '.chat-header-actions');
        await until("return !!document.querySelector('.pet-menu-toggle');", 'Pet option is missing from chat menu');
        await click('Питомцы', '#chat-tools-menu');
        await until("return !!document.querySelector('.pet-menu-options button:not(:disabled)');", 'Quick actions did not open');
        await click('Включить питомца');
        await until("return !!document.querySelector('.xopilot-pet-sprite');", 'Sprite did not mount');
        await click('Закрыть выпадающее меню', '.chat-header');
        await until("return !document.querySelector('#chat-tools-menu');", 'Chat menu did not close');

        await until(`
            const sprite = document.querySelector('.xopilot-pet-sprite');
            if (!sprite || !sprite.dataset.state) return false;
            const { x, y, width, height } = sprite.getBoundingClientRect();
            return sprite.contains(document.elementFromPoint(x + width / 2, y + height / 2));
        `, 'Sprite did not mount or is not clickable');
        assert(await evaluate(`
            const layer=document.querySelector('.xopilot-pet-layer');
            const r=layer.getBoundingClientRect();
            const target=document.elementFromPoint(r.left+r.width/2,r.top+Math.min(16,r.height/2));
            return !!target && !layer.contains(target) && getComputedStyle(layer).pointerEvents==='none';
        `), 'Pet layer intercepted input away from the sprite');
        await click('Действия чата', '.chat-header-actions');
        await until("return !!document.querySelector('.pet-menu-toggle');", 'Pet option did not reopen');
        await click('Питомцы', '#chat-tools-menu');
        await until("return !!document.querySelector('.pet-menu-options');", 'Quick actions did not reopen');
        await click('Уложить спать');
        await until("return document.querySelector('.xopilot-pet-sprite')?.dataset.state==='sleep';", 'Sleep action was ignored');
        await click('Разбудить');
        await until("return document.querySelector('.xopilot-pet-sprite')?.dataset.state==='walk';", 'Wake action was ignored');
        await click('Скрыть питомца');
        await until("return !!document.querySelector('.xopilot-pet-layer')?.hidden;", 'Sprite did not hide');
        await click('Показать питомца');
        await until("return document.querySelector('.xopilot-pet-layer')?.hidden === false;", 'Sprite did not reappear');
        await click('Настроить питомцев');
        await until(`return !!document.querySelector('.dialog [role=combobox][aria-label="Выбрать питомца"]');`, 'Pet library is not available in Personalization');
        await click('Выбрать питомца', '.dialog');
        await until("return !!document.querySelector('#pet-choice-options [role=option]');", 'Themed character picker is missing');
        await click('Лавандовый · встроенный', '#pet-choice-options');
        await click('Добавить питомца', '.dialog');
        await until("return !!document.querySelector('.dialog input[type=file][accept*=png]');", 'PNG import did not open');
        await click('Закрыть импорт', '.dialog');
        if (process.env.XOPILOT_PET_REQUIRE_OVERLAY) {
            await click('Расположение питомца', '.dialog');
            await until("return !!document.querySelector('#pet-destination-options [role=option]');", 'Location list did not open');
            await click('На рабочем столе', '#pet-destination-options');
            await until(`return document.querySelector('.pet-preferences [role=status]')?.textContent==='Питомец на рабочем столе';`, 'Native overlay did not start');
        }
        await click('Отключить', '.dialog');
        await until("return !document.querySelector('.xopilot-pet-layer') && !document.querySelector('.pet-preferences [role=status]');", 'Disabled pet is still active');
    } finally {
        if (child.pid && child.exitCode === null && child.signalCode === null) {
            const exited = once(child, 'exit');
            child.kill('SIGTERM');
            await Promise.race([exited, wait(1000)]);
            if (child.exitCode === null && child.signalCode === null) child.kill('SIGKILL');
            await exited;
        }
        fs.rmSync(root, { recursive: true, force: true });
    }
});
