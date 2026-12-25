// Описание: Реальные события DOM в тестовом APK через ADB и штатный WebView DevTools.
// Тестовый режим основного пакета. Исходный APK возвращается, данные пакета не очищаются.
const fs = require("node:fs");
const path = require("node:path");
const { execFileSync } = require("node:child_process");
const app = "by.xopilot.app";
const runId = require("node:crypto").randomUUID();
const adbPath =
  process.env.ADB ||
  (process.env.ANDROID_HOME
    ? path.join(process.env.ANDROID_HOME, "platform-tools/adb")
    : fs.existsSync("target/android-toolchain/sdk/platform-tools/adb")
      ? "target/android-toolchain/sdk/platform-tools/adb"
      : "adb");
const root = path.resolve(
  "target/android-ui-" + new Date().toISOString().replaceAll(/[:.]/g, "-"),
);
const results = [];
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
let port,
  ws,
  sequence = 0;
let previousApks = [], replaced = false;
const pending = new Map();
// Один явно выбранный телефон; при нескольких устройствах нужен ANDROID_SERIAL.
function adb(...args) {
  for (let attempt = 0; ; attempt++) {
    try {
      return execFileSync(adbPath, args, { encoding: "utf8", timeout: 30000, stdio: "pipe" });
    } catch (error) {
      // На некоторых прошивках системные команды прерываются до подключения к Binder.
      if (args[0] !== "shell" || attempt >= 3 || !String(error.stderr).includes("Binder driver")) throw error;
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 300);
    }
  }
}

function androidInput(...args) {
  adb("shell", "cmd", "input", ...args);
}

// Самый левый край на высоте метки, где приоритет получает Xopilot.
async function swipeDrawerFromEdge() {
  const [start, y, end] = await evaluate(`
    const mid = Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--drawer-edge-mid'));
    return [2, mid, 130].map(value => Math.round(value * devicePixelRatio));
  `);
  androidInput("swipe", String(start), String(y), String(end), String(y), "250");
}

// Возвращаем исходный APK также при остановке прогона через Ctrl+C.
function restorePrevious() {
  if (replaced && previousApks.length) {
    try {
      const command = previousApks.length === 1 ? "install" : "install-multiple";
      adb(command, "--no-incremental", "-r", ...previousApks);
      console.log("Исходный Xopilot возвращён");
      replaced = false;
    } catch (error) {
      console.error(`Не удалось вернуть исходный APK: ${error.message}. Резервные APK: ${root}`);
      process.exitCode = 1;
    }
  }
  if (!replaced) for (const file of previousApks) fs.rmSync(file, {force: true});
}

function disconnect() {
  if (ws) ws.close();
  if (port) {
    try { adb("forward", "--remove", `tcp:${port}`); } catch (_) {}
    port = undefined;
  }
}

for (const [signal, exitCode] of [["SIGINT", 130], ["SIGTERM", 143]]) {
  process.once(signal, () => {
    disconnect();
    restorePrevious();
    process.exit(exitCode);
  });
}

async function connect() {
  // am start возвращается раньше появления PID при холодном запуске.
  let pid;
  for (let attempt = 0; attempt < 100; attempt++) {
    try { pid = adb("shell", "pidof", app).trim().split(" ")[0]; } catch (_) {}
    if (pid) break;
    await wait(100);
  }
  if (!pid) throw Error("Тестовый процесс не запущен");
  if (port) adb("forward", "--remove", `tcp:${port}`);
  port = Number(
    adb(
      "forward",
      "tcp:0",
      `localabstract:webview_devtools_remote_${pid}`,
    ).trim(),
  );
  let target;
  for (let i = 0; i < 100; i++) {
    try {
      const targets = await (
        await fetch(`http://127.0.0.1:${port}/json/list`)
      ).json();
      target = targets.find((t) => t.type === "page" && t.webSocketDebuggerUrl);
      if (target) break;
    } catch (_) {}
    await wait(100);
  }
  if (!target)
    throw Error(
      "WebView DevTools недоступны. Нужен Xopilot, собранный с --dev-test.",
    );
  ws = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    ws.addEventListener("open", resolve, { once: true });
    ws.addEventListener("error", reject, { once: true });
  });
  ws.addEventListener("message", (event) => {
    const message = JSON.parse(event.data),
      call = pending.get(message.id);
    if (!call) return;
    pending.delete(message.id);
    clearTimeout(call.timer);
    if (message.error || message.result?.exceptionDetails)
      call.reject(
        Error(JSON.stringify(message.error || message.result.exceptionDetails)),
      );
    else call.resolve(message.result?.result?.value);
  });
}
// Таймаут нужен и при свёрнутой Activity: JS может приостанавливаться системой.
function evaluate(script) {
  const id = ++sequence;
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      pending.delete(id);
      reject(Error("WebView не ответил за 15 секунд"));
    }, 15000);
    pending.set(id, { resolve, reject, timer });
    ws.send(
      JSON.stringify({
        id,
        method: "Runtime.evaluate",
        params: {
          expression: `(async()=>{${script}})()`,
          awaitPromise: true,
          returnByValue: true,
          userGesture: true,
        },
      }),
    );
  });
}
function launch() {
  return adb(
    "shell",
    "am",
    "start",
    "-a",
    "android.intent.action.MAIN",
    "-c",
    "android.intent.category.LAUNCHER",
    "-n",
    app + "/dev.dioxus.main.MainActivity",
    "-f",
    "0x10200000",
    "--es",
    "xopilot_dev_test_run",
    runId,
    "-W",
  );
}
function screenshot(name) {
  fs.writeFileSync(
    path.join(root, name + ".png"),
    execFileSync(adbPath, ["exec-out", "screencap", "-p"], { timeout: 10000 }),
  );
}
function preview(name) {
  if (process.env.XOPILOT_SAVE_PREVIEWS === "1") {
    fs.writeFileSync(
      path.resolve("previews", name + ".png"),
      execFileSync(adbPath, ["exec-out", "screencap", "-p"], { timeout: 10000 }),
    );
  }
}
(async () => {
  fs.mkdirSync(root, { recursive: true, mode: 0o700 });
  const devices = adb("devices")
    .trim()
    .split("\n")
    .slice(1)
    .filter((s) => /\sdevice$/.test(s));
  if (!devices.length)
    throw Error(
      "Подключите телефон и подтвердите USB-отладку. Личные приложения не изменены.",
    );
  if (devices.length > 1 && !process.env.ANDROID_SERIAL)
    throw Error("Выберите телефон через ANDROID_SERIAL");
  const apk = path.resolve(process.argv[2] || "target/xopilot-dev-test.apk");
  if (!fs.existsSync(apk))
    throw Error("Сначала соберите Xopilot: ./scripts/build_android.sh --dev-test");
  const sdk = process.env.ANDROID_HOME || "target/android-toolchain/sdk";
  const versions = fs.readdirSync(path.join(sdk, "build-tools"))
    .sort((a, b) => a.localeCompare(b, undefined, { numeric: true }));
  const tools = path.join(sdk, "build-tools", versions.at(-1));
  const dump = (...args) => execFileSync(path.join(tools, "aapt"), ["dump", ...args], { encoding: "utf8" });
  const cert = file => execFileSync(path.join(tools, "apksigner"), ["verify", "--print-certs", file], { encoding: "utf8" });
  const fingerprint = fs.readFileSync("App/android/signing-certificate.sha256", "utf8").trim();
  const badging = dump("badging", apk);
  const manifest = dump("xmltree", apk, "AndroidManifest.xml");
  const versionCode = output => output.match(/^package: .*versionCode='(\d+)'/m)?.[1];
  if (!badging.includes(`package: name='${app}'`) || !badging.includes("application-label:'Xopilot'") ||
      !manifest.includes('="by.xopilot.DEV_TEST"') || badging.includes("application-debuggable")) {
    throw Error("Тест принимает подписанный Xopilot, собранный с --dev-test");
  }
  if (!cert(apk).includes(`certificate SHA-256 digest: ${fingerprint}`))
    throw Error("APK подписан другим сертификатом");

  const installed = adb("shell", "pm", "list", "packages", app).split(/\r?\n/).includes(`package:${app}`);
  if (installed) {
    // Чтобы гарантировать откат, Android должен принимать обе установки с тем же versionCode.
    const paths = adb("shell", "pm", "path", app).split(/\r?\n/)
      .filter(line => line.startsWith("package:")).map(line => line.slice(8));
    if (!paths.length) throw Error("Не удалось найти установленный APK Xopilot для возврата");
    paths.sort((left, right) => Number(right.endsWith("/base.apk")) - Number(left.endsWith("/base.apk")));
    previousApks = paths.map((remote, i) => {
      const local = path.join(root, `previous-${i}.apk`);
      adb("pull", remote, local);
      return local;
    });
    const currentCode = versionCode(dump("badging", previousApks[0]));
    if (!currentCode || currentCode !== versionCode(badging))
      throw Error(`Для возврата установленной сборки используйте ANDROID_VERSION_CODE=${currentCode || "<versionCode>"}`);
    if (!cert(previousApks[0]).includes(`certificate SHA-256 digest: ${fingerprint}`))
      throw Error("Установленный Xopilot подписан другим сертификатом");
  }
  adb("install", "--no-incremental", "-r", apk);
  replaced = true;
  adb("shell", "am", "force-stop", app);
  launch();
  await connect();
  const ui = require("./ui/client.cjs")(evaluate, results);
  await ui.until("return document.querySelector('.app')?.dataset.devTest==='true';", "Запущен Xopilot без режима dev-test");
  await ui.until("return document.querySelector('.app')?.dataset.ready==='true';", "История не открылась");
  await wait(300);
  preview("dioxus-mobile");
  await ui.until("return document.documentElement.dataset.xopilotDrawerEdge==='true';", "Полоса свайпа не появилась");
  await swipeDrawerFromEdge();
  await ui.check("Свайп от левого края открывает меню", "return !!document.querySelector('.drawer-layer.open');");
  androidInput('keyevent', 'KEYCODE_BACK');
  await ui.until("return !document.querySelector('.drawer-layer.open');", "Android Back не закрыл меню после свайпа");
  await ui.click("Открыть меню");
  await ui.click("Настройки");
  await ui.until("return !!document.querySelector('.settings-dialog');", "Настройки не открылись");
  await wait(300);
  preview("dioxus-mobile-settings");
  await ui.click("Интеграции");
  await ui.until("return !!document.querySelector('.web-tools select');","Нет настроек внешних инструментов");
  await ui.check("На телефоне можно искать без подключения OneFast", "const s=document.querySelector('.web-tools select');return s.value==='duck' && s.options[1].disabled;");
  await ui.check("Карточки поиска и MCP помещаются по ширине", "const cards=[...document.querySelectorAll('.web-tools')];return cards.length===2 && cards.every(c=>c.scrollWidth<=c.clientWidth+1 && c.getBoundingClientRect().right<=innerWidth+1);");
  screenshot("integrations");
  await ui.close();
  await require("./ui/offline.cjs")(ui);
  if(process.env.XOPILOT_TEST_SPEECH === "1"){
    await ui.click("Открыть меню");await ui.click("Настройки");await ui.click("Персонализация");
    await ui.click("Проверить голос");
    await ui.until("return !!document.querySelector('.speech-progress') || !!document.querySelector('.snackbar.error');","Системный TTS не запустился",10000);
    await ui.until("return !document.querySelector('.speech-progress');","Системный TTS не завершился",20000);
    await ui.check("Локальный Android TTS завершил тестовую фразу","return !document.querySelector('.snackbar.error');");
    await ui.close();
  }
  screenshot("offline");
  const pid = adb("shell", "pidof", app).trim();
  await ui.input("#chat-prompt", "Черновик перед уходом в фон");
  await ui.wait(400);
  androidInput("keyevent", "KEYCODE_HOME");
  await wait(300);
  launch();
  await ui.check(
    "Возврат из фона сохраняет черновик",
    "return document.querySelector('#chat-prompt').value==='Черновик перед уходом в фон';",
  );
  if (adb("shell", "pidof", app).trim() !== pid)
    throw Error("Home пересоздал процесс");
  results.push("Home сохраняет тот же процесс");
  async function tapMenuAfterResume() {
    await ui.until("return document.visibilityState === 'visible' && document.hasFocus();", "Нет фокуса после возврата");
    const [menuX, menuY] = await evaluate(`
      const menu = Array.from(document.querySelectorAll('button[data-menu-trigger]'))
        .find(button => button.getClientRects().length);
      if (!menu) throw Error('Кнопка меню не видна после возврата');
      const r = menu.getBoundingClientRect();
      return [r.left + r.width / 2, r.top + r.height / 2].map(value => Math.round(value * devicePixelRatio));
    `);
    androidInput("tap", String(menuX), String(menuY));
    await ui.until("return !!document.querySelector('.drawer-layer.open');", "Касание кнопки меню после возврата не сработало");
  }
  await tapMenuAfterResume();
  results.push("Касание кнопки меню работает после возврата из фона");
  await ui.click("Настройки");
  await ui.until("return !!document.querySelector('.settings-dialog') && !document.querySelector('.drawer-layer.open');", "Настройки не открылись после возврата");
  androidInput("keyevent", "KEYCODE_BACK");
  await wait(300);
  await ui.check(
    "Android Back закрывает окно",
    "return !document.querySelector('.dialog, .drawer-layer.open, .floating-scrim') && document.hasFocus();",
  );
  androidInput("keyevent", "KEYCODE_BACK");
  await ui.until("return document.hidden;", "Корневой Back не свернул приложение");
  launch();
  if (adb("shell", "pidof", app).trim() !== pid)
    throw Error("Back пересоздал процесс");
  await tapMenuAfterResume();
  androidInput("keyevent", "KEYCODE_BACK");
  await ui.until("return !document.querySelector('.drawer-layer.open');", "После возврата меню не закрывается");
  results.push("Касание и Back работают при повторном открытии в том же процессе");
  androidInput("keyevent", "KEYCODE_HOME");
  await wait(500);
  adb("shell", "am", "kill", app);
  ws.close();
  await wait(500);
  launch();
  await connect();
  await ui.until(
    "return document.querySelector('.app')?.dataset.ready==='true';",
    "Нет истории после уничтожения процесса",
    20000,
  );
  await ui.check(
    "Черновик пережил уничтожение процесса",
    "return document.querySelector('#chat-prompt').value==='Черновик перед уходом в фон';",
  );
  // Настоящее касание открывает IME; проверяем геометрию после изменения visualViewport.
  const r = await evaluate(
    "const r=document.querySelector('#chat-prompt').getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2,dpr:devicePixelRatio,height:visualViewport.height};",
  );
  androidInput(
    "tap",
    String(Math.round(r.x * r.dpr)),
    String(Math.round(r.y * r.dpr)),
  );
  await wait(1200);
  await ui.check(
    "Системная клавиатура действительно открылась",
    `return visualViewport.height<${r.height}-50;`,
  );
  await ui.check(
    "Строка ввода находится в доступной области",
    "return document.querySelector('.composer').getBoundingClientRect().bottom<=visualViewport.height+1;",
  );
  screenshot("keyboard");
  preview("android-keyboard");
  await ui.check(
    "Полоса свайпа активна при открытой клавиатуре",
    "return document.documentElement.dataset.xopilotDrawerEdge==='true';",
  );
  await swipeDrawerFromEdge();
  await ui.check(
    "Свайп открывает меню и закрывает клавиатуру",
    `return !!document.querySelector('.drawer-layer.open') && visualViewport.height >= ${r.height}-40;`,
  );
  await ui.check(
    "Открытое меню целиком помещается на экране",
    "return document.querySelector('.drawer-layer.open .drawer').getBoundingClientRect().bottom <= visualViewport.height+1;",
  );
  androidInput("keyevent", "KEYCODE_BACK");
  await ui.check(
    "После закрытия меню клавиатура не появляется снова и черновик сохраняется",
    `const field = document.querySelector('#chat-prompt');
    return !document.querySelector('.drawer-layer.open') && visualViewport.height >= ${r.height}-40 &&
        document.activeElement !== field && field.value === 'Черновик перед уходом в фон';`,
  );
  fs.writeFileSync(
    path.join(root, "result.json"),
    JSON.stringify(
      {
        platform: "Android WebView via ADB",
        package: app,
        checks: results,
        device: adb("shell", "getprop", "ro.product.model").trim(),
        pageSize: adb("shell", "getconf", "PAGE_SIZE").trim(),
      },
      null,
      2,
    ),
  );
  console.log(`${results.length} проверок пройдено. Артефакты: ${root}`);
})()
  .catch((error) => {
    console.error(error.message);
    if (fs.existsSync(root))
      fs.writeFileSync(path.join(root, "failure.txt"), String(error.stack));
    process.exitCode = 1;
  })
  .finally(() => {
    disconnect();
    for (const call of pending.values()) {
      clearTimeout(call.timer);
      call.reject(Error("Стенд закрыт"));
    }
    pending.clear();
    restorePrevious();
  });
