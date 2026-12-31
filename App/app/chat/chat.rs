// Файл: App/app/chat/chat.rs
// Описание: Заголовок, лента и ввод собраны в общем окне.
use super::{composer, messages::message};
use crate::app::i18n::tr;
use crate::app::{
    menu::buttons::brand,
    shared::icons,
    state::{self, AppState, Screen},
};
use crate::services::task_history::RequestStatus;
use dioxus::prelude::*;

fn focus_chat_control(id: &'static str) {
    document::eval(&format!(
        "requestAnimationFrame(() => {{
            const control = document.getElementById('{id}');
            const target = control?.matches(':disabled') ? document.getElementById('chat-tools-toggle') : control;
            target?.focus({{preventScroll: true}});
        }});"
    ));
}

#[component]
fn Welcome() -> Element {
    let state = use_context::<Signal<AppState>>();
    let timers =
        try_consume_context::<super::timer::Timers>();
    let (active, configured) = use_memo(move || {
        let app = state.read();
        (app.active, !app.model.is_empty())
    })();
    rsx! {
        div { class: "empty chat-welcome",
            icons::build_icon { name: "auto_awesome" }
            h1 { {tr("С чего начнём?")} }
            if configured {
                p { {tr("Напишите вопрос, прикрепите файл или начните голосовой разговор.")} }
                div { class: "welcome-actions",
                    button { class: "button", onclick: move |_| state::navigate(state, Screen::Templates),
                        icons::build_icon { name: "text_snippet" }
                        {tr("Шаблоны")}
                    }
                    button { class: "button", onclick: move |_| state::navigate(state, Screen::Canvas),
                        icons::build_icon { name: "draw" }
                        "Canvas"
                    }
                    if let (Some(timers), Some(chat)) = (timers, active) {
                        button { class: "button",
                            onclick: move |_| timers.open(Some(chat), state.peek().draft.text.clone()),
                            icons::build_icon { name: "timer" }
                            {tr("Таймер ИИ")}
                        }
                    }
                }
            } else {
                p { {tr("Выберите модель из каталога или подключите своего провайдера.")} }
                div { class: "welcome-actions",
                    button { class: "button primary", onclick: move |_| state::navigate(state, Screen::Model),
                        icons::build_icon { name: "storage" }
                        {tr("Выбрать модель")}
                    }
                    button { class: "button", onclick: move |_| state::navigate(state, Screen::Api),
                        crate::settings::models::main::CloudIcon {}
                        {tr("Подключить API")}
                    }
                }
            }
        }
    }
}

/// Собирает заголовок, сообщения, карточки действий и строку ввода.
#[component]
pub fn build_chat() -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut query = use_signal(String::new);
    let mut searching = use_signal(|| false);
    let mut bookmarks_only = use_signal(|| false);
    let mut popup = use_signal(|| false);
    let mut scrolled_up = use_signal(|| false);
    let timers =
        try_consume_context::<super::timer::Timers>();
    let mut deleting = use_signal(|| false);
    // Draft edits and streaming deltas share AppState with the history.
    // Compare a cheap key before cloning potentially megabytes of text.
    let revision = use_memo(move || {
        let app = state.read();
        (
            app.session_revision,
            app.active,
            app.history_revision,
        )
    });
    let messages = use_memo(move || {
        let _ = revision();
        state.peek().messages.clone()
    });
    let running = use_memo(move || {
        let app = state.read();
        (app.busy, app.active_request)
    });
    let saved_actions = use_memo(move || {
        let _ = revision();
        let (_, current) = running();
        let value = state.peek();
        value
            .messages
            .iter()
            .filter(|message| Some(message.id) != current)
            .filter_map(|message| {
                value.action_history.get(&message.id).map(
                    |actions| (message.id, actions.clone()),
                )
            })
            .collect::<std::collections::HashMap<_, _>>()
    });
    // A streamed tool event only invalidates the current request's log.
    let live_actions = use_memo(move || {
        let app = state.read();
        let id = app.active_request?;
        Some((id, app.action_history.get(&id)?.clone()))
    });
    let history = use_memo(move || {
        let value = state.read();
        (
            value.bookmarks.clone(),
            value.requests.statuses.clone(),
            value.requests.replies.clone(),
        )
    });
    let messages = messages.read();
    let saved_actions = saved_actions.read();
    let live_actions = live_actions.read();
    let actions_for = |id: &i64| {
        live_actions
            .as_ref()
            .filter(|(current, _)| current == id)
            .map(|(_, actions)| actions)
            .or_else(|| saved_actions.get(id))
    };
    let history = history.read();
    let (bookmarks, statuses, replies) = &*history;
    let reply_requests =
        crate::services::reply_series::reply_requests(
            &messages, replies,
        );
    let incomplete = replies
        .iter()
        .filter_map(|(id, reply)| {
            statuses
                .get(id)
                .filter(|status| {
                    matches!(
                        status,
                        RequestStatus::Interrupted
                            | RequestStatus::Failed
                    )
                })
                .map(|status| (*reply, *status))
        })
        .collect::<std::collections::HashMap<_, _>>();
    let mut replies_seen = std::collections::HashSet::new();
    let clarifications = messages
        .iter()
        .filter_map(|message| {
            let reply = replies.get(&message.id)?;
            (!replies_seen.insert(*reply))
                .then_some(message.id)
        })
        .collect::<std::collections::HashSet<_>>();
    let (active_request, follow_up, busy) =
        use_memo(move || {
            let value = state.read();
            let follow_up = value
                .follow_up
                .as_ref()
                .filter(|(_, token)| !token.is_cancelled())
                .map(|(id, _)| *id);
            (value.active_request, follow_up, value.busy)
        })();
    let stream_after = messages
        .iter()
        .rev()
        .find(|message| {
            statuses.get(&message.id)
                == Some(&RequestStatus::Applying)
        })
        .map(|message| message.id)
        .or(active_request);

    let header = use_memo(move || {
        let value = state.read();
        let active = value.active;
        let title = value
            .chats
            .iter()
            .find(|c| Some(c.id) == active)
            .map(|c| {
                crate::app::i18n::chat_title(&c.title)
                    .to_owned()
            })
            .unwrap_or_else(|| tr("Новый чат").into());
        let workspace = if value.workspace_name.is_empty() {
            tr("Все чаты").to_owned()
        } else {
            value.workspace_name.clone()
        };
        let show_transfer = active.is_some()
            && value.workspace.is_none()
            && (super::edit_chat::project_hint(
                &value.draft.text,
            ) || value
                .messages
                .iter()
                .rev()
                .find(|msg| msg.role == "user")
                .is_some_and(|msg| {
                    super::edit_chat::project_hint(
                        &msg.content,
                    )
                }));
        let show_workspace = crate::services::platform_capabilities::capabilities().workspace_filesystem.is_supported()
            && value
                .workspace
                .as_ref()
                .is_some_and(|w| !w.folder.is_empty());
        let workspace_view = value.workspace_view;
        let panel_locked = value.workspace_locked()
            || (workspace_view && value.workspace_unsaved);
        (
            active,
            title,
            workspace,
            show_transfer,
            show_workspace,
            workspace_view,
            panel_locked,
            value.reply_jump,
        )
    });
    let (
        active,
        title,
        workspace,
        show_transfer,
        show_workspace,
        workspace_view,
        panel_locked,
        reply_jump,
    ) = header();
    let transcript = use_memo(move || {
        let app = state.read();
        app.live_transcript
            .as_ref()
            .filter(|(id, _)| {
                app.live_active && Some(*id) == app.active
            })
            .map(|(_, text)| text.clone())
    })();
    // Only the reply bubble subscribes to individual chunks.
    let has_stream_text = use_memo(move || {
        !state.read().streaming.trim().is_empty()
    })();
    let mut previous_chat = use_signal(|| active);
    use_effect(use_reactive(
        (&active,),
        move |(active,)| {
            // Фильтр предыдущего чата не должен скрывать сообщения нового.
            query.set(String::new());
            searching.set(false);
            bookmarks_only.set(false);
            popup.set(false);
            deleting.set(false);
            if previous_chat.peek().is_some()
                && *previous_chat.peek() != active
            {
                scrolled_up.set(false);
                document::eval(
                    "const list = document.getElementById('chat-messages'); if (list) list.scrollTop = 0;",
                );
            }
            previous_chat.set(active);
        },
    ));
    let mut visible_limit = use_signal(|| 40usize);
    use_effect(use_reactive(
        (&reply_jump,),
        move |(target,)| {
            if let Some(id) = target {
                query.set(String::new());
                searching.set(false);
                bookmarks_only.set(false);
                // Старое сообщение сначала должно попасть в список.
                let position = state
                    .peek()
                    .messages
                    .iter()
                    .rev()
                    .position(|m| m.id == id);
                if let Some(position) = position
                    && position >= *visible_limit.peek()
                {
                    visible_limit.set(position + 1);
                }
                state.write().reply_jump = None;
                document::eval(&format!(
                    "let tries=60; const jump=()=>{{ const item=document.getElementById('chat-message-{id}'); if(item) requestAnimationFrame(()=>item.scrollIntoView({{block:'center'}})); else if(tries-->0) requestAnimationFrame(jump); }}; requestAnimationFrame(jump);"
                ));
            }
        },
    ));
    let needle = query.read().to_lowercase();
    let filtering =
        !needle.is_empty() || *bookmarks_only.read();
    let filtered: Vec<_> = messages
        .iter()
        .rev()
        .filter(|m| {
            (needle.is_empty()
                || m.content
                    .to_lowercase()
                    .contains(&needle))
                && (!*bookmarks_only.read()
                    || bookmarks.contains(&m.id))
        })
        .collect();
    let hidden_older = if filtering {
        0
    } else {
        filtered.len().saturating_sub(*visible_limit.read())
    };
    let visible = if filtering {
        filtered.as_slice()
    } else {
        let cap =
            (*visible_limit.read()).min(filtered.len());
        &filtered[..cap]
    };
    #[cfg(all(
        feature = "desktop",
        not(target_os = "android")
    ))]
    let pet_menu = rsx! {
        crate::app::main::pet::build_pet_menu {
            on_interact: move |_| popup.set(false),
            on_settings: move |_| {
                popup.set(false);
                state::navigate(state, Screen::Settings);
                state::select_settings_section(state, Some(1));
            }
        }
    };
    #[cfg(not(all(
        feature = "desktop",
        not(target_os = "android")
    )))]
    let pet_menu = rsx! {};
    rsx! {
        header {
            class: "chat-header",
            div {
                class: "mobile-header-menu",
                brand::build_brand_button {
                    icon: "menu",
                    label: tr("Открыть меню"),
                    size: 44,
                    onclick: move |_| state.peek().set_sidebar(true),
                }
            }
            div {
                class: "header-title",
                button {
                    class: "chat-title-edit", r#type: "button", title: tr("Редактировать чат"), "aria-haspopup": "dialog",
                    disabled: active.is_none(), onclick: move |_| state.write().chat_edit = active,
                    strong { "{title}" }
                }
                small {
                    "{workspace}"
                }
            }
            composer::metrics::ChatMetrics {}
            div {
                class: "chat-header-actions",
                if timers.is_some() { super::timer::Badge {} }
                if show_transfer {
                    button { class: "plain-icon chat-header-action", title: tr("Перенести в проект"), "aria-label": tr("Перенести в проект"), "aria-haspopup": "dialog",
                        onclick: move |_| state.write().chat_edit = active,
                        icons::build_icon { name: "drive_file_move" }
                    }
                }
                if show_workspace {
                    button { class: "plain-icon chat-header-action", title: tr("Панель проекта"), "aria-label": tr("Панель проекта"), "aria-expanded": workspace_view,
                        disabled: panel_locked, onclick: move |_| state.write().workspace_view = !workspace_view,
                        icons::build_icon { name: if workspace_view { "right_panel_close" } else { "right_panel_open" } }
                    }
                }
                button {
                    id: "chat-search-toggle",
                    class: "plain-icon chat-header-action",
                    title: tr("Поиск в чате"),
                    "aria-label": tr("Поиск в чате"),
                    "aria-expanded": *searching.read(),
                    "aria-controls": searching.read().then_some("chat-message-search"),
                    disabled: messages.is_empty() && !*searching.read(),
                    onclick: move |_| {
                        let was_open = *searching.peek();
                        let open = !was_open || *bookmarks_only.peek();
                        query.set(String::new());
                        bookmarks_only.set(false);
                        searching.set(open);
                        if open && was_open {
                            focus_chat_control("chat-search-input");
                        }
                    },
                    icons::build_icon { name: "search" }
                }
                button {
                    id: "chat-tools-toggle",
                    class: "plain-icon chat-header-action chat-tools-toggle",
                    title: tr("Действия чата"),
                    "aria-label": tr("Действия чата"),
                    "aria-haspopup": "menu",
                    "aria-expanded": *popup.read(),
                    "aria-controls": popup.read().then_some("chat-tools-menu"),
                    onclick: move |_| {
                        let open = *popup.peek();
                        popup.set(!open);
                    },
                    icons::build_icon { name: "more_horiz" }
                    span { class: "chat-tools-label", {tr("Действия")} }
                }
            }
            if *popup.read() {
                crate::app::shared::popover::build_popover {
                    id: "chat-tools-menu",
                    anchor: "chat-tools-toggle",
                    onclose: move |_| popup.set(false),
                    button {
                        class: "popup-item mobile-popup-item",
                        role: "menuitem",
                        disabled: busy,
                        onclick: move |_| {
                            popup.set(false);
                            spawn(async move {
                                let result = state::new_chat(state).await;
                                state::report(state, result);
                            });
                        },
                        icons::build_icon { name: "add_comment" }
                        {tr("Новый чат")}
                    }
                    div {
                        class: "chat-menu-group",
                        role: "group",
                        "aria-label": tr("В этом чате"),
                        span { class: "chat-menu-heading", "aria-hidden": "true", {tr("В этом чате")} }
                        if active.is_some() {
                            button { class: "popup-item", role: "menuitem", "aria-haspopup": "dialog",
                                onclick: move |_| { popup.set(false); state.write().chat_edit = active; },
                                icons::build_icon { name: "edit" }
                                {tr("Редактировать и перенести чат")}
                            }
                        }
                        button {
                            class: "popup-item",
                            role: "menuitem",
                            onclick: move |_| {
                                popup.set(false);
                                bookmarks_only.set(true);
                                query.set(String::new());
                                let was_open = *searching.peek();
                                searching.set(true);
                                if was_open {
                                    focus_chat_control("chat-search-input");
                                }
                            },
                            icons::build_icon { name: "bookmark_border" }
                            {tr("Закладки")}
                        }
                        if !filtered.is_empty() {
                            button {
                                class: "popup-item",
                                role: "menuitem",
                                onclick: move |_| {
                                    popup.set(false);
                                    focus_chat_control("chat-tools-toggle");
                                    document::eval("const list=document.getElementById('chat-messages');if(list)list.scrollTop=0;");
                                },
                                icons::build_icon { name: "arrow_downward" }
                                {tr("К последним сообщениям")}
                            }
                        }
                        if active.is_some() {
                            button {
                                class: "popup-item",
                                role: "menuitem",
                                onclick: move |_| {
                                    popup.set(false);
                                    focus_chat_control("chat-tools-toggle");
                                    spawn(async move {
                                        let result = state::export_chat(state).await;
                                        state::report(state, result);
                                    });
                                },
                                icons::build_icon { name: "download" }
                                {tr("Экспортировать чат")}
                            }
                        }
                        button {
                            class: "popup-item",
                            role: "menuitem",
                            onclick: move |_| {
                                popup.set(false);
                                focus_chat_control("chat-tools-toggle");
                                document::eval("document.getElementById('chat-import-file')?.click();");
                            },
                            icons::build_icon { name: "upload" }
                            {tr("Импортировать чат")}
                        }
                    }
                    div {
                        class: "chat-menu-group",
                        role: "group",
                        "aria-label": tr("Инструменты"),
                        span { class: "chat-menu-heading", "aria-hidden": "true", {tr("Инструменты")} }
                        for (icon, label, screen) in [
                            ("draw", "Canvas", Screen::Canvas),
                            ("text_snippet", "Шаблоны запросов", Screen::Templates),
                        ] {
                            button {
                                class: "popup-item",
                                role: "menuitem",
                                onclick: move |_| {
                                    popup.set(false);
                                    state::navigate(state, screen);
                                },
                                icons::build_icon { name: icon }
                                {tr(label)}
                            }
                        }
                        if let Some(timers) = timers {
                            button {
                                class:"popup-item", role:"menuitem", disabled:active.is_none(),
                                onclick:move |_| {
                                    popup.set(false);
                                    timers.open(active,state.peek().draft.text.clone());
                                },
                                icons::build_icon {name:"timer"}
                                {tr("Таймер ИИ")}
                            }
                        }
                        {pet_menu}
                    }
                    if active.is_some() {
                        div {
                            class: "chat-menu-group",
                            role: "presentation",
                            button {
                                class: "popup-item chat-menu-delete",
                                role: "menuitem",
                                disabled: busy,
                                onclick: move |_| {
                                    popup.set(false);
                                    deleting.set(true);
                                },
                                icons::build_icon { name: "delete_outline" }
                                {tr("Удалить чат")}
                            }
                        }
                    }
                }
            }
            composer::pc_panel::DevicePanel {}
        }
        if *searching.read() {
            div {
                id: "chat-message-search",
                class: "message-search",
                onkeydown: move |event| {
                    if event.key() == Key::Escape {
                        event.stop_propagation();
                        query.set(String::new());
                        searching.set(false);
                        bookmarks_only.set(false);
                        focus_chat_control("chat-search-toggle");
                    }
                },
                label {
                    class: "outlined-search",
                    icons::build_icon {
                        name: "search",
                    }
                    input {
                        id: "chat-search-input",
                        "aria-label": tr("Поиск по сообщениям"),
                        placeholder: if *bookmarks_only.read() { tr("Поиск в закладках") } else { tr("Поиск в чате") },
                        value: "{query}",
                        onmounted: move |event| async move {
                            let _ = event.data().set_focus(true).await;
                        },
                        oninput: move |e| query.set(e.value()),
                    }
                }
                button {
                    class: "plain-icon",
                    title: tr("Закрыть поиск"),
                    "aria-label": tr("Закрыть поиск"),
                    onclick: move |_| {
                        query.set(String::new());
                        searching.set(false);
                        bookmarks_only.set(false);
                        focus_chat_control("chat-search-toggle");
                    },
                    icons::build_icon {
                        name: "close",
                    }
                }
            }
        }
        input {
            id: "chat-import-file",
            r#type: "file",
            accept: ".md,.markdown,.txt",
            style: "display:none",
            onchange: move |event: Event<FormData>| {
                let files = event.files();
                let Some(file) = files.into_iter().next() else {
                    return;
                };
                spawn(async move {
                    let result = async {
                        let name = file.name();
                        let bytes = file
                            .read_bytes()
                            .await
                            .map_err(|error| anyhow::anyhow!("{error}"))?;
                        state::import_chat(state, name, bytes.to_vec()).await
                    }
                    .await;
                    state::report(state, result);
                });
            },
        }
        div {
            class: "chat-body",
            if *searching.read() && filtered.is_empty() && !busy {
                div {
                    class: "empty search-empty",
                    role: "status",
                    icons::build_icon {
                        name: "search",
                    }
                    h2 {
                        if *bookmarks_only.read() && needle.is_empty() {
                            {tr("Закладок пока нет")}
                        } else {
                            {tr("Ничего не найдено")}
                        }
                    }
                    p {
                        if *bookmarks_only.read() {
                            {tr("Добавьте сообщение в закладки через его меню.")}
                        } else {
                            {tr("Попробуйте другой запрос.")}
                        }
                    }
                }
            } else if messages.is_empty() && !busy && transcript.is_none() {
                Welcome {}
            } else {
                section {
                    class: "messages",
                    id: "chat-messages",
                    tabindex: -1,
                    "aria-label": tr("Сообщения"),
                    onscroll: move |event| {
                        // Bottom is zero in the column-reverse feed.
                        let above_bottom = event.data().scroll_top() < -48.0;
                        if *scrolled_up.peek() != above_bottom { scrolled_up.set(above_bottom); }
                    },
                    if let Some(text) = transcript {
                        div { class:"message-turn",
                            div { class:"message user", role:"status",
                                div { class:"message-bubble live-transcript", "{text}" }
                            }
                        }
                    }
                    if busy && active_request.is_none() && has_stream_text {
                        crate::app::shared::components::reply_activity::build_reply_activity {
                            request: None,
                        }
                    }
                    for item in visible {
                        div {
                            key: "{item.id}",
                            id: "chat-message-{item.id}",
                            class: "message-turn",
                            message::build_message {
                                message: (*item).clone(),
                                partial: incomplete.get(&item.id).copied(),
                                retry_request: reply_requests.get(&item.id).copied(),
                                timing_steps: reply_requests.get(&item.id)
                                    .filter(|request| replies.get(request) == Some(&item.id))
                                    .and_then(actions_for)
                                    .map(|steps| crate::app::tasks::action_card::timing_steps(steps))
                                    .unwrap_or_default(),
                            }
                            if let Some(status) = statuses.get(&item.id) {
                                if *status != RequestStatus::Completed && !(*status == RequestStatus::Running && active_request == Some(item.id)) {
                                    small { class: "chat-request-status", role: "status", {status.label()} }
                                } else if clarifications.contains(&item.id) {
                                    small { class: "chat-request-status", {tr("Уточнение обработано")} }
                                }
                            }
                             if follow_up == Some(item.id) {
                                 small { class: "chat-request-status", role: "status", {tr("Готовятся дополнительные реплики…")} }
                             }
                             if actions_for(&item.id).is_some_and(|actions| !actions.is_empty()) || active_request == Some(item.id) {
                                crate::app::tasks::action_card::build_action_cards {
                                    request_id: item.id,
                                    actions: actions_for(&item.id).cloned().unwrap_or_default(),
                                    active: active_request == Some(item.id),
                                }
                            }
                            if statuses.get(&item.id).is_some_and(|status| matches!(status, RequestStatus::Failed | RequestStatus::Interrupted))
                                && !replies.contains_key(&item.id)
                            {
                                message::RecoveryActions { request: item.id }
                            }
                            if stream_after == Some(item.id) {
                                crate::app::shared::components::reply_activity::build_reply_activity {
                                    key: "{active_request:?}",
                                    request: active.zip(active_request),
                                }
                            }
                        }
                    }
                    if hidden_older > 0 {
                        div { class: "message-turn",
                            button {
                                class: "button",
                                onclick: move |_| {
                                    let current = *visible_limit.peek();
                                    visible_limit.set(current + 40);
                                },
                                {format!("Показать более ранние ({hidden_older})")}
                            }
                        }
                    }
                }
                if *scrolled_up.read() {
                    button {
                        class: "chat-scroll-down button",
                        title: tr("К последним сообщениям"),
                        onclick: move |_| {
                            document::eval(r#"
                                const list = document.getElementById('chat-messages');
                                list?.focus({preventScroll:true});
                                list?.scrollTo({top:0, behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'instant' : 'smooth'});
                            "#);
                        },
                        icons::build_icon { name: "arrow_downward" }
                        {tr("Вниз")}
                    }
                }
            }
        }
        SelectionQuoteButton {}
        ApprovalCard {}
        QuestionCard {}
        composer::prompt::build_prompt {
        }
        if *deleting.read() {
            div {
                class: "modal-backdrop confirmation-backdrop",
                section {
                    class: "confirmation",
                    role: "alertdialog",
                    "aria-label": tr("Удалить чат?"),
                    "aria-modal": "true",
                    tabindex: -1,
                    onmounted: move |_| {
                        document::eval(include_str!("../shared/dialog_focus.js"));
                    },
                    onkeydown: move |event| {
                        if event.key() == Key::Escape {
                            event.stop_propagation();
                            deleting.set(false);
                            focus_chat_control("chat-tools-toggle");
                        }
                    },
                    h2 {
                        {tr("Удалить чат?")}
                    }
                    p {
                        {tr("Чат и его сообщения будут удалены. Остальные чаты сохранятся.")}
                    }
                    div {
                        class: "row dialog-actions",
                        button {
                            class: "button",
                            onclick: move |_| {
                                deleting.set(false);
                                focus_chat_control("chat-tools-toggle");
                            },
                            {tr("Отмена")}
                        }
                        button {
                            class: "button danger",
                            onclick: move |_| {
                                spawn(async move {
                                    if let Some(id) = active {
                                        let result = state::delete_chat(state, id).await;
                                        state::report(state, result);
                                    }
                                    deleting.set(false);
                                });
                            },
                            {tr("Удалить")}
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn QuestionCard() -> Element {
    let app = use_context::<Signal<AppState>>();
    let mut other_open = use_signal(|| false);
    let mut other_text = use_signal(String::new);
    let pending = use_memo(move || {
        let value = app.read();
        let q = value.question.as_ref()?;
        Some((q.question.clone(), q.options.clone()))
    });
    let Some((question, options)) = pending() else {
        return rsx! {};
    };
    let send_other = move |_| {
        let text = other_text.peek().trim().to_owned();
        if !text.is_empty() {
            other_open.set(false);
            other_text.set(String::new());
            state::answer_question(app, Some(text));
        }
    };
    rsx! {
        section {
            class: "chat-approval chat-question",
            "aria-labelledby": "chat-question-title",
            div { class: "chat-approval-heading", role: "status",
                icons::build_icon { name: "chat_bubble_outline" }
                h2 { id: "chat-question-title", "{question}" }
            }
            div { class: "row chat-approval-buttons",
                for option in options {
                    button {
                        key: "{option}",
                        class: "button",
                        onclick: {
                            let choice = option.clone();
                            move |_| {
                                other_open.set(false);
                                other_text.set(String::new());
                                state::answer_question(app, Some(choice.clone()));
                            }
                        },
                        "{option}"
                    }
                }
                button {
                    class: if other_open() { "button primary" } else { "button" },
                    onclick: move |_| other_open.toggle(),
                    {tr("Другое")}
                }
                button {
                    class: "button danger",
                    onclick: move |_| {
                        other_open.set(false);
                        other_text.set(String::new());
                        state::answer_question(app, None);
                    },
                    {tr("Отмена")}
                }
            }
            if other_open() {
                div { class: "row chat-question-other",
                    input {
                        class: "field",
                        r#type: "text",
                        placeholder: tr("Напиши свой вариант…"),
                        value: "{other_text}",
                        oninput: move |event| other_text.set(event.value()),
                    }
                    button {
                        class: "button primary",
                        disabled: other_text.read().trim().is_empty(),
                        onclick: send_other,
                        {tr("Отправить")}
                    }
                }
            }
        }
    }
}

#[component]
fn ApprovalCard() -> Element {
    let app = use_context::<Signal<AppState>>();
    let approval = use_memo(move || {
        let value = app.read();
        let approval = value.approval.as_ref()?;
        Some((
            approval.title.clone(),
            approval.details.clone(),
            approval.comparison.clone(),
        ))
    });
    let Some((title, details, comparison)) = approval()
    else {
        return rsx! {};
    };
    rsx! {
        section {
            class: "chat-approval",
            "aria-labelledby": "chat-approval-title",
            onkeydown: move |event| {
                if event.key() == Key::Escape {
                    event.stop_propagation();
                    state::answer_action(app, false);
                }
            },
            div { class: "chat-approval-heading", role: "status",
                icons::build_icon { name: "verified_user" }
                h2 { id: "chat-approval-title", "{title}" }
            }
            if let Some(change)=comparison {
                div {class:"approval-review",
                    pre {class:"approval-details", "{details}"}
                    super::messages::code_block::Diff {before:change.0.clone(),after:change.1.clone()}
                }
            } else {
                pre { class: "approval-details", "{details}" }
            }
            div { class: "row chat-approval-buttons",
                button { class: "button danger", onclick: move |_| {
                    state::cancel(app);
                    state::answer_action(app, false);
                }, {tr("Остановить задачу")} }
                button { class: "button", onclick: move |_| state::answer_action(app, false), {tr("Отклонить")} }
                button { class: "button primary", onclick: move |_| state::answer_action(app, true), {tr("Разрешить действие")} }
            }
        }
    }
}

#[derive(Clone, PartialEq)]
struct SelectionQuote {
    id: i64,
    text: String,
    left: f64,
    top: f64,
}

fn format_quote_block(text: &str) -> String {
    text.lines()
        .map(|line| {
            if line.trim().is_empty() {
                ">".to_owned()
            } else {
                format!("> {}", line.trim_end())
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[component]
fn SelectionQuoteButton() -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut quote = use_signal(|| None::<SelectionQuote>);

    use_effect(move || {
        let mut eval = document::eval(
            r#"
            window.__xopilotSelectionQuoteSend = (payload) => dioxus.send(payload);
            if (!window.__xopilotSelectionQuoteInit) {
                window.__xopilotSelectionQuoteInit = true;
                let timer = null;
                const clear = () => {
                    window.__xopilotSelectionQuoteSend?.(null);
                };
                const readSelection = () => {
                    const sel = window.getSelection();
                    if (!sel || sel.isCollapsed || sel.rangeCount === 0) {
                        clear();
                        return;
                    }
                    const range = sel.getRangeAt(0);
                    const anchorNode = sel.anchorNode;
                    const el = anchorNode?.nodeType === 1 ? anchorNode : anchorNode?.parentElement;
                    if (!el || el.closest('input, textarea, [contenteditable="true"], #selection-quote-btn')) {
                        clear();
                        return;
                    }
                    const bubble = el.closest('.message-bubble');
                    const wrapper = bubble?.closest('[id^="chat-message-"]');
                    if (!bubble || !wrapper || !wrapper.contains(range.commonAncestorContainer)) {
                        clear();
                        return;
                    }
                    const id = Number(wrapper.id.slice('chat-message-'.length));
                    if (!Number.isSafeInteger(id)) {
                        clear();
                        return;
                    }
                    const text = sel.toString().replace(/\r\n/g, '\n').trim().slice(0, 2000);
                    if (!text) {
                        clear();
                        return;
                    }
                    const rect = range.getBoundingClientRect();
                    if (rect.width === 0 && rect.height === 0) {
                        clear();
                        return;
                    }
                    const btnWidth = 132;
                    const left = Math.max(12, Math.min(window.innerWidth - btnWidth - 12, rect.left + rect.width / 2 - btnWidth / 2));
                    const top = rect.top > 52 ? rect.top - 42 : Math.min(window.innerHeight - 108, rect.bottom + 8);
                    window.__xopilotSelectionQuoteSend?.({ id, text, left, top });
                };
                const schedule = () => {
                    clearTimeout(timer);
                    timer = setTimeout(readSelection, 60);
                };
                document.addEventListener('selectionchange', schedule);
                document.addEventListener('pointerup', schedule);
                document.addEventListener('keyup', schedule);
                window.addEventListener('resize', schedule);
                document.addEventListener('scroll', schedule, true);
            }
            "#,
        );
        spawn(async move {
            while let Ok(value) =
                eval.recv::<serde_json::Value>().await
            {
                if value.is_null() {
                    quote.set(None);
                    continue;
                }
                let id = value["id"].as_i64();
                let text = value["text"]
                    .as_str()
                    .map(str::to_owned);
                let left = value["left"].as_f64();
                let top = value["top"].as_f64();
                if let (
                    Some(id),
                    Some(text),
                    Some(left),
                    Some(top),
                ) = (id, text, left, top)
                    && !text.trim().is_empty()
                {
                    quote.set(Some(SelectionQuote {
                        id,
                        text,
                        left,
                        top,
                    }));
                }
            }
        });
    });

    let Some(current) = quote.read().clone() else {
        return rsx! {};
    };
    rsx! {
        button {
            id: "selection-quote-btn",
            r#type: "button",
            class: "selection-quote-btn",
            style: "left: {current.left:.1}px; top: {current.top:.1}px;",
            "aria-label": tr("Цитировать выделенный текст"),
            onmousedown: move |event| event.prevent_default(),
            onclick: move |_| {
                let block = format_quote_block(&current.text);
                let mut app = state.write();
                app.draft.reply_to = Some(current.id);
                let existing = app.draft.text.trim_start();
                if existing.is_empty() {
                    app.draft.text = format!("{block}\n\n");
                } else if !existing.starts_with(&block) {
                    app.draft.text = format!("{block}\n\n{existing}");
                }
                drop(app);
                quote.set(None);
                document::eval(
                    r#"
                    window.getSelection()?.removeAllRanges();
                    const el = document.getElementById('chat-prompt');
                    if (el) {
                        el.focus({ preventScroll: true });
                        const len = el.value.length;
                        el.setSelectionRange?.(len, len);
                    }
                    "#,
                );
            },
            icons::build_icon { name: "format_quote" }
            {tr("Цитировать")}
        }
    }
}
