// Файл: App/app/chat/composer/prompt.rs
// Описание: Две строки: поле ввода и компактные инструменты.
use super::{
    buttons::{add_material, send},
    image_prompt, mentions,
};
use crate::app::i18n::tr;
use crate::app::{
    shared::icons,
    state::{self, AppState, Screen},
};
use crate::services::{attachments, runtime};
use dioxus::prelude::*;
use std::path::{Path, PathBuf};

fn attachment_ext(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_uppercase())
        .filter(|ext| !ext.is_empty() && ext.len() <= 6)
        .unwrap_or_else(|| "FILE".into())
}

fn attachment_icon(name: &str) -> &'static str {
    let ext = Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "xls" | "xlsx" | "csv" | "ods" => "table_chart",
        "mp3" | "wav" | "ogg" | "oga" | "opus" | "flac"
        | "m4a" | "aac" => "graphic_eq",
        "mp4" | "m4v" | "mov" | "avi" | "mkv" | "webm" => {
            "play_arrow"
        }
        "rs" | "py" | "js" | "ts" | "jsx" | "tsx"
        | "json" | "toml" | "yaml" | "yml" | "html"
        | "css" | "c" | "cpp" | "h" | "java" | "kt"
        | "go" | "sh" | "xml" | "sql" | "rhai" => "code",
        "zip" | "tar" | "gz" | "7z" | "rar" => {
            "folder_open"
        }
        "txt" | "md" | "log" => "text_snippet",
        _ => "description",
    }
}

#[component]
fn DraftAttachment(
    index: usize,
    name: String,
    path: String,
) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let is_image = attachments::is_image_name(&name);
    let thumb_path = path.clone();
    let thumbnail = use_resource(move || {
        let thumb_path = thumb_path.clone();
        async move {
            if !is_image {
                return None;
            }
            runtime::blocking(move || {
                attachments::thumbnail_data_url(
                    &PathBuf::from(thumb_path),
                )
            })
            .await
            .ok()
        }
    });
    let ext = attachment_ext(&name);
    let icon = attachment_icon(&name);
    let remove = move |_| {
        let mut app = state.write();
        if index < app.draft.files.len() {
            app.draft.files.remove(index);
        }
    };

    if is_image {
        let thumb_url = thumbnail.read().clone().flatten();
        rsx! {
            div {
                class: "attachment-card is-image",
                title: "{name}",
                if let Some(url) = thumb_url {
                    img {
                        class: "attachment-thumb-img",
                        src: "{url}",
                        alt: "{name}",
                    }
                } else {
                    span {
                        class: "attachment-thumb-fallback",
                        icons::build_icon { name: "photo_camera" }
                    }
                }
                button {
                    class: "attachment-remove",
                    r#type: "button",
                    title: tr("Убрать вложение"),
                    "aria-label": tr("Убрать вложение"),
                    onclick: remove,
                    icons::build_icon { name: "close" }
                }
            }
        }
    } else {
        rsx! {
            div {
                class: "attachment-card is-file",
                title: "{name}",
                span {
                    class: "attachment-icon-box",
                    icons::build_icon { name: icon }
                }
                span {
                    class: "attachment-meta",
                    span {
                        class: "attachment-name",
                        "{name}"
                    }
                    small {
                        class: "attachment-ext",
                        "{ext}"
                    }
                }
                button {
                    class: "attachment-remove",
                    r#type: "button",
                    title: tr("Убрать вложение"),
                    "aria-label": tr("Убрать вложение"),
                    onclick: remove,
                    icons::build_icon { name: "close" }
                }
            }
        }
    }
}

/// Сохраняет набираемый текст и собирает компактные инструменты чата.
#[component]
pub fn build_prompt() -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let (
        draft,
        busy,
        live_active,
        uploading,
        screen,
        changing_chat,
        queued,
    ) = use_memo(move || {
        let app = state.read();
        (
            app.draft.clone(),
            app.busy,
            app.live_active,
            app.uploading,
            app.screen,
            app.changing_chat,
            !app.message_queue.is_empty(),
        )
    })();
    use_effect(move || {
        let next = state.read().draft.text.clone();
        let json = serde_json::to_string(&next)
            .unwrap_or_else(|_| "\"\"".into());
        let script = format!(
            "const field=document.getElementById('chat-prompt');if(field&&field.value!=={json}){{field.value={json};field.style.height='auto';const cs=getComputedStyle(field);const minH=parseFloat(cs.minHeight)||52;const maxH=parseFloat(cs.maxHeight)||148;field.style.height=Math.max(minH,Math.min(field.scrollHeight,maxH))+'px';}}"
        );
        document::eval(&script);
    });
    let image_key = use_memo(move || {
        let app = state.read();
        (
            app.session_revision,
            app.store.is_some(),
            app.model_metadata_revision,
            app.model.clone(),
            app.model_local,
        )
    });
    let image_model = use_memo(move || {
        let _ = image_key.read();
        image_prompt::model(&state.peek())
    })();
    let reply_preview = use_memo(move || {
        let app = state.read();
        app.draft.reply_to.map(|id| {
            super::super::messages::message::reply_preview(
                &app.messages,
                id,
            )
        })
    })();
    let images = image_model.is_some();
    let mut mention =
        use_signal(|| None::<mentions::Mention>);
    let mut selected = use_signal(|| 0usize);
    let scope =
        use_memo(move || mentions::scope(&state.read()));
    let search_scope = use_memo(move || {
        if mention.read().is_some() {
            scope()
        } else {
            None
        }
    });
    let draft_text = draft.text.clone();
    use_effect(use_reactive(
        (&draft_text,),
        move |(text,)| {
            let empty = text.is_empty();
            document::eval(if empty {
                "const field=document.getElementById('chat-prompt'); if(field){field.value='';field.style.height='';field.scrollTop=0;}"
            } else {
                "requestAnimationFrame(()=>{const field=document.getElementById('chat-prompt'); if(field){field.style.height='auto';const cs=getComputedStyle(field);const minH=parseFloat(cs.minHeight)||52;const maxH=parseFloat(cs.maxHeight)||148;field.style.height=Math.max(minH,Math.min(field.scrollHeight,maxH))+'px';}});"
            });
        },
    ));
    use_effect(use_reactive((&images,), move |_| {
        let _ = scope();
        mention.set(None);
    }));
    use_effect(move || {
        let _ = mention.read();
        selected.set(0);
    });
    let candidates = use_resource(move || {
        let current = search_scope();
        async move {
            let current = current?;
            let result = match state::store(state) {
                Ok(store) => {
                    mentions::candidates(
                        store,
                        current.clone(),
                    )
                    .await
                }
                Err(error) => Err(error),
            };
            Some((current, result))
        }
    });
    let active_mention = (!images && !uploading)
        .then(&*mention)
        .flatten()
        .zip(scope());
    let open = active_mention.is_some();
    let all = candidates.read();
    let loaded =
        active_mention.as_ref().and_then(|(_, scope)| {
            all.as_ref()?
                .as_ref()
                .filter(|(loaded_scope, _)| {
                    loaded_scope == scope
                })
                .map(|(_, result)| result)
        });
    let choices = match (&active_mention, loaded) {
        (Some((mention, _)), Some(Ok(items))) => items
            .iter()
            .filter(|item| {
                item.name()
                    .to_lowercase()
                    .contains(&mention.query)
            })
            .take(8)
            .cloned()
            .collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    if let Some(Err(error)) = loaded {
        tracing::debug!("Недоступны варианты @: {error:#}");
    }
    let highlighted = (*selected.read())
        .min(choices.len().saturating_sub(1));
    let key_choices = choices.clone();
    let no_choices = choices.is_empty();
    let choose = use_callback(
        move |candidate: mentions::Candidate| {
            if let Some((current, scope)) =
                active_mention.clone()
            {
                mentions::attach(
                    state, mention, scope, current,
                    candidate,
                );
            }
        },
    );
    let has_prompt = !draft.text.trim().is_empty()
        || !draft.files.is_empty();
    let has_image_attachments =
        !draft.files.is_empty() || draft.reply_to.is_some();
    rsx! {
        div {
            class: "composer-area",
            if screen == Screen::Chat {
                crate::app::shared::activity_dock::build_activity_dock {}
            }

            div {
                class: "composer",
                if let Some(preview) = reply_preview {
                    div {
                        class: "reply-draft",
                        small {
                            class: "reply-preview",
                            "Ответ · {preview}"
                        }
                        button {
                            class: "message-action",
                            "aria-label": tr("Убрать ответ"),
                            onclick: move |_| state.write().draft.reply_to = None,
                            icons::build_icon { name: "close" }
                        }
                    }
                }
                if !draft.files.is_empty() {
                    div {
                        class: "files",
                        for (index, (name, path)) in draft.files.into_iter().enumerate() {
                            DraftAttachment {
                                key: "{index}-{path}",
                                index,
                                name,
                                path,
                            }
                        }
                    }
                }
                textarea {
                    id: "chat-prompt",
                    rows: 1,
                    placeholder: if images { tr("Опишите изображение…") } else { tr("Напишите сообщение…") },
                    "aria-label": if images { tr("Описание изображения") } else { tr("Сообщение") },
                    "aria-autocomplete": if images { None } else { Some("list") },
                    "aria-controls": open.then_some("prompt-mentions"),
                    "aria-activedescendant": (!no_choices).then(|| format!("prompt-mention-{highlighted}")),
                    "data-mentions-open": open.then_some(""),
                    onblur: move |_| mention.set(None),
                    onclick: move |_| { if !images { spawn(mentions::refresh(state, mention)); } },
                    onkeyup: move |event| {
                        if !images && matches!(event.key(), Key::ArrowLeft | Key::ArrowRight | Key::Home | Key::End) {
                            spawn(mentions::refresh(state, mention));
                        }
                    },
                    oninput: move |event| {
                        state.write().draft.text = event.value();
                        if !images { spawn(mentions::refresh(state, mention)); }
                        document::eval(
                            "const field=document.getElementById('chat-prompt'); if(field){field.style.height='auto';const cs=getComputedStyle(field);const minH=parseFloat(cs.minHeight)||52;const maxH=parseFloat(cs.maxHeight)||148;field.style.height=Math.max(minH,Math.min(field.scrollHeight,maxH))+'px';}",
                        );
                    },
                    onkeydown: move |event| {
                        if open && !event.is_composing() {
                            let count = key_choices.len();
                            match event.key() {
                                Key::Escape => {
                                    event.prevent_default();
                                    event.stop_propagation();
                                    mention.set(None);
                                    return;
                                }
                                Key::ArrowDown | Key::ArrowUp if count > 0 => {
                                    event.prevent_default();
                                    let offset = if event.key() == Key::ArrowDown { 1 } else { count - 1 };
                                    selected.set((highlighted + offset) % count);
                                    return;
                                }
                                Key::Enter if !event.modifiers().shift() => {
                                    event.prevent_default();
                                    if let Some(candidate) = key_choices.get(highlighted) { choose.call(candidate.clone()); }
                                    return;
                                }
                                _ => {}
                            }
                        }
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
                if open {
                    div { class: "prompt-mentions",
                        div { id: "prompt-mentions", role: "listbox", "aria-label": tr("Прикрепить файл или материал"),
                            for (index, candidate) in choices.into_iter().enumerate() {
                                button {
                                    id: "prompt-mention-{index}",
                                    r#type: "button",
                                    role: "option",
                                    tabindex: -1,
                                    "aria-selected": index == highlighted,
                                    onmousedown: move |event| event.prevent_default(),
                                    onclick: move |_| choose.call(candidate.clone()),
                                    icons::build_icon { name: "description" }
                                    span { class: "catalog-copy",
                                        strong { "{candidate.name()}" }
                                        small { "{candidate.source()}" }
                                    }
                                }
                            }
                        }
                        if no_choices {
                            small { role: "status", class: "prompt-mentions-note",
                                match loaded {
                                    None => "Ищем файлы и материалы…",
                                    Some(Ok(_)) => "Файлы и материалы не найдены",
                                    Some(Err(_)) => "Не удалось загрузить файлы и материалы",
                                }
                            }
                        }
                    }
                }
                if images {
                    small { class: "notice",
                        if has_image_attachments {
                            "Чтобы создать изображение, уберите вложения и привязку к ответу."
                        } else {
                            "OpenAI Images · только описание, без истории и вложений."
                        }
                    }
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
                        if !busy && queued {
                            button {
                                class: "button",
                                disabled: live_active || uploading || changing_chat,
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
