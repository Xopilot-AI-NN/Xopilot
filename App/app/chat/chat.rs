// Файл: App/app/chat/chat.rs
// Описание: Заголовок, лента и ввод собраны в общем окне.
use super::{composer, messages::message};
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

/// Собирает заголовок, сообщения, карточки действий и строку ввода.
#[component]
pub fn build_chat() -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut query = use_signal(String::new);
    let mut searching = use_signal(|| false);
    let mut bookmarks_only = use_signal(|| false);
    let mut popup = use_signal(|| false);
    let mut deleting = use_signal(|| false);
    let value = state.read();
    let messages = value.messages.clone();
    let bookmarks = value.bookmarks.clone();
    let actions = value.action_history.clone();
    let statuses = value.requests.statuses.clone();
    let incomplete = value
        .requests
        .replies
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
            let reply =
                value.requests.replies.get(&message.id)?;
            (!replies_seen.insert(*reply))
                .then_some(message.id)
        })
        .collect::<std::collections::HashSet<_>>();
    let active_request = value.active_request;
    let follow_up = value
        .follow_up
        .as_ref()
        .filter(|(_, token)| !token.is_cancelled())
        .map(|(id, _)| *id);
    let stream_after = messages
        .iter()
        .rev()
        .find(|message| {
            statuses.get(&message.id)
                == Some(&RequestStatus::Applying)
        })
        .map(|message| message.id)
        .or(active_request);

    let active = value.active;
    let title = value
        .chats
        .iter()
        .find(|c| Some(c.id) == active)
        .map(|c| c.title.clone())
        .unwrap_or_else(|| "Новый чат".into());
    let workspace = if value.workspace_name.is_empty() {
        "Все чаты".to_owned()
    } else {
        value.workspace_name.clone()
    };
    let streaming = value.streaming.clone();
    let reply_jump = value.reply_jump;
    let busy = value.busy;
    drop(value);
    use_effect(use_reactive((&active,), move |_| {
        // Фильтр предыдущего чата не должен скрывать сообщения нового.
        query.set(String::new());
        searching.set(false);
        bookmarks_only.set(false);
        popup.set(false);
        deleting.set(false);
    }));
    use_effect(use_reactive(
        (&reply_jump,),
        move |(target,)| {
            if let Some(id) = target {
                query.set(String::new());
                searching.set(false);
                bookmarks_only.set(false);
                state.write().reply_jump = None;
                document::eval(&format!(
                    "requestAnimationFrame(() => requestAnimationFrame(() => document.getElementById('chat-message-{id}')?.scrollIntoView({{block:'center'}})));"
                ));
            }
        },
    ));
    let needle = query.read().to_lowercase();
    let filtered: Vec<_> = messages
        .iter()
        .rev()
        .filter(|m| {
            m.content.to_lowercase().contains(&needle)
                && (!*bookmarks_only.read()
                    || bookmarks.contains(&m.id))
        })
        .cloned()
        .collect();
    #[cfg(all(
        feature = "desktop",
        not(target_os = "android")
    ))]
    let pet_menu = rsx! {
        crate::app::main::pet::build_pet_menu {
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
                    label: "Открыть меню",
                    size: 44,
                    onclick: move |_| state.write().sidebar = true,
                }
            }
            div {
                class: "header-title",
                strong {
                    "{title}"
                }
                small {
                    "{workspace}"
                }
            }
            composer::metrics::ChatMetrics {}
            div {
                class: "chat-header-actions",
                button {
                    id: "chat-search-toggle",
                    class: "plain-icon chat-header-action",
                    title: "Поиск в чате",
                    "aria-label": "Поиск в чате",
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
                    title: "Действия чата",
                    "aria-label": "Действия чата",
                    "aria-haspopup": "menu",
                    "aria-expanded": *popup.read(),
                    "aria-controls": popup.read().then_some("chat-tools-menu"),
                    onclick: move |_| {
                        let open = *popup.peek();
                        popup.set(!open);
                    },
                    icons::build_icon { name: "more_horiz" }
                    span { class: "chat-tools-label", "Действия" }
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
                        "Новый чат"
                    }
                    div {
                        class: "chat-menu-group",
                        role: "group",
                        "aria-label": "В этом чате",
                        span { class: "chat-menu-heading", "aria-hidden": "true", "В этом чате" }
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
                            "Закладки"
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
                                "К последним сообщениям"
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
                                "Экспортировать чат"
                            }
                        }
                    }
                    div {
                        class: "chat-menu-group",
                        role: "group",
                        "aria-label": "Инструменты",
                        span { class: "chat-menu-heading", "aria-hidden": "true", "Инструменты" }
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
                                "{label}"
                            }
                        }
                        if cfg!(all(target_os = "linux", feature = "desktop")) {
                            button {
                                class: "popup-item",
                                role: "menuitem",
                                "aria-haspopup": "dialog",
                                disabled: active.is_none(),
                                onclick: move |_| {
                                    popup.set(false);
                                    state.write().pc_panel_chat = active;
                                },
                                icons::build_icon { name: "folder_open" }
                                "Управление ПК"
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
                                "Удалить чат"
                            }
                        }
                    }
                }
            }
            composer::pc_panel::PcPanel {}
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
                        "aria-label": "Поиск по сообщениям",
                        placeholder: if *bookmarks_only.read() { "Поиск в закладках" } else { "Поиск в чате" },
                        value: "{query}",
                        onmounted: move |event| async move {
                            let _ = event.data().set_focus(true).await;
                        },
                        oninput: move |e| query.set(e.value()),
                    }
                }
                button {
                    class: "plain-icon",
                    title: "Закрыть поиск",
                    "aria-label": "Закрыть поиск",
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
                            "Закладок пока нет"
                        } else {
                            "Ничего не найдено"
                        }
                    }
                    p {
                        if *bookmarks_only.read() {
                            "Добавьте сообщение в закладки через его меню."
                        } else {
                            "Попробуйте другой запрос."
                        }
                    }
                }
            } else if messages.is_empty() && !busy {
                div {
                    class: "empty",
                    icons::build_icon {
                        name: "auto_awesome",
                    }
                    h1 {
                        "С чего начнём?"
                    }
                    p {
                        "Напишите вопрос, прикрепите файл или начните голосовой разговор."
                    }
                }
            } else {
                section {
                    class: "messages",
                    id: "chat-messages",
                    "aria-label": "Сообщения",
                    if busy && active_request.is_none() && !streaming.is_empty() {
                        crate::app::shared::components::reply_activity::build_reply_activity {
                            text: streaming.clone(),
                        }
                    }
                    for item in filtered {
                        div {
                            key: "{item.id}",
                            id: "chat-message-{item.id}",
                            class: "message-turn",
                            message::build_message {
                                message: item.clone(),
                                partial: incomplete.get(&item.id).copied(),
                            }
                            if let Some(status) = statuses.get(&item.id) {
                                if *status != RequestStatus::Completed {
                                    small { class: "chat-request-status", role: "status", {status.label()} }
                                } else if clarifications.contains(&item.id) {
                                    small { class: "chat-request-status", "Уточнение обработано" }
                                }
                            }
                             if follow_up == Some(item.id) {
                                 small { class: "chat-request-status", role: "status", "Готовятся дополнительные реплики…" }
                             }
                             if actions.get(&item.id).is_some_and(|actions| !actions.is_empty()) || active_request == Some(item.id) {
                                crate::app::tasks::action_card::build_action_cards {
                                    actions: actions.get(&item.id).cloned().unwrap_or_default(),
                                     active: active_request == Some(item.id),
                                }
                            }
                            if stream_after == Some(item.id) && !streaming.is_empty() {
                                crate::app::shared::components::reply_activity::build_reply_activity {
                                    text: streaming.clone(),
                                }
                            }
                        }
                    }
                }
            }
        }
        composer::prompt::build_prompt {
        }
        if *deleting.read() {
            div {
                class: "modal-backdrop confirmation-backdrop",
                section {
                    class: "confirmation",
                    role: "alertdialog",
                    "aria-label": "Удалить чат?",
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
                        "Удалить чат?"
                    }
                    p {
                        "Чат и его сообщения будут удалены. Остальные чаты сохранятся."
                    }
                    div {
                        class: "row dialog-actions",
                        button {
                            class: "button",
                            onclick: move |_| {
                                deleting.set(false);
                                focus_chat_control("chat-tools-toggle");
                            },
                            "Отмена"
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
                            "Удалить"
                        }
                    }
                }
            }
        }
    }
}
