// Файл: App/app/chat/composer/prompt.rs
// Описание: Две строки: поле ввода и компактные инструменты.
use super::buttons::{add_material, send};
use crate::app::{
    shared::icons,
    state::{self, AppState, Screen},
};
use dioxus::prelude::*;

#[path = "image_prompt.rs"]
mod image_prompt;

#[path = "metrics.rs"]
mod metrics;
#[path = "pc_panel.rs"]
mod pc_panel;

/// Сохраняет набираемый текст и собирает компактные инструменты чата.
#[component]
pub fn build_prompt() -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let draft = state.read().draft.clone();

    let busy = state.read().busy;
    let live_active = state.read().live_active;
    let image_model = image_prompt::model(&state.read());
    let images = image_model.is_some();
    let has_prompt = !draft.text.trim().is_empty()
        || !draft.files.is_empty();
    rsx! {
        div {
            class: "composer-area",
            if state.read().screen == Screen::Chat {
                crate::app::shared::activity_dock::build_activity_dock {}
            }
            pc_panel::PcPanel {}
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
                    placeholder: if images { "Опишите изображение…" } else { "Напишите сообщение…" },
                    "aria-label": if images { "Описание изображения" } else { "Сообщение" },
                    value: "{draft.text}",
                    oninput: move |event| {
                        state.write().draft.text = event.value();
                        document::eval(
                            "const field=document.getElementById('chat-prompt'); if(field){field.style.height='auto';field.style.height=Math.max(52,Math.min(field.scrollHeight,138))+'px';}",
                        );
                    },
                    onkeydown: move |event| {
                        if !images && event.key() == Key::Enter && !event.modifiers().shift()
                            && !event.is_composing()
                        {
                            event.prevent_default();
                            dioxus::core::spawn_forever(async move {
                                let result = state::send(state).await;
                                state::report(state, result);
                            });
                        }
                    },
                }
                if images {
                    small { class: "notice",
                        if !state.read().draft.files.is_empty() || state.read().draft.reply_to.is_some() {
                            "Чтобы создать изображение, уберите вложения и привязку к ответу."
                        } else {
                            "OpenAI Images · только описание, без истории и вложений."
                        }
                    }
                } else {
                    metrics::ComposerMetrics {}
                }
                div {
                    class: "composer-tools",
                    if !images && cfg!(target_os = "android") {
                        add_material::build_android_material_button {
                        }
                    } else if !images {
                        add_material::build_add_material_button {
                        }
                    }
                    super::model_picker::build_model_picker {}
                    if !images {
                        super::agent_controls::build_agent_controls {}
                    }
                    span {
                        class: "spacer",
                    }
                    if images {
                        image_prompt::ImageControls { model: image_model }
                    } else {
                        super::voice::build_voice_button {}
                        if live_active || (!has_prompt && !busy) {
                            super::live::LiveButton { visible: !has_prompt && !busy }
                        }
                        if has_prompt || busy {
                            send::build_send_button { has_draft: has_prompt }
                        }
                        if !busy && !state.read().message_queue.is_empty() {
                            button {
                                class: "button",
                                disabled: live_active || state.read().uploading || state.read().changing_chat,
                                onclick: move |_| {
                                    dioxus::core::spawn_forever(async move {
                                        let result = state::send_pending(state).await;
                                        state::report(state, result.map(|_| ()));
                                    });
                                },
                                "Продолжить очередь"
                            }
                        }
                    }
                }
            }

        }
    }
}
