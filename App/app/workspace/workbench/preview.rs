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

fn server_address(input: &str) -> Option<String> {
    let address =
        input.strip_prefix("http://").unwrap_or(input);
    let address = address
        .strip_prefix("localhost:")
        .or_else(|| address.strip_prefix("127.0.0.1:"))
        .unwrap_or(address);
    let (port, path) =
        address.split_once('/').unwrap_or((address, ""));
    if !port.bytes().all(|b| b.is_ascii_digit())
        || path.contains('\\')
        || path.chars().any(char::is_control)
    {
        return None;
    }
    let port =
        port.parse::<u16>().ok().filter(|p| *p > 0)?;
    Some(format!("http://127.0.0.1:{port}/{path}"))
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
    let mut history =
        use_signal(Vec::<(bool, String)>::new);
    let mut cursor = use_signal(|| 0usize);
    let navigate = use_callback(
        move |target: Option<usize>| {
            if *loading.peek() {
                return;
            }
            let (local, address) =
                if let Some(index) = target {
                    let Some(entry) =
                        history.peek().get(index).cloned()
                    else {
                        return;
                    };
                    entry
                } else if *use_server.peek() {
                    (true, port.peek().trim().to_owned())
                } else {
                    (false, file.peek().trim().to_owned())
                };
            error.set(None);
            let root = bench.root();
            loading.set(true);
            spawn(async move {
                let result = if local {
                    server_address(&address).map(PreviewDocument::Server)
                    .ok_or_else(|| "Введите порт от 1 до 65535 или адрес localhost с портом".to_owned())
                } else {
                    let path = address.clone();
                    blocking(move || {
                        workspace_document::preview_html(
                            &root?, &path,
                        )
                    })
                    .await
                    .map(PreviewDocument::Html)
                    .map_err(|err| format!("{err:#}"))
                };
                loading.set(false);
                match result {
                    Ok(document) => {
                        use_server.set(local);
                        if local {
                            port.set(address.clone());
                        } else {
                            file.set(address.clone());
                        }
                        if let Some(index) = target {
                            cursor.set(index);
                        } else {
                            let entry = (local, address);
                            let mut entries =
                                history.write();
                            if entries.get(*cursor.peek())
                                != Some(&entry)
                            {
                                entries.truncate(
                                    *cursor.peek() + 1,
                                );
                                entries.push(entry);
                                if entries.len() > 40 {
                                    entries.remove(0);
                                }
                                cursor
                                    .set(entries.len() - 1);
                            }
                        }
                        serial += 1;
                        showing.set(Some((
                            *serial.peek(),
                            document,
                        )));
                    }
                    Err(message) => {
                        error.set(Some(message))
                    }
                }
            });
        },
    );
    let position = *cursor.read();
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
            div { class: "preview-controls",
                div { class: "workbench-source", role: "group", "aria-label": "Источник превью",
                    for (server_mode, label) in [(false, "HTML-файл"), (true, "Локальный сервер")] {
                        button { r#type: "button", "aria-pressed": (*use_server.read() == server_mode).to_string(),
                            disabled: *loading.read(),
                            onclick: move |_| {
                                if *use_server.peek() != server_mode {
                                    use_server.set(server_mode);

                                    error.set(None);
                                }
                            },
                            "{label}"
                        }
                    }
                }
                form { class: "preview-address",
                    onsubmit: move |event| { event.prevent_default(); navigate.call(None); },
                    for (offset, title) in [(-1isize, "Назад по истории"), (1, "Вперёд по истории")] {
                        button { r#type: "button", class: "workbench-icon-btn", title, "aria-label": title,
                            disabled: *loading.read() || position.wrapping_add_signed(offset) >= history.read().len(),
                            onclick: move |_| navigate.call(Some(position.wrapping_add_signed(offset))),
                            crate::app::shared::icons::build_icon { name: "arrow_back" }
                        }
                    }
                    if *use_server.read() {
                        input { value: "{port}", placeholder: "localhost:5173", "aria-label": "Порт или адрес localhost", maxlength: "2048",
                            oninput: move |event| port.set(event.value()) }
                    } else {
                        input { value: "{file}", placeholder: "index.html", "aria-label": "Путь от корня проекта", maxlength: "2048",
                            oninput: move |event| file.set(event.value()) }
                    }
                    button { class: "workbench-icon-btn", r#type: "submit", disabled: *loading.read(),
                        title: "Открыть", "aria-label": "Открыть",
                        crate::app::shared::icons::build_icon { name: if source.is_some() { "refresh" } else { "chevron_right" } }
                    }
                    if let Some(url) = server {
                        button { r#type: "button", class: "workbench-icon-btn", title: "Открыть в браузере", "aria-label": "Открыть в браузере",
                            onclick: move |_| if let Err(err) = crate::services::platform_links::open(&url) { error.set(Some(format!("{err:#}"))); },
                            crate::app::shared::icons::build_icon { name: "open_in_new" }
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
                small { class: "workbench-hint", "Скрипты отключены. Для интерактивного режима откройте страницу в браузере." }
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
                    p { "Введите путь к HTML-файлу или выберите локальный сервер и нажмите Enter." }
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
