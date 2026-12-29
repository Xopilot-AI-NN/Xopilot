// Описание: Предпросмотр документа и управление внешним редактором.
use super::bench::Bench;
use crate::app::i18n::tr;
use crate::services::{
    external_editor::{self, Editor},
    runtime::{background, blocking},
    workspace_document,
};
use dioxus::prelude::*;

#[derive(Clone)]
enum PreviewDocument {
    Server(String),
    Html(String),
}

#[component]
pub(super) fn WorkspacePreview() -> Element {
    let bench = use_context::<Bench>();
    let mut use_server = use_signal(|| false);
    let mut port = use_signal(String::new);
    let mut file = use_signal(|| "index.html".to_owned());
    let mut showing =
        use_signal(|| None::<(u64, PreviewDocument)>);
    let mut serial = use_signal(|| 0u64);
    let mut error = use_signal(|| None::<String>);
    let mut loading = use_signal(|| false);
    let source = showing.read().clone();
    let server = source.as_ref().and_then(|(_, item)| {
        if let PreviewDocument::Server(url) = item {
            Some(url.clone())
        } else {
            None
        }
    });
    rsx! {
        section { class: "workbench-preview", "aria-label": "Превью проекта",
            div { class: "workbench-card",
                div { class: "workbench-source", role: "group", "aria-label": "Источник превью",
                    for (server_mode, label) in [(false, "HTML-файл"), (true, "Локальный сервер")] {
                        button { r#type: "button", "aria-pressed": (*use_server.read() == server_mode).to_string(),
                            disabled: *loading.read(),
                            onclick: move |_| {
                                if *use_server.peek() != server_mode {
                                    use_server.set(server_mode);
                                    showing.set(None);
                                    error.set(None);
                                }
                            },
                            "{label}"
                        }
                    }
                }
                if *use_server.read() {
                    label { class: "field workbench-field", "Порт (127.0.0.1)"
                        input { value: "{port}", placeholder: "5173", inputmode: "numeric", oninput: move |event| port.set(event.value()) }
                    }
                } else {
                    label { class: "field workbench-field", "Путь от корня проекта"
                        input { value: "{file}", placeholder: "index.html", oninput: move |event| file.set(event.value()) }
                    }
                }
                div { class: "row workspaces-actions",
                    button { class: "workbench-primary-btn", r#type: "button", disabled: *loading.read(),
                        onclick: move |_| {
                            if *loading.peek() { return; }
                            error.set(None);
                            let port_text = port.peek().trim().to_owned();
                            let update = serial.peek().wrapping_add(1);
                            serial.set(update);
                            showing.set(None);
                            if *use_server.peek() {
                                match port_text.parse::<u16>() {
                                    Ok(port) if port != 0 => showing.set(Some((update, PreviewDocument::Server(format!("http://127.0.0.1:{port}/"))))),
                                    _ => error.set(Some("Введите порт от 1 до 65535".into())),
                                }
                                return;
                            }
                            let file = file.peek().trim().to_owned();
                            let root = bench.root();
                            loading.set(true);
                            spawn(async move {
                                let result = blocking(move || workspace_document::preview_html(&root?, &file)).await;
                                loading.set(false);
                                match result {
                                    Ok(text) => showing.set(Some((update, PreviewDocument::Html(text)))),
                                    Err(err) => error.set(Some(format!("{err:#}"))),
                                }
                            });
                        },
                        if *loading.read() { "Загрузка…" } else if source.is_some() { "Обновить" } else { "Открыть" }
                    }
                    if let Some(url) = server {
                        button { r#type: "button",
                            onclick: move |_| if let Err(err) = crate::services::platform_links::open(&url) { error.set(Some(format!("{err:#}"))); },
                            "В браузере"
                        }
                    }
                }
            }
            if cfg!(target_os="linux") {
                details { class: "workbench-card workbench-disclosure themed-disclosure",
                    summary { {tr("Запуск файла")} }
                    super::panels::ActiveFileRunner {}
                }
            }
            if let Some(err) = error.read().as_ref() {
                p { class: "workbench-alert", role: "alert", "{err}" }
            }
            if matches!(source, Some((_, PreviewDocument::Server(_)))) {
                small { class: "workbench-hint", "Во встроенном превью скрипты отключены. Для интерактивного просмотра откройте сервер в браузере." }
            }
            if let Some((revision, item)) = source {
                match item {
                    PreviewDocument::Server(url) => rsx! { iframe { key: "{revision}", title: "Локальный сервер", src: "{url}", "sandbox": "", referrerpolicy: "no-referrer" } },
                    PreviewDocument::Html(text) => rsx! { iframe { key: "{revision}", title: "Статический HTML проекта", "sandbox": "", referrerpolicy: "no-referrer",
                        srcdoc: format!("<!doctype html><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data:; form-action 'none'; base-uri 'none'\">{text}") } },
                }
            } else {
                div { class: "workbench-empty",
                    crate::app::shared::icons::build_icon { name: "visibility" }
                    p { "Здесь появится предпросмотр страницы." }
                }
            }
        }
    }
}

#[component]
pub(super) fn ExternalEditorControls(
    active: Option<String>,
    locked: bool,
) -> Element {
    let bench = use_context::<Bench>();
    let mut choice =
        use_signal(|| String::from("preferred"));
    let mut launching = use_signal(|| false);
    let mut result =
        use_signal(|| None::<Result<(), String>>);
    let launch = EventHandler::new(
        move |path: Option<String>| {
            if *launching.peek() || bench.locked() {
                return;
            }
            let override_kind = match choice.peek().as_str()
            {
                "code" => Some(Editor::VsCode),
                "zed" => Some(Editor::Zed),
                _ => None,
            };
            let store = bench.state.peek().store.clone();
            let workspace = bench.workspace.clone();
            launching.set(true);
            result.set(None);
            spawn(async move {
                let opened = background(async move {
                let mut preference = blocking(move || {
                    let store = store.ok_or_else(|| anyhow::anyhow!("Хранилище недоступно"))?;
                    external_editor::load(&store)
                }).await?;
                if let Some(editor) = override_kind { preference.kind = editor; }
                anyhow::ensure!(preference.kind != Editor::BuiltIn,
                    "Выберите VS Code, Zed или укажите внешний редактор в «Персонализации»");
                external_editor::open(&workspace, path.as_deref(), &preference).await
            }).await;
                launching.set(false);
                result.set(Some(opened.map_err(|error| {
                    format!("{error:#}")
                })));
            });
        },
    );
    let busy = *launching.read();
    let editor_reason = crate::services::platform_capabilities::capabilities()
        .external_editor
        .reason();
    let editor_disabled = editor_reason.is_some();
    rsx! {
        details { class: "workbench-external",
            summary { {tr("Внешний редактор")} }
            div { class: "workbench-external-body",
                if let Some(reason) = editor_reason {
                    p { class: "workbench-hint", role: "status", "{reason}" }
                }
                label { class: "field workbench-field",
                    "Открыть в"
                    select {
                        "aria-label": "Внешний редактор для открытия",
                        value: "{choice}",
                        disabled: busy || editor_disabled,
                        onchange: move |event| choice.set(event.value()),
                        option { value: "preferred", "По настройкам" }
                        option { value: "code", "VS Code" }
                        option { value: "zed", "Zed" }
                    }
                }
                div { class: "workbench-external-actions",
                    button { r#type: "button", disabled: locked || busy || editor_disabled || active.is_none(),
                        onclick: move |_| { if let Some(path) = active.clone() { launch.call(Some(path)); } },
                        "Открыть файл"
                    }
                    button { r#type: "button", disabled: locked || busy || editor_disabled, onclick: move |_| launch.call(None),
                        "Открыть папку"
                    }
                }
                p { class: "workbench-hint", "Откроется отдельное приложение. Несохранённые вкладки не передаются." }
                if busy { p { role: "status", "Запуск редактора…" } }
                match result.read().as_ref() {
                    Some(Ok(())) => rsx! { p { role: "status", "Запрос передан внешнему редактору." } },
                    Some(Err(error)) => rsx! { p { class: "workbench-alert", role: "alert", "{error}" } },
                    None => rsx! {},
                }
            }
        }
    }
}
