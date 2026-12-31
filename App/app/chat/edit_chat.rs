use crate::app::i18n::tr;
use crate::{
    app::{
        shared::select::build_select,
        state::{self, AppState},
    },
    services::{
        runtime,
        workspaces::{self, Placement},
    },
};
use dioxus::prelude::*;

#[component]
pub(in crate::app) fn ChatEditOverlay() -> Element {
    let app = use_context::<Signal<AppState>>();
    let selected = use_memo(move || app.read().chat_edit)();
    rsx! { if let Some(chat) = selected { ChatEditor { key: "{chat}", chat } } }
}

#[component]
fn ChatEditor(chat: i64) -> Element {
    let mut app = use_context::<Signal<AppState>>();
    let mut title = use_signal(|| {
        app.peek()
            .chats
            .iter()
            .find(|item| item.id == chat)
            .map(|item| item.title.clone())
            .unwrap_or_default()
    });
    let mut destination = use_signal(|| None::<String>);
    let mut project_name = use_signal(String::new);
    let mut failure = use_signal(|| None::<String>);
    let mut saving = use_signal(|| false);
    let catalog = use_resource(move || async move {
        let store = state::store(app)?;
        runtime::blocking(move || {
            workspaces::list_workspaces(&store)
        })
        .await
    });
    let now = app.read();
    let blocked = if now.is_chat_busy(chat) {
        Some("Остановите ответ перед переносом чата.")
    } else if now.unsaved || now.workspace_unsaved {
        Some(
            "Сохраните изменения в редакторе перед переносом.",
        )
    } else if now.workspace_locked()
        || now.live_active
        || now.uploading
    {
        Some("Дождитесь завершения текущей операции.")
    } else {
        None
    };
    drop(now);
    let close = move |_| {
        if !*saving.peek() {
            app.write().chat_edit = None;
        }
    };
    let loaded = catalog.read();
    let catalog =
        loaded.as_ref().and_then(|item| item.as_ref().ok());
    let mut choices = vec![(
        String::new(),
        tr("Обычные чаты (без проекта)").into(),
    )];
    let selected = catalog
        .map(|catalog| {
            choices.extend(catalog.items.iter().map(
                |project| {
                    (
                        format!("project:{}", project.id),
                        project.name.clone(),
                    )
                },
            ));
            destination
                .read()
                .clone()
                .or_else(|| {
                    catalog.for_chat(chat).map(|project| {
                        format!("project:{}", project.id)
                    })
                })
                .unwrap_or_default()
        })
        .unwrap_or_default();
    choices.push((
        "new".into(),
        tr("Создать новое пространство…").into(),
    ));
    let creating = selected == "new";
    let locked = *saving.read()
        || blocked.is_some()
        || catalog.is_none();
    let save_selected = selected.clone();
    let mut submit = move || {
        if locked || *saving.peek() {
            return;
        }
        let place = if creating {
            Placement::New(project_name.peek().clone())
        } else if let Some(id) =
            save_selected.strip_prefix("project:")
        {
            Placement::Existing(id.to_owned())
        } else {
            Placement::Ordinary
        };
        let name = title.peek().clone();
        saving.set(true);
        failure.set(None);
        spawn(async move {
            let result =
                state::edit_chat(app, chat, name, place)
                    .await;
            saving.set(false);
            if let Err(error) = result {
                failure.set(Some(format!("{error:#}")));
            }
        });
    };
    let mut submit_form = submit.clone();
    rsx! {
        div { class: "modal-backdrop confirmation-backdrop",
            onclick: close,
            section { class: "confirmation chat-edit-dialog", role: "dialog", "aria-modal": "true", "aria-labelledby": "chat-edit-title", tabindex: -1,
                onclick: move |event| event.stop_propagation(),
                onmounted: move |_| { document::eval(include_str!("../shared/dialog_focus.js")); },
                onkeydown: move |event| {
                    if event.key() == Key::Escape { event.stop_propagation(); if !*saving.peek() { app.write().chat_edit = None; } }
                },
                h2 { id: "chat-edit-title", {tr("Редактировать чат")} }
                form {
                    onsubmit: move |event| {
                        event.prevent_default();
                        submit_form();
                    },
                    label { class: "field", {tr("Название чата")}
                        input { id: "chat-edit-name", "data-dialog-focus": "", value: "{title}", maxlength: 200, required: true,
                            disabled: *saving.read(), oninput: move |event| title.set(event.value()) }
                    }
                    div { class: "field", span { {tr("Расположение / Перенести в")} }
                        build_select { id: "chat-edit-placement", label: tr("Расположение / Перенести в"), value: selected.clone(), options: choices,
                            disabled: locked, onchange: move |value| {
                                failure.set(None);
                                destination.set(Some(value));
                            } }
                    }
                    if creating {
                        label { class: "field", {tr("Название нового пространства")}
                            input { value: "{project_name}", maxlength: 120, required: true,
                                disabled: *saving.read(), oninput: move |event| project_name.set(event.value()) }
                        }
                    }
                    if let Some(message) = blocked { p { role: "status", "{message}" } }
                    if let Some(Err(error)) = loaded.as_ref() { p { role: "alert", "Не удалось загрузить пространства: {error:#}" } }
                    if let Some(message) = failure.read().as_ref() { p { role: "alert", "{message}" } }
                    div { class: "row dialog-actions",
                        button { class: "button", r#type: "button", disabled: *saving.read(), onclick: close, {tr("Отмена")} }
                        button {
                            class: "button primary",
                            r#type: "button",
                            disabled: locked,
                            onclick: move |_| submit(),
                            if *saving.read() { {tr("Сохранение…")} } else { {tr("Сохранить")} }
                        }
                    }
                }
            }
        }
    }
}

pub(super) fn project_hint(text: &str) -> bool {
    let text = text.to_lowercase();
    [
        "cargo check",
        "cargo test",
        "cargo build",
        "npm run",
        "npm test",
        "pytest",
        "docker compose",
    ]
    .iter()
    .any(|term| text.contains(term))
        || ([
            "собер",
            "сборк",
            "проверь",
            "запуст",
            "протест",
            "build",
            "check",
            "test",
        ]
        .iter()
        .any(|term| text.contains(term))
            && [
                "проект",
                "зависимост",
                "репозитор",
                "project",
                "dependencies",
                "repository",
            ]
            .iter()
            .any(|term| text.contains(term)))
}
