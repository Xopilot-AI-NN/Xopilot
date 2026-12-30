// Встроенные ассеты доступны и при запуске отдельного .exe или Linux-файла.
// Обслуживаем их штатным локальным протоколом WebView, без сети, base64 в разметке и временных файлов.
// Версия в URL не даёт WebView оставить старый шрифт после обновления приложения.
#[cfg(feature = "desktop")]
use dioxus::desktop as native;
#[cfg(all(
    feature = "mobile",
    not(feature = "desktop")
))]
use dioxus::mobile as native;
use dioxus::prelude::*;

pub const FONT: &str = concat!(
    "/xopilot-static/",
    env!("CARGO_PKG_VERSION"),
    "/GoogleSans-Regular.ttf"
);
pub const ICONS: &str = concat!(
    "/xopilot-static/",
    env!("CARGO_PKG_VERSION"),
    "/MaterialSymbolsRounded-37e63682.ttf"
);
pub const ICON: &str = concat!(
    "/xopilot-static/",
    env!("CARGO_PKG_VERSION"),
    "/icon.png"
);

pub(crate) const CODE_EDITOR_BUNDLE: &str = concat!(
    "/xopilot-static/",
    env!("CARGO_PKG_VERSION"),
    "/workspace-editor.js"
);

/// Отдаёт только заранее известные встроенные файлы, без доступа к произвольным путям диска.
#[component]
pub fn build_static_assets() -> Element {
    #[cfg(any(feature = "desktop", feature = "mobile"))]
    native::use_asset_handler(
        "xopilot-static",
        |request, responder| {
            use native::wry::http::Response;
            let path = request.uri().path();
            let (mime, bytes): (&str, &[u8]) = match path {
                FONT => (
                    "font/ttf",
                    include_bytes!(
                        "../../assets/fonts/GoogleSans-Regular.ttf"
                    ),
                ),
                ICONS => (
                    "font/ttf",
                    include_bytes!(
                        "../../assets/fonts/material/MaterialSymbolsRounded.ttf"
                    ),
                ),
                ICON => (
                    "image/png",
                    include_bytes!("../../assets/icon.png"),
                ),
                CODE_EDITOR_BUNDLE => (
                    "application/javascript; charset=utf-8",
                    include_bytes!(
                        "../../assets/workspace-editor/workspace-editor.js"
                    ),
                ),
                _ => {
                    responder.respond(
                        Response::builder()
                            .status(404)
                            .body(Vec::<u8>::new())
                            .unwrap(),
                    );
                    return;
                }
            };
            let cache = if path == CODE_EDITOR_BUNDLE {
                // The editor can change between development builds of the same version.
                "no-cache"
            } else {
                "public, max-age=31536000, immutable"
            };
            responder.respond(
                Response::builder()
                    .header("Content-Type", mime)
                    .header("Cache-Control", cache)
                    .body(bytes.to_vec())
                    .unwrap(),
            );
        },
    );
    rsx! {}
}
