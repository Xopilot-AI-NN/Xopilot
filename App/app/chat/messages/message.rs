// Файл: App/app/chat/messages/message.rs
// Описание: Markdown очищается перед отображением; HTML модели не исполняется.
use crate::app::i18n::tr;
use crate::app::shared::icons;
use crate::{
    app::state::{self, AppState},
    services,
};
use advanced_xopilot::db::StoredMessage;
use dioxus::prelude::*;

/// Очищает отрисованный Markdown от скриптов, опасных ссылок и внешних изображений.
pub fn markdown_html(text: &str) -> String {
    render_markdown(text, false)
}

fn render_markdown(
    text: &str,
    preserve_line_breaks: bool,
) -> String {
    use pulldown_cmark::{Event, Parser, html};

    let events = Parser::new_ext(
        text,
        services::code_blocks::MARKDOWN_OPTIONS,
    )
    .filter_map(|event| match event {
        Event::Html(_) | Event::InlineHtml(_) => None,
        Event::SoftBreak if preserve_line_breaks => {
            Some(Event::HardBreak)
        }
        other => Some(other),
    });
    let mut html = String::with_capacity(text.len());
    html::push_html(&mut html, events);
    // Удалённые картинки не подгружаем автоматически из ответа провайдера.
    thread_local! {
        static CLEANER: ammonia::Builder<'static> = {
            let mut builder = ammonia::Builder::default();
            builder.rm_tags(&["img", "audio", "video", "source", "track", "iframe"])
                .url_relative(ammonia::UrlRelative::Deny);
            builder
        };
    }
    CLEANER.with(|cleaner| cleaner.clean(&html).to_string())
}

/// Текст цитаты берётся из оригинала. Пустое сообщение может содержать только вложения.
pub fn reply_preview(
    history: &[StoredMessage],
    id: i64,
) -> String {
    history
        .iter()
        .find(|message| message.id == id)
        .map_or_else(
            || "Исходное сообщение недоступно".into(),
            |message| {
                let text =
                    if message.content.trim().is_empty() {
                        message.attachments.first().map_or(
                            "Сообщение",
                            |file| file.0.as_str(),
                        )
                    } else {
                        message.content.trim()
                    };
                text.split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(180)
                    .collect()
            },
        )
}

// Keeping Markdown in a pure component avoids re-sanitizing saved text on UI state changes.
#[component]
fn UserMarkdown(content: String) -> Element {
    rsx! { div { class: "markdown", dangerous_inner_html: render_markdown(&content, true) } }
}

#[component]
fn ReplyReference(original: i64) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let (available, preview) = use_memo(move || {
        let app = state.read();
        (
            app.messages
                .iter()
                .any(|message| message.id == original),
            reply_preview(&app.messages, original),
        )
    })();
    rsx! {
        button {
            class: "reply-preview",
            "aria-label": tr("Перейти к исходному сообщению"),
            disabled: !available,
            onclick: move |_| state.write().reply_jump = Some(original),
            "{preview}"
        }
    }
}

#[component]
fn AssistantMarkdown(
    id: i64,
    chat: Option<i64>,
    source: String,
) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let ink = use_hook(|| {
        crate::app::shared::components::reply_activity::ink_class(
        state.peek().can_animate_reply(id), source.len()
    )
    });
    let markdown = rsx! { super::code_block::MessageMarkdown { message: id, chat, source } };
    if ink.is_empty() {
        return markdown;
    }
    rsx! {
        div {
            class: "reply-ink-shell",
            onmounted: move |_| { state.write().reply_entrances.retain(|(reply, _)| *reply != id); },
            div { class: ink, {markdown} }
            crate::app::shared::components::reply_activity::ReplySparks {}
        }
    }
}

#[component]
fn ChatAttachmentThumb(
    name: String,
    path: String,
) -> Element {
    let is_video =
        services::attachments::is_video_name(&name);
    let thumb_path = path.clone();
    let thumb_name = name.clone();
    let thumbnail = use_resource(move || {
        let thumb_path = thumb_path.clone();
        let thumb_name = thumb_name.clone();
        async move {
            services::runtime::blocking(move || {
                services::attachments::preview_thumbnail_data_url(
                    &thumb_name,
                    std::path::Path::new(&thumb_path),
                )
            })
            .await
            .ok()
        }
    });
    let thumb_url = thumbnail.read().clone().flatten();
    rsx! {
        div {
            class: if is_video { "chat-attachment-thumb is-video" } else { "chat-attachment-thumb is-image" },
            title: "{name}",
            if let Some(url) = thumb_url {
                img {
                    class: "chat-attachment-thumb-img",
                    src: "{url}",
                    alt: "{name}",
                }
            } else {
                span {
                    class: "attachment-thumb-fallback",
                    icons::build_icon {
                        name: if is_video { "play_arrow" } else { "photo_camera" },
                    }
                }
            }
            if is_video {
                span {
                    class: "attachment-play-badge",
                    icons::build_icon { name: "play_arrow" }
                }
            }
            span { class: "chat-attachment-thumb-name", "{name}" }
        }
    }
}

fn attachment_ext(name: &str) -> String {
    std::path::Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_uppercase())
        .filter(|ext| !ext.is_empty() && ext.len() <= 6)
        .unwrap_or_else(|| "FILE".into())
}

fn attachment_icon(name: &str) -> &'static str {
    let ext = std::path::Path::new(name)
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

fn is_inline_media(name: &str) -> bool {
    #[cfg(all(target_os = "linux", feature = "desktop"))]
    {
        super::chat_media_source::Format::from_name(name)
            .is_some()
    }
    #[cfg(not(all(
        target_os = "linux",
        feature = "desktop"
    )))]
    {
        let _ = name;
        false
    }
}

/// Отображает сообщение, цитаты, длительность и доступные действия.
#[component]
pub fn build_message(
    message: StoredMessage,
    partial: Option<services::task_history::RequestStatus>,
    retry_request: Option<i64>,
    #[props(default)] timing_steps: Vec<
        crate::app::tasks::action_card::TimingStep,
    >,
) -> Element {
    let state = use_context::<Signal<AppState>>();
    let mut state = state;
    let mut actions = use_signal(|| false);
    let mut editing = use_signal(|| false);
    let mut text = use_signal(String::new);
    let mut original = use_signal(String::new);
    let mut saving = use_signal(|| false);
    let mut deleting = use_signal(|| false);
    let id = message.id;
    let (active, busy, locked, can_branch, marked) =
        use_memo(move || {
            let value = state.read();
            let locked = value.busy || value.changing_chat;
            let can_branch = value.active.is_some()
                && !locked
                && !value.writing_workspace
                && !value.live_active
                && !value.uploading
                && !value.unsaved
                && value.message_queue.is_empty();
            (
                value.active,
                value.busy,
                locked,
                can_branch,
                value.bookmarks.contains(&id),
            )
        })();
    let user = message.role == "user";
    #[cfg(all(target_os = "linux", feature = "desktop"))]
    let media = super::chat_media::cards(
        matches!(message.role.as_str(), "ai" | "assistant")
            .then_some(message.content.as_str()),
        &message.attachments,
    );
    #[cfg(not(all(
        target_os = "linux",
        feature = "desktop"
    )))]
    let media = if message.attachments.iter().any(
        |(name, _)| {
            std::path::Path::new(name)
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "mp3"
                            | "wav"
                            | "ogg"
                            | "oga"
                            | "opus"
                            | "flac"
                            | "m4a"
                            | "mp4"
                            | "m4v"
                            | "webm"
                    )
                })
        },
    ) {
        rsx! { small { class: "notice", "Встроенный плеер доступен только на Linux Desktop." } }
    } else {
        rsx! {}
    };

    let timers = try_consume_context::<
        crate::app::chat::timer::Timers,
    >();
    let copy_text = message.content.clone();
    let hide_inline_media = !*editing.read();
    let visible_attachments: Vec<_> = message
        .attachments
        .iter()
        .filter(|(name, path)| {
            services::api_chat::generated_images::is_generated(path)
                || !(hide_inline_media && is_inline_media(name))
        })
        .cloned()
        .collect();
    let begin_edit = EventHandler::new({
        let saved = message.content.clone();
        move |()| {
            if locked || *editing.peek() {
                return;
            }
            actions.set(false);
            deleting.set(false);
            original.set(saved.clone());
            text.set(saved.clone());
            editing.set(true);
        }
    });
    let cancel_edit = EventHandler::new(move |()| {
        if !*saving.peek() {
            editing.set(false);
        }
    });
    let save_edit = EventHandler::new(move |()| {
        if *saving.peek()
            || locked
            || *text.peek() == *original.peek()
        {
            return;
        }
        let content = text.peek().clone();
        let expected = original.peek().clone();
        saving.set(true);
        spawn(async move {
            let result = async {
                let _change = state::ChatChange::begin(state)?;
                let chat = active.ok_or_else(|| anyhow::anyhow!("Чат не выбран"))?;
                let store = state::store(state)?;
                let content = services::runtime::blocking(move || {
                    let updated = store.with(|db| Ok(db.update_message_if_current(chat, id, &expected, &content)?))?;
                    anyhow::ensure!(updated, "Сообщение уже изменено или удалено. Ваш текст оставлен в редакторе.");
                    Ok(content)
                }).await?;
                let mut app = state.write();
                if app.active == Some(chat) && let Some(message) = app.messages.iter_mut().find(|item| item.id == id) {
                    message.content = content;
                    app.history_revision = app.history_revision.wrapping_add(1);
                }
                editing.set(false);
                Ok(())
            }.await;
            saving.set(false);
            state::report(state, result);
        });
    });
    rsx! {
        article {
            class: if user { "message user" } else { "message assistant" },
            div {
                class: if *editing.read() { "message-bubble is-editing" } else { "message-bubble" },
                if let Some(original) = message.reply_to_id()
                    && services::reply_series::follow_up_request(&message).is_none() {
                    ReplyReference { key: "{original}", original }
                }
                if let Some(quote) = message.quote {
                    blockquote {
                        "{quote}"
                    }
                }
                if *editing.read() {
                    div { class: "message-edit-surface",
                        span { class: "message-edit-measure", "aria-hidden": "true", "{text}\u{200b}" }
                        textarea {
                            class: "message-edit-field",
                            "aria-label": tr("Текст сообщения"),
                            rows: 1,
                            value: "{text}",
                            disabled: *saving.read(),
                            onmounted: move |event| async move { let _ = event.data().set_focus(true).await; },
                            oninput: move |e| text.set(e.value()),
                            onkeydown: move |event| {
                                if event.is_composing() { return; }
                                if event.key() == Key::Escape {
                                    event.stop_propagation();
                                    cancel_edit.call(());
                                } else if event.key() == Key::Enter && (event.modifiers().ctrl() || event.modifiers().meta()) {
                                    event.prevent_default();
                                    save_edit.call(());
                                }
                            },
                        }
                    }
                } else if user {
                    UserMarkdown { content: message.content.clone() }
                } else {
                    AssistantMarkdown { id, chat: active, source: message.content.clone() }
                }
                if !*editing.read() {
                    {media}
                }
                if !visible_attachments.is_empty() {
                    div {
                        class: "files",
                        for (name, path) in visible_attachments {
                            if services::api_chat::generated_images::is_generated(&path) {
                                super::generated_image::GeneratedImage { path }
                            } else if services::attachments::is_image_name(&name)
                                || services::attachments::is_video_name(&name)
                            {
                                ChatAttachmentThumb { name, path }
                            } else {
                                div {
                                    class: "chat-attachment-thumb is-file",
                                    title: "{name}",
                                    span {
                                        class: "chat-file-tile-icon",
                                        icons::build_icon {
                                            name: attachment_icon(&name),
                                        }
                                    }
                                    span {
                                        class: "chat-file-tile-ext",
                                        "{attachment_ext(&name)}"
                                    }
                                    span {
                                        class: "chat-file-tile-name",
                                        "{name}"
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if *editing.read() {
                div { class: "message-edit-actions",
                    button {
                        class: "button",
                        disabled: *saving.read(),
                        onclick: move |_| cancel_edit.call(()),
                        {tr("Отмена")}
                    }
                    button {
                        class: "button primary",
                        disabled: locked || *saving.read() || *text.read() == *original.read(),
                        onclick: move |_| save_edit.call(()),
                        if *saving.read() { {tr("Сохранение…")} } else { {tr("Сохранить")} }
                    }
                }
            } else {
               div {
                 class: "message-footer",
                 if let Some(status) = partial {
                     small { class: "notice",
                         if status == services::task_history::RequestStatus::Interrupted {
                             {tr("Ответ остановлен · неполный ответ")}
                         } else {
                             {tr("Поток прерван · неполный ответ")}
                         }
                     }
                 }
                if !user {
                    crate::app::chat::composer::live::build_speech_button {text:message.content.clone()}
                } else {
                    button {
                        class: "message-action message-edit-trigger",
                        title: tr("Изменить сообщение"),
                        "aria-label": tr("Изменить сообщение"),
                        "aria-expanded": *editing.read(),
                        disabled: locked || *editing.read(),
                        onclick: move |_| begin_edit.call(()),
                        icons::build_icon { name: "edit" }
                    }
                }
                button {
                    class: "message-action",
                    title: tr("Копировать"),
                    "aria-label": tr("Копировать"),
                    onclick: move |_| {
                        let text = serde_json::to_string(&copy_text).unwrap_or_default();
                        spawn(async move {
                            let script = format!(
                                r#"const text={text};
                                            try {{ if(navigator.clipboard) {{ await navigator.clipboard.writeText(text); return true; }} }} catch (_) {{}}
                                            const before=document.activeElement, area=document.createElement('textarea');
                                            area.value=text; area.style.position='fixed'; area.style.left='-10000px';
                                            document.body.appendChild(area); area.select();
                                            const copied=document.execCommand('copy'); area.remove(); before?.focus({{preventScroll:true}});
                                            if(!copied) throw new Error('Буфер обмена недоступен'); return true;"#,
                            );
                            match document::eval(&script).await {
                                Ok(_) => state.write().notice = Some("Скопировано".into()),
                                Err(_) => {
                                    state.write().error = Some(
                                        "Не удалось скопировать текст в буфер обмена"
                                            .into(),
                                    );
                                }
                            }
                        });
                    },
                    icons::build_icon {
                        name: "content_copy",
                    }
                }
                if user {
                    button {
                        class: "message-action",
                        r#type: "button",
                        title: tr("Повторить запрос"),
                        "aria-label": tr("Повторить запрос"),
                        disabled: locked || *editing.read(),
                        onclick: move |_| state::retry(state, id),
                        icons::build_icon { name: "refresh" }
                    }
                }
                div {
                    class: "message-action-menu",
                    button {
                        id: format!("message-action-{id}"),
                        class: "message-action",
                        title: tr("Действия сообщения"),
                        "aria-label": tr("Действия сообщения"),
                        "aria-haspopup": "menu",
                        "aria-expanded": *actions.read(),
                        onclick: move |_| {
                            let open = *actions.read();
                            actions.set(!open);
                        },
                        icons::build_icon {
                            name: "more_horiz",
                        }
                    }
                    if *actions.read() {
                        crate::app::shared::popover::build_popover {
                            id: format!("message-popup-{id}"),
                            anchor: format!("message-action-{id}"),
                            onclose: move |_| actions.set(false),
                            button {
                                class: "popup-item",
                                onclick: move |_| {
                                    actions.set(false);
                                    state.write().draft.reply_to = Some(id);
                                    document::eval("document.getElementById('chat-prompt')?.focus();");
                                },
                                icons::build_icon {
                                    name: "format_quote",
                                }
                                {tr("Ответить")}
                            }
                            if let Some(timers) = timers {
                                button {
                                    class:"popup-item", disabled:message.content.trim().is_empty(),
                                    onclick:move |_| {
                                        actions.set(false);
                                        timers.open(active,message.content.clone());
                                    },
                                    icons::build_icon {name:"timer"}
                                    {tr("Запланировать запрос")}
                                }
                            }
                            button {
                                class: "popup-item",
                                disabled: !can_branch,
                                onclick: move |_| {
                                    actions.set(false);
                                    if let Some(chat) = active {
                                        spawn(async move {
                                            let result = state::branch_chat(state, chat, id).await;
                                            state::report(state, result);
                                        });
                                    }
                                },
                                icons::build_icon { name: "add_comment_outlined" }
                                {tr("Создать ветку отсюда")}
                            }
                            button {
                                class: "popup-item",
                                onclick: move |_| {
                                    actions.set(false);
                                    spawn(async move {
                                        let result = async {
                                            let store = state::store(state)?;
                                            let chat = active
                                                .ok_or_else(|| anyhow::anyhow!("Чат не выбран"))?;
                                            services::runtime::blocking(move || services::message_navigation::toggle(
                                                    &store,
                                                    chat,
                                                    id,
                                                ))
                                                .await?;
                                            state::refresh(state, active).await
                                        }
                                            .await;
                                        state::report(state, result);
                                    });
                                },
                                icons::build_icon {
                                    name: "bookmark_border",
                                }
                                if marked {
                                    {tr("Убрать закладку")}
                                } else {
                                    {tr("В закладки")}
                                }
                            }
                            if user {
                                button {
                                    class: "popup-item",
                                    disabled: locked || *editing.read(),
                                    onclick: move |_| begin_edit.call(()),
                                    icons::build_icon {
                                        name: "edit",
                                    }
                                    {tr("Изменить")}
                                }
                            }
                            button {
                                class: "popup-item danger",
                                disabled: busy,
                                onclick: move |_| {
                                    actions.set(false);
                                    deleting.set(true);
                                },
                                icons::build_icon {
                                    name: "delete_outline",
                                }
                                {tr("Удалить")}
                            }
                        }
                    }
                }
                if marked {
                    span {
                        class: "message-bookmarked",
                        title: tr("В закладках"),
                        icons::build_icon {
                            name: "bookmark_border",
                        }
                    }
                }
                if let Some(seconds) = message.elapsed_seconds {
                    crate::app::tasks::action_card::ResponseTiming { seconds, steps: timing_steps }
                }
              }
            }
            if *deleting.read() {
                div {
                    class: "row",
                    span {
                        {tr("Удалить сообщение?")}
                    }
                    button {
                        class: "button danger",
                        onclick: move |_| {
                            spawn(async move {
                                let result = async {
                                    let _change = state::ChatChange::begin(state)?;
                                    let store = state::store(state)?;
                                    services::runtime::background(async move {
                                            store
                                                .run(move |db| {
                                                    db.delete_message(id)?;
                                                    Ok(())
                                                })
                                                .await
                                        })
                                        .await?;
                                    state::refresh(state, active).await
                                }
                                    .await;
                                state::report(state, result);
                            });
                        },
                        {tr("Да")}
                    }
                    button {
                        class: "button",
                        onclick: move |_| deleting.set(false),
                        {tr("Отмена")}
                    }
                }
            }
        }
    }
}

#[component]
pub(crate) fn RecoveryActions(request: i64) -> Element {
    let app = use_context::<Signal<AppState>>();
    let disabled = use_memo(move || {
        let value = app.read();
        value.busy
            || value.workspace_locked()
            || value.live_active
    });
    rsx! {
        div { class: "reply-recovery-actions",
            button {
                class: "message-action message-retry message-recovery-btn",
                r#type: "button",
                title: tr("Повторить запрос"),
                disabled: disabled(),
                onclick: move |_| state::retry(app, request),
                icons::build_icon { name: "refresh" }
                span { {tr("Повторить")} }
            }
            button {
                class: "message-action message-retry message-recovery-btn",
                r#type: "button",
                title: tr("Продолжить в этом же сообщении"),
                disabled: disabled(),
                onclick: move |_| state::continue_request(app, request),
                icons::build_icon { name: "play_arrow" }
                span { {tr("Продолжить")} }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_messages_render_fences_without_code_cards() {
        fn fixture() -> Element {
            let ordinary = StoredMessage {
                id: 1,
                role: "user".into(),
                content: "**Пример**\nВторая строка\n\n```rhai\nprint(7);\n```".into(),
                quote: Some("Ранее обсуждали Rhai".into()),
                reply_to: None,
                attachments: Vec::new(),
                created_at: 0,
                elapsed_seconds: None,
            };
            let repair = StoredMessage {
                id: 2,
                content:
                    services::code_blocks::repair_request(
                        0,
                        "rhai",
                        "print(42);",
                        None,
                    ),
                quote: None,
                reply_to: Some(
                    StoredMessage::reply_reference(
                        ordinary.id,
                    ),
                ),
                ..ordinary.clone()
            };
            use_context_provider(|| {
                Signal::new(AppState {
                    active: Some(1),
                    messages: vec![
                        ordinary.clone(),
                        repair.clone(),
                    ],
                    ..AppState::default()
                })
            });
            rsx! {
                build_message { message: ordinary }
                build_message { message: repair }
            }
        }

        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains(
            "<blockquote>Ранее обсуждали Rhai</blockquote>"
        ));
        assert!(
            html.contains("Перейти к исходному сообщению")
        );
        assert!(html.contains(
            "<strong>Пример</strong><br>\nВторая строка"
        ));
        assert!(
            html.contains("Исправь блок кода Xopilot №1")
        );
        assert_eq!(html.matches("<pre><code").count(), 2);
        for code in ["print(7);", "print(42);"] {
            assert!(html.contains(&format!(
                ">{code}\n</code></pre>"
            )));
        }
        assert!(!html.contains("chat-code-card"));
    }

    /// Проверяет очистку Markdown от исполнения кода и внешних картинок.
    #[test]
    fn markdown_cannot_run_scripts_or_load_tracking_images()
    {
        let source = "# Hello\n<script>alert(1)</script>\n<img src='https://tracker.test/pixel'>\n[x](javascript:alert(1))";
        for html in [
            markdown_html(source),
            render_markdown(source, true),
        ] {
            assert!(html.contains("<h1>"));
            assert!(!html.contains("<script"));
            assert!(!html.contains("<img"));
            assert!(!html.contains("href=\"javascript:"));
        }
    }
}
