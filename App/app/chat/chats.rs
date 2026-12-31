// Файл: App/app/chat/chats.rs
// Описание: Диалог списка чатов с поиском, переименованием и удалением.
use crate::app::i18n::tr;
use crate::app::{
    shared::icons,
    state::{self, AppState},
};
use dioxus::prelude::*;

#[component]
pub(in crate::app) fn ChatActivity(
    busy: bool,
    unread: bool,
) -> Element {
    rsx! {
        if busy || unread {
            span { class: "chat-list-activity",
                if busy { span { class: "chat-status-badge", {tr("В работе")} } }
                if unread { span { class: "chat-status-badge unread", {tr("Новый ответ")} } }
            }
        }
    }
}

/// Показывает историю с поиском и действиями над разговорами.
#[component]
pub fn build_chats_dialog() -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut query = use_signal(String::new);
    let mut deleting = use_signal(|| None::<i64>);

    let value = state.read();
    let items = value
        .chats
        .iter()
        .map(|chat| {
            (
                chat.clone(),
                value.is_chat_busy(chat.id),
                value.unread_chats.contains(&chat.id),
            )
        })
        .collect::<Vec<_>>();
    let active = value.active;
    let changing_chat = value.changing_chat;
    drop(value);
    let needle = query.read().to_lowercase();
    rsx! {
        div {
            class: "dialog-toolbar",
            label {
                class: "outlined-search",
                icons::build_icon {
                    name: "search",
                }
                input {
                    id: "all-chats-search",
                    "data-dialog-focus": cfg!(not(target_os = "android")).then_some(""),
                    placeholder: tr("Поиск по чатам"),
                    "aria-keyshortcuts": "Control+K",
                    "aria-label": tr("Поиск по чатам"),
                    value: "{query}",
                    oninput: move |e| query.set(e.value()),
                }
            }
            button {
                class: "button",
                disabled: changing_chat,
                onclick: move |_| {
                    spawn(async move {
                        let result = state::new_chat(state).await;
                        state::report(state, result);
                    });
                },
                icons::build_icon {
                    name: "add",
                }
                {tr("Новый чат")}
            }
        }
        div {
            class: "chat-list",
            for (item, busy, unread) in items.into_iter().filter(|(item, _, _)| item.title.to_lowercase().contains(&needle)) {
                div {
                    class: if active == Some(item.id) { "chat-list-row active" } else { "chat-list-row" },
                    key: "{item.id}",
                    button {
                        class: "chat-list-link",
                        disabled: changing_chat,
                        onclick: move |_| {
                            spawn(async move {
                                let result = state::switch_chat(state, item.id).await;
                                state::report(state, result);
                            });
                        },
                        span {
                            class: "chat-avatar",
                            icons::build_icon {
                                name: "chat_bubble_outline",
                            }
                        }
                        span {
                            class: "catalog-copy",
                            strong {
                                {crate::app::i18n::chat_title(&item.title)}
                            }
                            small {
                                {crate::app::i18n::chat_subtitle(item.workspace_name.as_deref(), item.count)}
                            }
                            ChatActivity { busy, unread }
                        }
                    }
                    button {
                        class: "plain-icon",
                        title: tr("Редактировать чат"),
                        "aria-haspopup": "dialog",
                        disabled: changing_chat,
                        onclick: move |_| state.write().chat_edit = Some(item.id),
                        icons::build_icon {
                            name: "edit",
                        }
                    }
                    button {
                        class: "plain-icon danger",
                        title: tr("Удалить чат"),
                        disabled: changing_chat || busy,
                        onclick: move |_| deleting.set(Some(item.id)),
                        icons::build_icon {
                            name: "delete_outline",
                        }
                    }
                }
            }
        }

        if let Some(id) = *deleting.read() {
            section {
                class: "section",
                role: "alert",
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
                        onclick: move |_| deleting.set(None),
                        {tr("Отмена")}
                    }
                    button {
                        class: "button danger",
                        onclick: move |_| {
                            spawn(async move {
                                let result = state::delete_chat(state, id).await;
                                deleting.set(None);
                                state::report(state, result);
                            });
                        },
                        {tr("Удалить")}
                    }
                }
            }
        }
    }
}
