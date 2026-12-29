// Вставка файлов и изображений в строку ввода через Ctrl+V.
// Хранением и проверкой лимитов занимается Rust.
const mimeExt = (mime) => {
    const map = {
        "image/png": "png",
        "image/jpeg": "jpg",
        "image/webp": "webp",
        "image/gif": "gif",
        "image/bmp": "bmp",
        "video/mp4": "mp4",
        "video/webm": "webm",
        "audio/mpeg": "mp3",
        "audio/wav": "wav",
        "audio/ogg": "ogg",
        "audio/flac": "flac",
        "application/pdf": "pdf",
    };
    return map[(mime || "").toLowerCase()] || "bin";
};

const pastedName = (file, index) => {
    if (file.name && file.name.trim()) return file.name.trim();
    const ext = mimeExt(file.type);
    const stamp = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
    return index === 0 ? `pasted_${stamp}.${ext}` : `pasted_${stamp}_${index + 1}.${ext}`;
};

let field;
for (let frame = 0; frame < 30; frame++) {
    field = document.getElementById("chat-prompt");
    if (field) break;
    await new Promise(requestAnimationFrame);
}
if (field) {
    if (window.__xopilotPasteHandler) {
        field.removeEventListener("paste", window.__xopilotPasteHandler);
    }
    const controller = new AbortController();
    const previousController = window.__xopilotPasteController;
    previousController?.abort();
    window.__xopilotPasteController = controller;

    let busy = false;
    const handler = async (event) => {
        if (busy) {
            event.preventDefault();
            return;
        }
        const data = event.clipboardData;
        if (!data) return;

        let files = Array.from(data.files || []);
        if (!files.length) {
            files = Array.from(data.items || [])
                .filter((item) => item.kind === "file")
                .map((item) => item.getAsFile())
                .filter(Boolean);
        }

        if (!files.length) {
            const plain = (data.getData("text/plain") || "").trim();
            const uriList = (data.getData("text/uri-list") || "").trim();
            const onlyFileUris = (text) => {
                const lines = text
                    .split(/\r?\n/)
                    .map((line) => line.trim())
                    .filter((line) => line && !line.startsWith("#"));
                return lines.length > 0 && lines.every((line) => line.startsWith("file://"));
            };
            if (!plain || onlyFileUris(uriList) || onlyFileUris(plain)) {
                if (onlyFileUris(uriList) || onlyFileUris(plain)) {
                    event.preventDefault();
                }
                dioxus.send({ kind: "native_paste" });
                await dioxus.recv();
            }
            return;
        }

        event.preventDefault();
        busy = true;
        try {
            if (files.length > 10) throw new Error("К сообщению можно прикрепить до 10 файлов");
            for (let i = 0; i < files.length; i++) {
                const file = files[i];
                if (file.size > 32 * 1024 * 1024) throw new Error("Размер файла превышает 32 МиБ");
                const name = pastedName(file, i);
                dioxus.send({ kind: "start", name, size: file.size });
                if (!(await dioxus.recv())) break;
                for (let offset = 0; offset < file.size; offset += 65536) {
                    const part = new Uint8Array(await file.slice(offset, offset + 65536).arrayBuffer());
                    let binary = "";
                    for (const byte of part) binary += String.fromCharCode(byte);
                    dioxus.send({ kind: "chunk", data: btoa(binary) });
                    if (!(await dioxus.recv())) throw new Error("Передача файла отменена");
                }
                dioxus.send({ kind: "end" });
                if (!(await dioxus.recv())) break;
            }
        } catch (error) {
            dioxus.send({ kind: "error", message: String(error?.message || error) });
        } finally {
            busy = false;
            dioxus.send({ kind: "done" });
        }
    };
    window.__xopilotPasteHandler = handler;
    field.addEventListener("paste", handler, { signal: controller.signal });
    await new Promise((resolve) => controller.signal.addEventListener("abort", resolve, { once: true }));
}
