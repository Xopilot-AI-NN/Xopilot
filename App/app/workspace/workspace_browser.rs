// Описание: Каталог проектов, обзор выбранного проекта и локальные инструменты.
use super::project_editor;
use crate::app::i18n::tr;
use crate::{
    app::{
        shared::icons,
        state::{self, AppState, Screen},
    },
    services::{
        self,
        db::Store,
        workspaces::{self, Workspace, Workspaces},
    },
};
use dioxus::prelude::*;
use std::collections::HashMap;

const STYLES: &str = include_str!("workspace.css");

#[derive(Clone, Copy, PartialEq)]
enum ProjectField {
    Name,
    Instructions,
    Folder,
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Section {
    #[default]
    Overview,
    Chats,
    Files,
    Settings,
}

const SECTIONS: &[(Section, &str)] = &[
    (Section::Overview, "Обзор"),
    (Section::Chats, "Чаты"),
    (Section::Files, "Файлы"),
    (Section::Settings, "Настройки"),
];

/// Управляет проектами, папкой и привязками чатов.
#[component]
pub fn build_workspaces_dialog() -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut data = use_signal(|| None::<Workspaces>);
    let mut selected = use_signal(|| None::<String>);
    let mut draft = use_signal(|| None::<Workspace>);
    let mut edit_field = use_signal(|| ProjectField::Name);
    let mut query = use_signal(String::new);
    let mut files_open = use_signal(|| false);
    let mut confirming = use_signal(|| false);
    let mut status = use_signal(String::new);
    let mut sections =
        use_signal(HashMap::<String, Section>::new);
    let mut chat_query = use_signal(String::new);

    use_drop(move || {
        if let Ok(mut value) = state.try_write() {
            value.unsaved = false;
        }
    });
    use_effect(move || {
        let target = state.read().project_target.clone();
        if let Some(id) = target {
            state.write().project_target = None;
            if id.is_empty() {
                edit_field.set(ProjectField::Name);
                draft.set(Some(Workspace::default()));
            } else {
                draft.set(None);
                selected.set(Some(id));
            }
            confirming.set(false);
            files_open.set(false);
        }
    });
    let mut load = use_resource(move || async move {
        let result = async {
            let store =
                state.peek().store.clone().ok_or_else(
                    || {
                        anyhow::anyhow!(
                            "Хранилище ещё не открыто"
                        )
                    },
                )?;
            data.set(Some(
                services::runtime::blocking(move || {
                    workspaces::list_workspaces(&store)
                })
                .await?,
            ));
            Ok(())
        }
        .await;
        state::report(state, result);
    });

    let app = state.read();
    let active = app.active;
    let operation_locked =
        app.workspace_locked() || app.workspace_unsaved;
    let locked = app.unsaved || operation_locked;
    let chat_locked = locked
        || app.busy
        || app.live_active
        || app.uploading
        || !app.message_queue.is_empty();
    let workspaces = data.read();
    let project = selected
        .read()
        .as_ref()
        .and_then(|id| {
            workspaces
                .as_ref()?
                .items
                .iter()
                .find(|item| &item.id == id)
        })
        .cloned();
    let assigned = workspaces
        .as_ref()
        .and_then(|data| {
            data.chats.get(&active?.to_string())
        })
        .cloned();
    let chats = app.chats.iter().filter_map(|chat| {
        let id = workspaces
            .as_ref()?
            .chats
            .get(&chat.id.to_string())?;
        Some((chat, id))
    });
    let mut counts = HashMap::new();
    let mut project_chats = Vec::new();
    for (chat, id) in chats {
        *counts.entry(id.as_str()).or_insert(0) += 1;
        if project
            .as_ref()
            .is_some_and(|item| &item.id == id)
        {
            project_chats.push(chat.clone());
        }
    }
    let section = project
        .as_ref()
        .and_then(|item| {
            sections.read().get(&item.id).copied()
        })
        .unwrap_or_default();
    let chat_filter =
        chat_query.read().trim().to_lowercase();
    let total_chats = app.chats.len();
    let needle = query.read().trim().to_lowercase();
    let items = workspaces
        .as_ref()
        .map(|data| {
            data.items
                .iter()
                .filter(|item| {
                    item.name
                        .to_lowercase()
                        .contains(&needle)
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    rsx! {
        style { {STYLES} }
        div {
            class: "workspaces-ui",
            "aria-busy": operation_locked,
            p { class: "workspaces-status", role: "status", "{status}" }
            if let Some(item) = draft.read().clone() {
                section {
                    class: "workspaces-form workspaces-panel",
                    h2 {
                        if item.id.is_empty() { "Новое пространство" } else { "Настройки проекта" }
                    }
                    label {
                        class: "field",
                        {tr("Название")}
                        input {
                            disabled: operation_locked,
                            placeholder: "Например, Сценарии для видео",
                            maxlength: "120",
                            required: true,
                            value: "{item.name}",
                            onmounted: move |event| async move {
                                if *edit_field.peek() == ProjectField::Name {
                                    let _ = event.data().set_focus(true).await;
                                }
                            },
                            oninput: move |event| {
                                if state.peek().workspace_locked() { return; }
                                if let Some(item) = draft.write().as_mut() {
                                    item.name = event.value();
                                    state.write().unsaved = true;
                                }
                            },
                        }
                    }
                    label {
                        class: "field",
                        "Инструкции для модели"
                        textarea {
                            disabled: operation_locked,
                            placeholder: "Опишите цель проекта, стиль ответов и важные правила…",
                            value: "{item.instructions}",
                            onmounted: move |event| async move {
                                if *edit_field.peek() == ProjectField::Instructions {
                                    let _ = event.data().set_focus(true).await;
                                }
                            },
                            oninput: move |event| {
                                if state.peek().workspace_locked() { return; }
                                if let Some(item) = draft.write().as_mut() {
                                    item.instructions = event.value();
                                    state.write().unsaved = true;
                                }
                            },
                        }
                    }
                    label {
                        class: "field",
                        "Локальная папка · необязательно"
                        input {
                            disabled: operation_locked,
                            value: "{item.folder}",
                            placeholder: "/home/user/project",
                            onmounted: move |event| async move {
                                if *edit_field.peek() == ProjectField::Folder {
                                    let _ = event.data().set_focus(true).await;
                                }
                            },
                            oninput: move |event| {
                                if state.peek().workspace_locked() { return; }
                                if let Some(item) = draft.write().as_mut() {
                                    item.folder = event.value();
                                    state.write().unsaved = true;
                                }
                            },
                        }
                    }
                    p {
                        class: "notice",
                        if cfg!(target_os="android") { "На Android доступны каталоги приложения." }
                        else { "Оставьте поле пустым, если нужны только чаты без файлов проекта." }
                    }
                    div {
                        class: "row",
                        button {
                            class: "button primary",
                            disabled: operation_locked || item.name.trim().is_empty() || workspaces.is_none(),
                            onclick: move |_| {
                                let Some(mut item) = draft.peek().clone() else { return; };
                                let Some(write) = state::WorkspaceWrite::begin(state) else { return; };
                                if item.id.is_empty() {
                                    item.id = uuid::Uuid::new_v4().to_string();
                                }
                                let id = item.id.clone();
                                spawn(async move {
                                    let _write = write;
                                    let result = async {
                                        let saved = update_workspaces(state, move |store| workspaces::save_workspace(store, item)).await?;
                                        publish_workspaces(state, data, saved);
                                        selected.set(Some(id));
                                        draft.set(None);
                                        state.write().unsaved = false;
                                        status.set("Пространство сохранено".into());
                                        Ok(())
                                    }.await;
                                    state::report(state, result);
                                });
                            },
                            if item.id.is_empty() { "Создать пространство" } else { "Сохранить изменения" }
                        }
                        button {
                            class: "button",
                            disabled: operation_locked,
                            onclick: move |_| {
                                if state.peek().workspace_locked() { return; }
                                draft.set(None);
                                state.write().unsaved = false;
                            },
                            {tr("Отмена")}
                        }
                    }
                }
            } else if let Some(workspace) = project {
                div {
                    class: "workspaces-detail",
                    key: "{workspace.id}",
                    button {
                        class: "button workspaces-back",
                        disabled: locked,
                        onclick: move |_| {
                            if workspace_locked(state) { return; }
                            selected.set(None);
                            chat_query.set(String::new());
                            files_open.set(false);
                            confirming.set(false);
                            status.set(String::new());
                        },
                        icons::build_icon { name: "arrow_back" }
                        "К списку проектов"
                    }
                    header {
                        class: "workspaces-hero",
                        div { class: "workspaces-mark", icons::build_icon { name: "folder_open" } }
                        div {
                            class: "workspaces-heading",
                            p { class: "workspaces-kicker", "Проект" }
                            h2 {
                                tabindex: -1,
                                onmounted: move |event| async move { let _ = event.data().set_focus(true).await; },
                                "{workspace.name}"
                            }
                        }
                        div {
                            class: "row workspaces-actions",
                            button {
                                class: "button",
                                disabled: locked || *confirming.read(),
                                onclick: {
                                    let workspace = workspace.clone();
                                    move |_| {
                                        if workspace_locked(state) || *confirming.peek() { return; }
                                        status.set(String::new());
                                        files_open.set(false);
                                        edit_field.set(ProjectField::Name);
                                        draft.set(Some(workspace.clone()));
                                    }
                                },
                                "Изменить"
                            }
                            button {
                                class: "button workspaces-delete danger",
                                disabled: locked || *confirming.read(),
                                onclick: move |_| {
                                    if workspace_locked(state) || *confirming.peek() { return; }
                                    status.set(String::new());
                                    confirming.set(true);
                                    files_open.set(false);
                                },
                                "Удалить пространство"
                            }
                        }
                    }
                    if *confirming.read() {
                        section {
                            class: "workspaces-panel workspaces-confirm",
                            role: "alert",
                            p { "Удалить пространство? Чаты и файлы на устройстве сохранятся." }
                            div {
                                class: "row",
                                button {
                                    class: "button",
                                    disabled: operation_locked,
                                    onclick: move |_| {
                                        if !state.peek().workspace_locked() {
                                            confirming.set(false);
                                        }
                                    },
                                    {tr("Отмена")}
                                }
                                button {
                                    class: "button danger",
                                    disabled: locked,
                                    onclick: {
                                        let id = workspace.id.clone();
                                        move |_| {
                                            if state.peek().unsaved || !*confirming.peek() { return; }
                                            let Some(write) = state::WorkspaceWrite::begin(state) else { return; };
                                            let id = id.clone();
                                            spawn(async move {
                                                let _write = write;
                                                let result = async {
                                                    let saved = update_workspaces(state, move |store| workspaces::delete_workspace(store, &id)).await?;
                                                    publish_workspaces(state, data, saved);
                                                    selected.set(None);
                                                    confirming.set(false);
                                                    files_open.set(false);
                                                    status.set("Пространство удалено".into());
                                                    Ok(())
                                                }.await;
                                                state::report(state, result);
                                            });
                                        }
                                    },
                                    "Подтвердить удаление пространства"
                                }
                            }
                        }
                    } else if *files_open.read() {
                        project_editor::build_project_editor {
                            key: "{workspace.id}",
                            workspace: workspace.clone(),
                            on_close: move |_| files_open.set(false),
                        }
                    } else {
                        nav { class: "workspaces-sections workspaces-tabs", "aria-label": "Разделы проекта",
                            for (target, label) in SECTIONS.iter().copied() {
                                button { class: "button", "aria-pressed": section == target,
                                    onclick: { let id = workspace.id.clone(); move |_| { sections.write().insert(id.clone(), target); } },
                                    icons::build_icon { name: match target {
                                        Section::Overview => "workspaces",
                                        Section::Chats => "chat_bubble_outline",
                                        Section::Files => "folder_open",
                                        Section::Settings => "settings",
                                    } }
                                    "{label}"
                                }
                            }
                        }
                        div {
                            class: "workspaces-start",
                            button {
                                class: "button primary",
                                disabled: chat_locked,
                                onclick: {
                                    let id = workspace.id.clone();
                                    move |_| {
                                        let id = id.clone();
                                        spawn(async move {
                                            state::report(state, state::new_project_chat(state, id).await);
                                        });
                                    }
                                },
                                icons::build_icon { name: "add_comment" }
                                "Новый чат в проекте"
                            }
                            if crate::services::platform_capabilities::capabilities().workspace_filesystem.is_supported() && !workspace.folder.is_empty() {
                                button {
                                    class: "button",
                                    disabled: chat_locked,
                                    onclick: {
                                        let project_id = workspace.id.clone();
                                        let current_project = assigned.as_deref() == Some(project_id.as_str());
                                        let target = project_chats.first().map(|chat| chat.id);
                                        move |_| {
                                            if workspace_locked(state) { return; }
                                            let project_id = project_id.clone();
                                            spawn(async move {
                                                let result = async {
                                                    if !current_project {
                                                        match target {
                                                            Some(chat) => state::switch_chat(state, chat).await?,
                                                            None => state::new_project_chat(state, project_id.clone()).await?,
                                                        }
                                                    }
                                                    if state.peek().workspace.as_ref().is_some_and(|project| project.id == project_id)
                                                        && !workspace_locked(state) {
                                                        state.write().workspace_view = true;
                                                        state::navigate(state, Screen::Chat);
                                                    }
                                                    Ok(())
                                                }.await;
                                                state::report(state, result);
                                            });
                                        }
                                    },
                                    "Открыть рабочую область"
                                }
                            }
                        }
                        if section == Section::Overview {
                            div { class: "workspaces-chips",
                                span { class: if workspace.folder.is_empty() { "workspaces-chip" } else { "workspaces-chip is-ok" },
                                    if workspace.folder.is_empty() { "Без папки" } else { "Папка подключена" }
                                }
                                span { class: "workspaces-chip", "Чатов: {project_chats.len()}" }
                                span { class: if workspace.instructions.trim().is_empty() { "workspaces-chip" } else { "workspaces-chip is-ok" },
                                    if workspace.instructions.trim().is_empty() { "Без инструкций" } else { "Инструкции заданы" }
                                }
                            }
                            div { class: "workspaces-overview-grid",
                                section { class: "workspaces-panel workspaces-context",
                                    div { class: "workspaces-panel-heading",
                                        icons::build_icon { name: "folder_open" }
                                        h3 { "Папка проекта" }
                                    }
                                    if workspace.folder.is_empty() {
                                        p { class: "workspaces-muted", "Подключите локальную папку, чтобы открывать файлы, редактор и терминал прямо в чате." }
                                    } else {
                                        p { class: "workspaces-path", code { "{workspace.folder}" } }
                                    }
                                    div { class: "row workspaces-actions",
                                        button { class: "button", disabled: locked,
                                            onclick: { let item = workspace.clone(); move |_| {
                                                if workspace_locked(state) { return; }
                                                status.set(String::new());
                                                edit_field.set(ProjectField::Folder);
                                                draft.set(Some(item.clone()));
                                            } },
                                            if workspace.folder.is_empty() { "Подключить папку" } else { "Изменить" }
                                        }
                                        if !workspace.folder.is_empty() {
                                            button { class: "button", disabled: locked,
                                                onclick: move |_| {
                                                    if !workspace_locked(state) && !*confirming.peek() {
                                                        files_open.set(true);
                                                    }
                                                },
                                                "Открыть файлы"
                                            }
                                        }
                                    }
                                }
                                section { class: "workspaces-panel workspaces-context",
                                    div { class: "workspaces-panel-heading",
                                        icons::build_icon { name: "edit_note" }
                                        h3 { "Инструкции для модели" }
                                    }
                                    if workspace.instructions.trim().is_empty() {
                                        p { class: "workspaces-muted", "Опишите цель, стек и правила ответов — модель будет учитывать их во всех чатах этого проекта." }
                                    } else {
                                        p { class: "workspaces-instructions", "{workspace.instructions}" }
                                    }
                                    button { class: "button", disabled: locked,
                                        onclick: { let item = workspace.clone(); move |_| {
                                            if workspace_locked(state) { return; }
                                            status.set(String::new());
                                            edit_field.set(ProjectField::Instructions);
                                            draft.set(Some(item.clone()));
                                        } },
                                        if workspace.instructions.trim().is_empty() { "Добавить инструкции" } else { "Изменить" }
                                    }
                                }
                            }
                            if !project_chats.is_empty() {
                                section { class: "workspaces-panel workspaces-context workspaces-recent-chats",
                                    div { class: "workspaces-panel-heading",
                                        icons::build_icon { name: "chat_bubble_outline" }
                                        h3 { "Последние чаты" }
                                        span { class: "workspaces-count", "{project_chats.len()}" }
                                    }
                                    ul { class: "workspaces-chat-list",
                                        for chat in project_chats.iter().take(3) {
                                            li { key: "{chat.id}",
                                                button {
                                                    class: "workspaces-link workspaces-chat",
                                                    aria_current: if active == Some(chat.id) { "true" } else { "false" },
                                                    disabled: chat_locked,
                                                    onclick: { let id = chat.id; move |_| {
                                                        spawn(async move {
                                                            state::report(state, state::switch_chat(state, id).await);
                                                        });
                                                    } },
                                                    span {
                                                        strong { "{chat.title}" }
                                                        small {
                                                            if active == Some(chat.id) { "Текущий чат · " }
                                                            "Сообщений: {chat.count}"
                                                        }
                                                    }
                                                    icons::build_icon { name: "chevron_right" }
                                                }
                                            }
                                        }
                                    }
                                    if project_chats.len() > 3 {
                                        button { class: "button",
                                            onclick: { let id = workspace.id.clone(); move |_| { sections.write().insert(id.clone(), Section::Chats); } },
                                            "Показать все чаты ({project_chats.len()})"
                                        }
                                    }
                                }
                            }
                        }
                        if section == Section::Chats {
                            section {
                                class: "workspaces-panel workspaces-chats",
                                div {
                                    class: "workspaces-panel-heading",
                                    icons::build_icon { name: "chat_bubble_outline" }
                                    h3 { "Чаты проекта" }
                                    span { class: "workspaces-count", "{project_chats.len()}" }
                                }
                                if project_chats.is_empty() {
                                    p { class: "workspaces-empty", "Начните новый чат или привяжите уже открытый." }
                                } else {
                                    label { class: "outlined-search",
                                        icons::build_icon { name: "search" }
                                        input { value: "{chat_query}", placeholder: "Поиск чатов проекта", "aria-label": "Поиск чатов проекта", oninput: move |event| chat_query.set(event.value()) }
                                    }
                                    if !project_chats.iter().any(|chat| chat.title.to_lowercase().contains(&chat_filter)) {
                                        p { class: "workspaces-empty", "Нет чатов с таким названием." }
                                    }
                                    ul {
                                        class: "workspaces-chat-list",
                                        for chat in project_chats.iter().filter(|chat| chat.title.to_lowercase().contains(&chat_filter)) {
                                            li {
                                                key: "{chat.id}",
                                                button {
                                                    class: "workspaces-link workspaces-chat",
                                                    aria_current: if active == Some(chat.id) { "true" } else { "false" },
                                                    disabled: chat_locked,
                                                    onclick: { let id = chat.id; move |_| {
                                                        spawn(async move {
                                                            state::report(state, state::switch_chat(state, id).await);
                                                        });
                                                    } },
                                                    span {
                                                        strong { "{chat.title}" }
                                                        small {
                                                            if active == Some(chat.id) { "Текущий чат · " }
                                                            "Сообщений: {chat.count}"
                                                        }
                                                    }
                                                    icons::build_icon { name: "chevron_right" }
                                                }
                                            }
                                        }
                                    }
                                }
                                button {
                                    class: "button",
                                    disabled: locked || active.is_none() || assigned.as_deref() == Some(workspace.id.as_str()),
                                    onclick: {
                                        let id = workspace.id.clone();
                                        move |_| {
                                            let Some(chat) = active else { return; };
                                            if workspace_locked(state) || state.peek().active != Some(chat) { return; }
                                            let Some(write) = state::WorkspaceWrite::begin(state) else { return; };
                                            let id = id.clone();
                                            spawn(async move {
                                                let _write = write;
                                                let result = async {
                                                    let saved = update_workspaces(state, move |store| workspaces::assign_chat(store, chat, &id)).await?;
                                                    publish_workspaces(state, data, saved);
                                                    status.set("Чат привязан к проекту".into());
                                                    Ok(())
                                                }.await;
                                                state::report(state, result);
                                            });
                                        }
                                    },
                                    if assigned.as_deref() == Some(workspace.id.as_str()) {
                                        "✓ Текущий чат в проекте"
                                    } else {
                                        "Привязать текущий чат"
                                    }
                                }
                            }
                        }
                        if section == Section::Files {
                            section { class: "workspaces-panel workspaces-context",
                                div {
                                    class: "workspaces-panel-heading",
                                    icons::build_icon { name: "folder_open" }
                                    h3 { "Файлы проекта" }
                                }
                                if workspace.folder.is_empty() {
                                    p { class: "workspaces-muted", "Локальная папка ещё не подключена. Укажите путь, чтобы открыть дерево файлов и редактор." }
                                    button {
                                        class: "button primary",
                                        disabled: locked,
                                        onclick: {
                                            let workspace = workspace.clone();
                                            move |_| {
                                                if workspace_locked(state) { return; }
                                                status.set(String::new());
                                                edit_field.set(ProjectField::Folder);
                                                draft.set(Some(workspace.clone()));
                                            }
                                        },
                                        "Подключить папку"
                                    }
                                } else {
                                    p { class: "workspaces-path", code { "{workspace.folder}" } }
                                    div { class: "row workspaces-actions",
                                        button {
                                            class: "button primary",
                                            disabled: locked,
                                            onclick: move |_| {
                                                if !workspace_locked(state) && !*confirming.peek() {
                                                    files_open.set(true);
                                                }
                                            },
                                            "Открыть файлы"
                                        }
                                        button { class: "button", disabled: locked,
                                            onclick: { let item = workspace.clone(); move |_| {
                                                if workspace_locked(state) { return; }
                                                edit_field.set(ProjectField::Folder);
                                                draft.set(Some(item.clone()));
                                            } },
                                            "Изменить папку"
                                        }
                                    }
                                }
                            }
                        }
                        if section == Section::Settings {
                            div { class: "workspaces-settings-stack",
                                if !cfg!(target_os="android") {
                                    section { class: "workspaces-panel workspaces-context",
                                        div { class: "workspaces-panel-heading",
                                            icons::build_icon { name: "code" }
                                            h3 { "Редактор" }
                                        }
                                        p { class: "workspaces-muted", "Файлы открываются во встроенном редакторе. При желании можно подключить VS Code или Zed." }
                                        button { class: "button", disabled: locked, onclick: move |_| {
                                            state::navigate(state, Screen::Settings);
                                            state::select_settings_section(state, Some(1));
                                        }, "Настроить внешний редактор" }
                                    }
                                }
                                section { class: "workspaces-panel workspaces-context",
                                    div { class: "workspaces-panel-heading",
                                        icons::build_icon { name: "lock_outline" }
                                        h3 { "Доступ и безопасность" }
                                    }
                                    p { class: "workspaces-muted", "Агент работает с правами текущего чата. Доступ к компьютеру выдаётся отдельно, а команды запускаются в папке проекта через вкладку «Терминал»." }
                                }
                                ProjectCode { key:"{workspace.id}", workspace:workspace.id.clone(), locked }
                            }
                        }
                    }
                }
            } else {
                header {
                    class: "workspaces-catalog-heading",
                    div {
                        h2 {
                            tabindex: -1,
                            onmounted: move |event| async move { let _ = event.data().set_focus(true).await; },
                            "Проекты"
                        }
                        p { "Чаты, инструкции и локальные файлы в одном месте." }
                    }
                    button {
                        class: "button primary",
                        disabled: locked || workspaces.is_none(),
                        onclick: move |_| {
                            if workspace_locked(state) || data.peek().is_none() { return; }
                            status.set(String::new());
                            edit_field.set(ProjectField::Name);
                            draft.set(Some(Workspace::default()));
                        },
                        icons::build_icon { name: "add" }
                        "Новое пространство"
                    }
                }
                button {
                    class: "workspaces-link workspaces-all-chats workspace-all",
                    disabled: locked,
                    onclick: move |_| state::navigate(state, Screen::Chats),
                    span { class: "workspaces-mark", icons::build_icon { name: "forum_outlined" } }
                    span {
                        class: "workspaces-link-copy",
                        strong { {tr("Все чаты")} }
                        small { "Чатов: {total_chats}" }
                    }
                    icons::build_icon { name: "chevron_right" }
                }
                label {
                    class: "outlined-search",
                    icons::build_icon { name: "search" }
                    input {
                        value: "{query}",
                        placeholder: "Поиск пространств",
                        "aria-label": "Поиск пространств",
                        oninput: move |event| query.set(event.value()),
                    }
                }
                if workspaces.is_none() {
                    if load.finished() {
                        div {
                            class: "workspaces-empty",
                            p { "Не удалось загрузить проекты." }
                            button { class: "button", onclick: move |_| load.restart(), {tr("Повторить")} }
                        }
                    } else {
                        p { class: "workspaces-empty", "Загрузка проектов…" }
                    }
                } else if items.is_empty() {
                    p {
                        class: "workspaces-empty",
                        if needle.is_empty() {
                            "Проектов пока нет. Создайте пространство, чтобы объединить чаты и контекст."
                        } else {
                            "По этому запросу ничего не найдено."
                        }
                    }
                } else {
                    ul {
                        class: "workspaces-grid",
                        for workspace in items {
                            li {
                                key: "{workspace.id}",
                                button {
                                    class: "workspaces-link workspaces-card",
                                    disabled: locked,
                                    onclick: {
                                        let id = workspace.id.clone();
                                        move |_| {
                                            if workspace_locked(state) { return; }
                                            selected.set(Some(id.clone()));
                                            status.set(String::new());
                                        }
                                    },
                                    span { class: "workspaces-mark", icons::build_icon { name: "folder_open" } }
                                    span {
                                        class: "workspaces-link-copy",
                                        strong { "{workspace.name}" }
                                        small { "Чатов: {counts.get(workspace.id.as_str()).copied().unwrap_or_default()}" }
                                        if assigned.as_deref() == Some(workspace.id.as_str()) {
                                            small { class: "workspaces-current", "Текущий чат здесь" }
                                        }
                                    }
                                    icons::build_icon { name: "chevron_right" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn workspace_locked(state: Signal<AppState>) -> bool {
    let value = state.peek();
    value.unsaved
        || value.workspace_unsaved
        || value.workspace_locked()
}

fn publish_workspaces(
    mut state: Signal<AppState>,
    mut data: Signal<Option<Workspaces>>,
    saved: Workspaces,
) {
    // Обновление проекта меняет подпись чата, но не его историю или черновик.
    let mut value = state.write();
    let workspace = value
        .active
        .and_then(|chat| saved.for_chat(chat))
        .cloned();
    value.workspace_name = workspace.as_ref().map_or_else(
        || "Все чаты".into(),
        |item| item.name.clone(),
    );
    value.workspace = workspace;
    drop(value);
    data.set(Some(saved));
}

async fn update_workspaces(
    state: Signal<AppState>,
    update: impl FnOnce(&Store) -> anyhow::Result<Workspaces>
    + Send
    + 'static,
) -> anyhow::Result<Workspaces> {
    let store = state::store(state)?;
    services::runtime::blocking(move || update(&store))
        .await
}

#[component]
fn ProjectCode(workspace: String, locked: bool) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let project = workspace.clone();
    let items = use_resource(move || {
        let project = project.clone();
        async move {
            let store = state::store(state)?;
            services::runtime::blocking(move || {
                Ok(services::canvases::list_documents(
                    &store,
                )?
                .into_iter()
                .filter(|doc| {
                    doc.kind == "code"
                        && doc.workspace_id.as_ref()
                            == Some(&project)
                })
                .map(|doc| (doc.id, doc.title))
                .collect::<Vec<_>>())
            })
            .await
        }
    });
    let open = use_callback(move |id: Option<String>| {
        if workspace_locked(state) {
            return;
        }
        state::navigate(state, Screen::Canvas);
        let mut app = state.write();
        if app.screen != Screen::Canvas {
            return;
        }
        app.canvas_import = id.is_none().then(|| {
            services::canvases::Document {
                kind: "code".into(),
                title: tr("Код проекта").into(),
                workspace_id: Some(workspace.clone()),
                ..Default::default()
            }
        });
        app.canvas_target = id;
    });
    rsx! {
        section {class:"workspaces-panel workspaces-context project-code",
            h3 {{tr("Код проекта")}}
            p {{tr("Для запуска выберите «Рядом» или «Предпросмотр» в Canvas. Код выполняется на устройстве.")}}
            button {class:"button primary", disabled:locked, onclick:move |_|open.call(None),
                icons::build_icon {name:"add"}
                {tr("Создать кодовый Canvas")}
            }
            match &*items.read() {
                None=>rsx! {p {role:"status",{tr("Загрузка…")}}},
                Some(Err(error))=>rsx! {p {role:"alert","{error}"}},
                Some(Ok(rows))=>rsx! {
                    for (id,title) in rows {
                        button {key:"{id}",class:"button",disabled:locked,
                            onclick:{let id=id.clone();move |_|open.call(Some(id.clone()))},
                            icons::build_icon {name:"code"}
                            "{title}"
                        }
                    }
                }
            }
        }
    }
}
