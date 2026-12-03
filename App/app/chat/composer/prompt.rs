// Файл: App/app/chat/composer/prompt.rs
// Описание: Две строки: поле ввода и компактные инструменты.
use super::buttons::{add_material, send};
use crate::app::{
    shared::icons,
    state::{self, AppState, Screen},
};
use dioxus::prelude::*;

/// Сохраняет набираемый текст и собирает компактные инструменты чата.
#[component]
pub fn build_prompt() -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let draft = state.read().draft.clone();
    let model = state.read().model.clone();
    let local = state.read().model_local;
    let busy = state.read().busy;
    let has_prompt =
        !draft.text.is_empty() || !draft.files.is_empty();
    rsx! {
        div {
            class: "composer-area",
            if state.read().screen == Screen::Chat {
                crate::app::shared::activity_dock::build_activity_dock {}
            }
            div {
                class: "composer",
                if let Some(id) = draft.reply_to {
                    div {
                        class: "reply-draft",
                        small {
                            class: "reply-preview",
                            "Ответ · {super::super::messages::message::reply_preview(&state.read().messages, id)}"
                        }
                        button {
                            class: "message-action",
                            "aria-label": "Убрать ответ",
                            onclick: move |_| state.write().draft.reply_to = None,
                            icons::build_icon { name: "close" }
                        }
                    }
                }
                if !draft.files.is_empty() {
                    div {
                        class: "files",
                        for (index, (name, _)) in draft.files.into_iter().enumerate() {
                            button {
                                class: "attachment",
                                title: "Убрать вложение",
                                onclick: move |_| {
                                    state.write().draft.files.remove(index);
                                },
                                icons::build_icon {
                                    name: "description",
                                }
                                "{name}"
                                icons::build_icon {
                                    name: "close",
                                }
                            }
                        }
                    }
                }
                textarea {
                    id: "chat-prompt",
                    rows: 1,
                    placeholder: "Напишите сообщение…",
                    "aria-label": "Сообщение",
                    value: "{draft.text}",
                    oninput: move |event| {
                        state.write().draft.text = event.value();
                        document::eval(
                            "const field=document.getElementById('chat-prompt'); if(field){field.style.height='auto';field.style.height=Math.max(52,Math.min(field.scrollHeight,138))+'px';}",
                        );
                    },
                    onkeydown: move |event| {
                        if event.key() == Key::Enter && !event.modifiers().shift()
                            && !event.is_composing()
                        {
                            event.prevent_default();
                            spawn(async move {
                                let result = state::send(state).await;
                                state::report(state, result);
                            });
                        }
                    },
                }
                div {
                    class: "composer-tools",
                    if cfg!(target_os = "android") {
                        add_material::build_android_material_button {
                        }
                    } else {
                        add_material::build_add_material_button {
                        }
                    }
                    button {
                        class: "model-button tone-ai",
                        title: "Выбор модели",
                        "aria-label": "Выбор модели",
                        onclick: move |_| state::navigate(state, Screen::Model),
                        span {
                            class: "model-robot",
                            icons::build_icon {
                                name: "auto_awesome",
                            }
                        }
                        span {
                            class: "model-name",
                            if model.is_empty() {
                                span {
                                    class: "desktop-model-label",
                                    "Модель не выбрана"
                                }
                                span {
                                    class: "mobile-model-label",
                                    "Модель"
                                }
                            } else if local {
                                "{model}"
                            } else {
                                "API · {model}"
                            }
                        }
                        icons::build_icon {
                            name: "expand_more",
                        }
                    }
                    super::agent_controls::build_agent_controls {
                    }
                    span {
                        class: "spacer",
                    }
                    super::voice::build_voice_button {}
                    super::live::build_live_button {}
                    if has_prompt || busy {
                        send::build_send_button {
                        }

                    }
                }
            }

        }
    }
}
