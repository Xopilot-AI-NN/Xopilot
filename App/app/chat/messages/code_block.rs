use crate::app::i18n::tr;
use crate::{
    app::{
        shared::{
            icons,
            snippets::{Inputs, Parameters},
        },
        state::{self, AppState},
    },
    services::{
        self,
        code_blocks::{self, Block, Identity, Revision},
        execution::{Chunk, Stream, Termination},
        snippet_runner::{
            self, Language, Output, Request, Status,
        },
    },
};
use dioxus::prelude::*;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
struct Run {
    version: u64,
    output: Output,
    inputs: Inputs,
}

fn is_shell_command(language: &str) -> bool {
    matches!(
        language.trim().to_ascii_lowercase().as_str(),
        "bash"
            | "sh"
            | "shell"
            | "zsh"
            | "fish"
            | "console"
            | "terminal"
            | "powershell"
            | "ps1"
            | "cmd"
            | "bat"
    )
}

/// Команда показывается компактно. Сохранённая правка или кнопка
/// «Редактировать» открывает обычную карточку кода.
#[component]
fn ShellBlock(
    chat: i64,
    message: i64,
    index: usize,
    block: Block,
) -> Element {
    let state = use_context::<Signal<AppState>>();
    let mut card = use_signal(|| false);
    use_future({
        let original = block.original.clone();
        let identity = Identity::new(
            chat,
            message,
            index,
            &block.language,
            &original,
        );
        move || {
            let identity = identity.clone();
            let original = original.clone();
            async move {
                let Ok(store) = state::store(state) else {
                    return;
                };
                let saved = services::runtime::blocking(
                    move || {
                        code_blocks::read(
                            &store, &identity, &original,
                        )
                    },
                )
                .await;
                // При ошибке чтения карточка сама покажет причину.
                if saved.is_err()
                    || saved.is_ok_and(|r| r.version > 0)
                {
                    card.set(true);
                }
            }
        }
    });
    if card() {
        rsx! { CodeCard { chat, message, index, block } }
    } else {
        rsx! { CommandBlock { block, on_edit: move |_| card.set(true) } }
    }
}

#[component]
fn CommandBlock(
    block: Block,
    on_edit: EventHandler<()>,
) -> Element {
    let text = block.original.trim_end().to_owned();
    let copy_text = text.clone();
    let mut copied = use_signal(|| false);
    let copy = move |_| {
        let value = copy_text.clone();
        spawn(async move {
            let encoded = serde_json::to_string(&value)
                .unwrap_or_default();
            let script = format!(
                r#"const text={encoded};try {{ if(navigator.clipboard) {{ await navigator.clipboard.writeText(text);return true; }} }} catch (_) {{}} const item=document.createElement('textarea');item.value=text;item.style.position='fixed';item.style.left='-10000px';document.body.appendChild(item);const from=document.activeElement;item.select();const ok=document.execCommand('copy');item.remove();from?.focus();return ok;"#
            );
            if document::eval(&script)
                .await
                .ok()
                .and_then(|v| v.as_bool())
                == Some(true)
            {
                copied.set(true);
            }
        });
    };
    rsx! {
        div { class: "chat-cmd-block",
            div { class: "chat-cmd-bar",
                span { class: "chat-code-language", "{block.language}" }
                button {
                    class: "plain-icon",
                    title: tr("Редактировать"),
                    "aria-label": tr("Редактировать"),
                    onclick: move |_| on_edit.call(()),
                    icons::build_icon { name: "edit" }
                }
                button {
                    class: "plain-icon",
                    title: if copied() { tr("Скопировано") } else { tr("Копировать команду") },
                    "aria-label": tr("Копировать команду"),
                    onclick: copy,
                    icons::build_icon { name: if copied() { "check" } else { "content_copy" } }
                }
            }
            pre { class: "chat-cmd-source",
                code { "{text}" }
            }
        }
    }
}

/// Отделяет импортированный блок «Ход работы» от обычного ответа.
fn work_block(
    source: &str,
) -> Option<(&'static str, &str)> {
    let rest = source
        .trim_start()
        .strip_prefix("### Ход работы")?;
    let (label, after) = match rest
        .strip_prefix(" · размышления")
    {
        Some(after) => ("Размышления", after),
        None => ("Ход работы", rest),
    };
    // Продолжение строки означает обычный заголовок ответа.
    if !after.starts_with(['\r', '\n']) {
        return None;
    }
    let body = after.trim_start_matches(['\r', '\n']);
    (!body.is_empty()).then_some((label, body))
}

#[component]
pub(super) fn MessageMarkdown(
    message: i64,
    chat: Option<i64>,
    source: String,
) -> Element {
    if let Some((label, body)) = work_block(&source) {
        let line_count = body.lines().count();
        let body = body.to_owned();
        return rsx! {
            details { class: "xopilot-work-block",
                summary {
                    span { {tr(label)} }
                    span { "· {line_count} стр." }
                }
                div { class: "xopilot-work-body",
                    MessageMarkdownBody { message, chat, source: body }
                }
            }
        };
    }
    rsx! { MessageMarkdownBody { message, chat, source } }
}

#[component]
fn MessageMarkdownBody(
    message: i64,
    chat: Option<i64>,
    source: String,
) -> Element {
    let blocks = code_blocks::blocks(&source);
    if blocks.is_empty() || chat.is_none() {
        return rsx! { div { class: "markdown", dangerous_inner_html: super::message::markdown_html(&source) } };
    }
    let mut offset = 0;
    let segments = blocks
        .into_iter()
        .map(|block| {
            let prefix = source[offset..block.range.start]
                .to_owned();
            offset = block.range.end;
            (prefix, block)
        })
        .collect::<Vec<_>>();
    let tail = &source[offset..];
    rsx! {
        for (index, (prefix, block)) in segments.into_iter().enumerate() {
            div { key: "{index}", class: "chat-code-segment",
                if !prefix.trim().is_empty() {
                    div { class: "markdown", dangerous_inner_html: super::message::markdown_html(&prefix) }
                }
                if is_shell_command(&block.language) {
                    ShellBlock { chat: chat.unwrap(), message, index, block }
                } else {
                    CodeCard { chat: chat.unwrap(), message, index, block }
                }
            }
        }
        if !tail.trim().is_empty() {
            div { class: "markdown", dangerous_inner_html: super::message::markdown_html(tail) }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Compare {
    Original,
    Proposal,
    History,
}

#[component]
fn CodeCard(
    chat: i64,
    message: i64,
    index: usize,
    block: Block,
) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let identity = Identity::new(
        chat,
        message,
        index,
        &block.language,
        &block.original,
    );
    let mut saved = use_signal(|| None::<Revision>);
    let mut editor = use_signal(|| false);
    let mut draft = use_signal(String::new);
    let mut saving = use_signal(|| false);
    let mut failure = use_signal(String::new);
    let mut token =
        use_signal(|| None::<CancellationToken>);
    let mut last_run = use_signal(|| None::<Run>);
    let mut live_output =
        use_signal(|| (Vec::<u8>::new(), Vec::<u8>::new()));
    let mut compare = use_signal(|| None::<Compare>);
    let inputs = use_signal(Inputs::default);
    let mut collapsed = use_signal(|| false);
    let mut reviewing = use_signal(String::new);
    let mut undo = use_signal(|| None::<String>);
    let apply = use_callback(move |text: String| {
        undo.set(Some(draft.peek().clone()));
        draft.set(text);
        compare.set(None);
    });
    let mut filename = use_signal(String::new);
    let mut download = use_signal(|| None::<String>);
    let mut export_busy = use_signal(|| false);
    let mut confirm_leave = use_signal(|| false);
    let field_id = format!("code-editor-{message}-{index}");
    let language = Language::from_label(&block.language);
    use_future({
        let identity = identity.clone();
        let original = block.original.clone();
        move || {
            let identity = identity.clone();
            let original = original.clone();
            async move {
                let result = async {
                    let store = state::store(state)?;
                    services::runtime::blocking(move || {
                        code_blocks::read(
                            &store, &identity, &original,
                        )
                    })
                    .await
                }
                .await;
                match result {
                    Ok(value) => saved.set(Some(value)),
                    Err(error) => {
                        failure.set(error.to_string())
                    }
                }
            }
        }
    });
    let capability = use_resource(move || async move {
        let Some(language) = language else {
            return Err("Этот язык можно редактировать, но нельзя запускать".into());
        };
        services::runtime::background(async move {
            snippet_runner::available(language)
                .await
                .map_err(|error| error.to_string())
        })
        .await
    });
    use_drop(move || {
        if let Ok(value) = token.try_peek()
            && let Some(token) = value.as_ref()
        {
            token.cancel();
        }
    });
    let current = saved.read().clone();
    let saved_text = current
        .as_ref()
        .map_or(block.original.as_str(), |value| {
            value.text.as_str()
        });
    let draft_text = draft.read().clone();
    let dirty = *editor.read() && draft_text != saved_text;
    let visible_text = if *editor.read() {
        draft_text.as_str()
    } else {
        saved_text
    };
    let running = token.read().is_some();
    let outcome = last_run.read().clone();
    let eligible = current.is_some()
        && matches!(
            capability.read().as_ref(),
            Some(Ok(()))
        );
    let output_matches = outcome
        .as_ref()
        .zip(current.as_ref())
        .is_some_and(|(run, revision)| {
            revision.version == run.version
                && !dirty
                && *inputs.read() == run.inputs
        });
    let error_line = output_matches
        .then(|| outcome.as_ref()?.output.line)
        .flatten();
    let proposal =
        use_memo(use_reactive(
            (&message, &index, &block.language),
            move |(message, index, proposal_language)| {
                let value = state.read();
                value
            .messages
            .iter()
            .rev()
            .filter(|reply| reply.role != "user")
            .filter(|reply| {
                reply.reply_to_id().is_some_and(|id| {
                    value.messages.iter().any(|request| {
                        request.role == "user"
                            && request.id == id
                            && request.reply_to_id()
                                == Some(message)
                            && code_blocks::repair_index(
                                &request.content,
                            ) == Some(index)
                    })
                })
            })
            .find_map(|reply| {
                code_blocks::blocks(&reply.content)
                    .into_iter()
                    .find(|code| {
                        code.language == proposal_language
                    })
                    .map(|code| code.original)
            })
            },
        ))();
    let start = EventHandler::new({
        let identity = identity.clone();
        let original = block.original.clone();
        move |(save, run): (bool, bool)| {
            if *saving.peek()
                || (run && token.peek().is_some())
            {
                return;
            }
            let Some(baseline) = saved.peek().clone()
            else {
                return;
            };
            if run
                && !matches!(
                    capability.peek().as_ref(),
                    Some(Ok(()))
                )
            {
                return;
            }
            let parameters = inputs.peek().clone();
            let text = draft.peek().clone();
            let identity = identity.clone();
            let original = original.clone();
            failure.set(String::new());
            if save {
                saving.set(true);
            }
            let cancellation = CancellationToken::new();
            if run {
                live_output.set((Vec::new(), Vec::new()));
                last_run.set(None);
                token.set(Some(cancellation.clone()));
            }
            spawn(async move {
                let revision = async {
                let store = state::store(state)?;
                let revision = services::runtime::blocking(move || {
                    if save { return code_blocks::save(&store, &identity, baseline.version, text); }
                    let latest = code_blocks::read(&store, &identity, &original)?;
                    anyhow::ensure!(latest == baseline, "Версия блока изменилась. Откройте чат заново перед запуском.");
                    Ok(latest)
                }).await?;
                Ok::<_, anyhow::Error>(revision)
            }.await;
                saving.set(false);
                match revision {
                    Ok(revision) => {
                        if save {
                            saved.set(Some(
                                revision.clone(),
                            ));
                        }
                        if run
                            && let Some(language) = language
                        {
                            let version = revision.version;
                            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Chunk>();
                            let request = Request {
                                language,
                                code: revision.text,
                                args: parameters
                                    .arguments(),
                                stdin: parameters
                                    .stdin
                                    .as_bytes()
                                    .into(),
                            };
                            let execution = services::runtime::background(async move {
                                snippet_runner::run_streaming(request, cancellation, Some(tx)).await
                            });
                            let stream = async {
                                while let Some(chunk) =
                                    rx.recv().await
                                {
                                    let mut output =
                                        live_output.write();
                                    match chunk.stream {
                                        Stream::Stdout => {
                                            &mut output.0
                                        }
                                        Stream::Stderr => {
                                            &mut output.1
                                        }
                                    }
                                    .extend(chunk.bytes);
                                }
                            };
                            let (result, ()) = tokio::join!(
                                execution, stream
                            );
                            live_output.set((
                                Vec::new(),
                                Vec::new(),
                            ));
                            match result {
                                Ok(output) => last_run.set(
                                    Some(Run {
                                        version,
                                        inputs: parameters,
                                        output,
                                    }),
                                ),
                                Err(error) => failure.set(
                                    format!("{error:#}"),
                                ),
                            }
                        }
                    }
                    Err(error) => {
                        failure.set(error.to_string())
                    }
                }
                if run {
                    token.set(None);
                }
            });
        }
    });
    let copy = {
        let text = visible_text.to_owned();
        move |_| {
            let text = text.clone();
            spawn(async move {
                let encoded = serde_json::to_string(&text)
                    .unwrap_or_default();
                let script = format!(
                    r#"const text={encoded};try {{ if(navigator.clipboard) {{ await navigator.clipboard.writeText(text);return true; }} }} catch (_) {{}} const item=document.createElement('textarea');item.value=text;item.style.position='fixed';item.style.left='-10000px';document.body.appendChild(item);const from=document.activeElement;item.select();const ok=document.execCommand('copy');item.remove();from?.focus();return ok;"#
                );
                if document::eval(&script)
                    .await
                    .ok()
                    .and_then(|value| value.as_bool())
                    == Some(true)
                {
                    state.write().notice =
                        Some("Скопировано".into());
                } else {
                    failure.set(
                        "Буфер обмена недоступен".into(),
                    );
                }
            });
        }
    };
    let code_lines = if compare.read().is_some() {
        12
    } else if *confirm_leave.read() {
        7
    } else {
        visible_text
            .split('\n')
            .count()
            .clamp(if *editor.read() { 4 } else { 1 }, 12)
    };
    let availability = capability.read();
    let reason = match availability.as_ref() {
        Some(Err(error)) => error.as_str(),
        None => "Проверяем песочницу…",
        _ => "Запустить сохранённую версию",
    };
    rsx! {
        section { class: "chat-code-card", "aria-label": tr("Блок кода"),
            header { class: "chat-code-bar", "data-editor": *editor.read(),
                strong { class: "chat-code-language", "{block.language}" }
                if current.as_ref().is_some_and(|value| value.version > 0) { small { {tr("Версия")} " {current.as_ref().unwrap().version}" } }
                if !collapsed() && !*confirm_leave.read() {
                div { class: "chat-code-actions", role:"group", "aria-label":tr("Действия с кодом"),
                    if *editor.read() && compare.read().is_some() {
                        button { class: "button", onclick: move |_| compare.set(None), {tr("Закрыть сравнение")} }
                        if *compare.read() == Some(Compare::Proposal) {
                            button { class: "button primary", disabled: *saving.read(), onclick: move |_| apply.call(reviewing.peek().clone()), {tr("Вставить в редактор")} }
                        }
                    } else if *editor.read() {
                        button { class: "plain-icon", title: tr("Закрыть редактор"), "aria-label": tr("Закрыть редактор"), disabled: *saving.read(), onclick: move |_| {
                            if dirty { confirm_leave.set(true); } else { undo.set(None); editor.set(false); }
                        }, icons::build_icon { name:"close" } }
                        button { class: "button primary", disabled: !dirty || *saving.read(), onclick: move |_| start.call((true, false)), {tr("Сохранить")} }
                        if language.is_some() {
                            button { class: "button", disabled: !eligible || running || *saving.read(), title: tr(reason),
                                "aria-label": if dirty {tr("Сохранить и запустить")} else {tr("Запустить")},
                                onclick: move |_| start.call((dirty, true)),
                                icons::build_icon { name:"play_arrow" }
                                if dirty { {tr("Сохранить и запустить")} } else { {tr("Запустить")} }
                            }
                        }
                        if current.as_ref().is_some_and(|r| r.version > 1) {
                            button { class: "plain-icon", title:tr("История версий"), "aria-label":tr("История версий"),
                                disabled: *saving.read(), onclick: move |_| compare.set(Some(Compare::History)),
                                icons::build_icon {name:"history"} }
                        }
                        if undo.read().is_some() {
                            button { class: "plain-icon", title:tr("Отменить замену"), "aria-label":tr("Отменить замену"), disabled: *saving.read(), onclick: move |_| {
                                if let Some(text) = undo.take() {draft.set(text);}
                            }, icons::build_icon {name:"undo"} }
                        }
                        button { class: "button", disabled: *saving.read(), onclick: move |_| compare.set(Some(Compare::Original)), {tr("Сравнить с исходным")} }
                        button { class: "plain-icon", title:tr("Вернуть исходник"), "aria-label":tr("Вернуть исходник"), disabled: draft_text == block.original || *saving.read(), onclick: {
                            let original = block.original.clone(); move |_| apply.call(original.clone())
                        }, icons::build_icon {name:"replay"} }
                        if let Some(line) = error_line {
                            button { class: "button", onclick: { let id = field_id.clone(); move |_| jump_to(&id, line) }, {tr("К строке ошибки")} " · {line}" }
                        }
                        button { class: "button", "aria-label": tr("Исправить с ИИ"), disabled: *saving.read(), onclick: {
                            let error = outcome.as_ref().filter(|run| output_matches && run.output.status == Status::Error).map(|run| run.output.text.chars().take(4000).collect::<String>());
                            let title = block.language.clone();
                            move |_| {
                                let mut value = state.write();
                                let request = code_blocks::repair_request(index, &title, &draft.peek(), error.as_deref());
                                if !value.draft.text.trim().is_empty() { value.draft.text.push_str("\n\n"); }
                                // Если черновик уже содержит текст, маркер остаётся первой строкой для связи ответа.
                                value.draft.text.insert_str(0, &format!("{request}\n\n"));
                                value.draft.reply_to = Some(message);
                                drop(value);
                                document::eval("document.getElementById('chat-prompt')?.focus();");
                            }
                        }, icons::build_icon {name:"auto_awesome"} {tr("Исправить с ИИ")} }

                        if let Some(candidate) = proposal.clone() {
                            button { class: "button", disabled: *saving.read(), onclick: move |_| { reviewing.set(candidate.clone()); compare.set(Some(Compare::Proposal)); }, {tr("Посмотреть правку ИИ")} }
                        }
                    } else {
                        if language.is_some() {
                            button { class: "button primary", disabled: !eligible || running, title: tr(reason), "aria-label":tr("Запустить"),
                                onclick: move |_| start.call((false, true)), icons::build_icon {name:"play_arrow"} {tr("Запустить")} }
                        }
                        button { class: "button", "aria-label": tr("Редактировать код"), disabled: current.is_none(), onclick: {
                            let initial = saved_text.to_owned();
                            move |_| { draft.set(initial.clone()); compare.set(None); editor.set(true); }
                        }, icons::build_icon {name:"edit"} {tr("Редактировать код")} }
                    }
                }
                div { class: "chat-code-files",
                    button {
                        class: "plain-icon", title: tr("Открыть копию в Canvas"), "aria-label": tr("В Canvas"),
                        disabled: current.is_none() || *saving.read() || compare.read().is_some(),
                        onclick: {
                            let language = block.language.clone();
                            move |_| {
                                if state.peek().active != Some(chat) { return; }
                                let content = if *editor.peek() {
                                    draft.peek().clone()
                                } else if let Some(revision) = saved.peek().as_ref() {
                                    revision.text.clone()
                                } else {
                                    return;
                                };
                                state::navigate(state, state::Screen::Canvas);
                                let mut app = state.write();
                                if app.screen == state::Screen::Canvas {
                                    app.canvas_target = None;
                                    app.canvas_import = Some(services::canvases::Document {
                                        title: format!("{} {} · {language}", tr("Блок"), index + 1),
                                        extra: [("language".to_owned(), language.clone().into())].into(),
                                        kind: match language.to_ascii_lowercase().as_str() {
                                            "html" | "htm" => "web",
                                            "md" | "markdown" => "text",
                                            _ => "code",
                                        }.into(),
                                        chat_id: Some(chat),
                                        content,
                                        ..Default::default()
                                    });
                                }
                            }
                        },
                        icons::build_icon {name:"draw"}
                    }
                    button { class: "plain-icon", title: tr("Скачать код"), "aria-label": tr("Скачать код"), disabled: current.is_none(),
                        onclick: {
                            let source = visible_text.to_owned();
                            let extension = match block.language.as_str() { "rhai" => "rhai", "rust" | "rs" => "rs", "python" | "py" => "py", "javascript" | "js" => "js", "typescript" | "ts" => "ts", "html" => "html", "css" => "css", "json" => "json", _ => "txt" };
                            move |_| {
                                filename.set(format!("code-{message}-{}.{extension}", index + 1));
                                download.set(Some(source.clone()));
                            }
                        },
                        icons::build_icon { name: "download_outlined" }
                    }
                    button { class: "plain-icon", title: tr("Копировать код"), "aria-label": tr("Копировать код"), onclick: copy,
                        icons::build_icon { name: "content_copy" }
                    }
                }
                }
                button {
                    class:"plain-icon code-collapse-toggle",
                    disabled: running || *confirm_leave.read() || *export_busy.read(),
                    title:if collapsed() {tr("Развернуть код")} else {tr("Свернуть код")},
                    "aria-label":if collapsed() {tr("Развернуть код")} else {tr("Свернуть код")},
                    "aria-expanded":!collapsed(),
                    onclick:move |_| collapsed.toggle(),
                    icons::build_icon {name:if collapsed() {"expand_more"} else {"expand_less"}}
                }
            }
            if !collapsed() {
            if let Some(Err(error)) = availability.as_ref() && language.is_some() {
                p { class: "chat-code-hint", {tr(error)} }
            } else if eligible && let Some(lang) = language {
                Parameters { inputs, language: lang, running }
            }
            div { class: "chat-code-viewport", style: "--code-lines: {code_lines}",
                if *editor.read() {
                    div { class: "chat-code-overlay",
                        pre { class: "chat-code-mirror", "aria-hidden": "true", Highlight { code: draft_text.clone(), language: block.language.clone(), numbered: true } }
                        textarea {
                            id: field_id.clone(), class: "editor chat-code-input", "aria-label": tr("Редактор блока кода"), wrap: "off", spellcheck: false, value: "{draft_text}", disabled: *saving.read() || compare.read().is_some() || *confirm_leave.read(),
                            onmounted: { let id = field_id.clone(); move |_| { document::eval(&format!("document.getElementById('{id}')?.focus({{preventScroll:true}});")); } },
                            oninput: move |event| { draft.set(event.value()); failure.set(String::new()); },
                            onscroll: {
                                let field_id = field_id.clone(); move |_| sync_scroll(&field_id)
                            },
                            onkeydown: move |event| {
                                if event.modifiers().ctrl() && matches!(event.key(), Key::Character(ref key) if key.eq_ignore_ascii_case("s")) {
                                    event.prevent_default();
                                    event.stop_propagation();
                                    if dirty && compare.peek().is_none() && !*confirm_leave.peek() { start.call((true, false)); }
                                }
                            },
                        }
                    }
                    if *confirm_leave.read() {
                        div { class: "chat-code-overlay-panel", role: "alert",
                            p { {tr("Отбросить несохранённые правки?")} }
                            button { class: "button", onclick: move |_| confirm_leave.set(false), {tr("Продолжить редактирование")} }
                            button { class: "button danger", onclick: move |_| { confirm_leave.set(false); undo.set(None); editor.set(false); }, {tr("Отбросить правки")} }
                        }
                    } else if let Some(comparison) = *compare.read() {
                        div { class: "chat-code-overlay-panel",
                            match comparison {
                                Compare::Original => rsx! { Diff { before: block.original.clone(), after: draft_text.clone() } },
                                Compare::Proposal => rsx! { Diff { before: draft_text.clone(), after: reviewing() } },
                                Compare::History => rsx! { History { identity:identity.clone(), draft:draft_text.clone(), onapply:move |text|apply.call(text) } },
                            }
                        }
                    }
                } else {
                pre {
                    class: "chat-code-source",
                    role: current.as_ref().map(|_| "button"),
                    tabindex: current.as_ref().map(|_| 0),
                    "aria-label": current.as_ref().map(|_| tr("Открыть редактор блока кода")),
                    onclick: {
                        let initial = current.as_ref().map(|_| saved_text.to_owned());
                        move |_| {
                            if let Some(text) = &initial {
                                draft.set(text.clone());
                                compare.set(None);
                                editor.set(true);
                            }
                        }
                    },
                    onkeydown: {
                        let initial = current.as_ref().map(|_| saved_text.to_owned());
                        move |event: KeyboardEvent| {
                            if (event.key() == Key::Enter || event.key() == Key::Character(" ".into()))
                                && let Some(text) = &initial
                            {
                                event.prevent_default();
                                draft.set(text.clone());
                                compare.set(None);
                                editor.set(true);
                            }
                        }
                    },
                    Highlight { code: saved_text.to_owned(), language: block.language.clone(), numbered: false }
                }
                }
            }
            if proposal.is_some() { p { class: "chat-code-hint", {tr("ИИ предложил новую версию. Ваш код не изменён.")} } }
            if download.read().is_some() {
                div { class: "chat-code-editor chat-code-editor-controls",
                    label { class: "field", {tr("Имя файла")}, input { "aria-label": tr("Имя файла кода"), value: "{filename}", oninput: move |event| filename.set(event.value()) } }
                    button { class: "button", disabled: *export_busy.read(), onclick: move |_| {
                        if *export_busy.peek() { return; }
                        let name = filename.peek().clone();
                        let Some(text) = download.peek().clone() else { return; };
                        export_busy.set(true);
                        spawn(async move {
                            let result = services::runtime::blocking(move || code_blocks::download(&name, &text)).await;
                            export_busy.set(false);
                            match result {
                                Ok(path) => { state.write().notice = Some(format!("Сохранено: {}", path.display())); download.set(None); failure.set(String::new()); }
                                Err(error) => failure.set(error.to_string()),
                            }
                        });
                    }, {tr("Сохранить файл")} }
                    button { class: "button", disabled: *export_busy.read(), onclick: move |_| download.set(None), {tr("Отмена экспорта")} }
                }
            }
            if !failure.read().is_empty() { p { class: "chat-code-hint danger", role: "alert", {tr(&failure.read()).to_owned()} } }
            if running || outcome.is_some() {
                div { class: "chat-code-result", role: "status",
                    if running {
                        strong { {tr("Выполняется…")} }
                        button { class: "button", onclick: move |_| { if let Some(token) = token.peek().as_ref() { token.cancel(); } }, {tr("Остановить")} }
                        if !live_output.read().0.is_empty() {
                            small { "stdout" }
                            pre { "{String::from_utf8_lossy(&live_output.read().0)}" }
                        }
                        if !live_output.read().1.is_empty() {
                            small { "stderr" }
                            pre { "{String::from_utf8_lossy(&live_output.read().1)}" }
                        }
                    } else if let Some(run) = outcome {
                        strong { class: "chat-code-result-status", { tr(match run.output.status {
                            Status::Done => "Завершено", Status::Error => "Ошибка", Status::Stopped => "Остановлено", Status::Limit => "Превышен лимит",
                        }) } }
                        if let Termination::Exited(code) = run.output.termination {
                            small { " · " {tr("код завершения")} " {code}" }
                        }
                        if !output_matches { small { " · " {tr("результат предыдущей версии")} } }
                        if !run.output.text.is_empty() { pre { "{run.output.text}" } }
                    }
                }
            }
            }
        }
    }
}

#[component]
fn History(
    identity: Identity,
    draft: String,
    onapply: EventHandler<String>,
) -> Element {
    let state = use_context::<Signal<AppState>>();
    let mut selected = use_signal(|| 0usize);
    let versions = use_resource(move || {
        let identity = identity.clone();
        async move {
            let store = state::store(state)?;
            services::runtime::blocking(move || {
                code_blocks::history(&store, &identity)
            })
            .await
        }
    });
    let data = versions.read();
    let rows = match &*data {
        None => {
            return rsx! {p {role:"status",{tr("Загрузка…")}}};
        }
        Some(Err(error)) => {
            return rsx! {p {role:"alert","{error}"}};
        }
        Some(Ok(rows)) => rows,
    };
    let Some(row) = rows.get(selected()) else {
        return rsx! {p {{tr("Предыдущих версий нет")}}};
    };
    let content = row.text.clone();
    rsx! {
        div {class:"snippet-history",
            for (index,version) in rows.iter().enumerate() {
                button {class:"button", "aria-pressed":selected()==index,
                    onclick: move |_|selected.set(index), "v{version.version}"}
            }
            button {class:"button primary", disabled:row.text == draft,
                onclick:move |_|onapply.call(content.clone()), {tr("Восстановить в редакторе")} }
        }
        Diff {before:draft.clone(),after:row.text.clone()}
    }
}

fn sync_scroll(id: &str) {
    let id = serde_json::to_string(id).unwrap_or_default();
    document::eval(&format!(
        "const field=document.getElementById({id});const mirror=field?.previousElementSibling;if(mirror){{mirror.scrollTop=field.scrollTop;mirror.scrollLeft=field.scrollLeft;}}"
    ));
}

fn jump_to(id: &str, line: usize) {
    let id = serde_json::to_string(id).unwrap_or_default();
    document::eval(&format!(
        r#"const field=document.getElementById({id});if(field){{ const rows=field.value.split('\n');const row=Math.min({line},rows.length)-1; if(row>=0){{ const start=rows.slice(0,row).reduce((sum,text)=>sum+text.length+1,0);field.focus();field.setSelectionRange(start,start+rows[row].length);field.scrollTop=Math.max(0,(row-2)*parseFloat(getComputedStyle(field).lineHeight)); }} }}"#
    ));
}

#[component]
pub(crate) fn Diff(
    before: String,
    after: String,
) -> Element {
    // A changed region needs only two DOM text nodes, even in a newline-heavy file.
    let mut old = before.split('\n');
    let mut new = after.split('\n');
    let mut first = 1;
    while let (Some(a), Some(b)) =
        (old.clone().next(), new.clone().next())
    {
        if a != b {
            break;
        }
        first += 1;
        old.next();
        new.next();
    }
    while let (Some(a), Some(b)) =
        (old.clone().next_back(), new.clone().next_back())
    {
        if a != b {
            break;
        }
        old.next_back();
        new.next_back();
    }
    let removed =
        old.fold(String::new(), |mut output, line| {
            output.push_str("− ");
            output.push_str(line);
            output.push('\n');
            output
        });
    let added =
        new.fold(String::new(), |mut output, line| {
            output.push_str("+ ");
            output.push_str(line);
            output.push('\n');
            output
        });
    rsx! {
        div { class: "chat-code-diff", "aria-label": tr("Сравнение версий"),
            if before == after { p { {tr("Нет изменений")} } }
            else {
                p { {tr("Изменения со строки")} " {first}" }
                pre {
                    if !removed.is_empty() {span { class: "code-diff-del", "{removed}" }}
                    if !added.is_empty() {span { class: "code-diff-add", "{added}" }}
                }
            }
        }
    }
}

#[component]
fn Highlight(
    code: String,
    language: String,
    numbered: bool,
) -> Element {
    let style = Language::from_label(&language).is_some();
    rsx! {
        for (index, line) in code.split('\n').enumerate() {
            span { class: "chat-code-line",
                if numbered { span { class: "chat-code-number", "{index + 1}" } }
                span { class: "chat-code-tokens",
                    if style { for (kind, token) in syntax(line) { span { class: kind, "{token}" } } }
                    else { "{line}" }
                    if line.is_empty() { " " }
                }
            }
        }
    }
}

fn syntax(mut line: &str) -> Vec<(&'static str, &str)> {
    let mut tokens = Vec::new();
    while let Some(first) = line.chars().next() {
        let (kind, length) = if line.starts_with("//") {
            ("code-comment", line.len())
        } else if first == '"' {
            let mut escaped = false;
            let last = line
                .char_indices()
                .skip(1)
                .find_map(|(i, ch)| {
                    let end = ch == '"' && !escaped;
                    escaped = ch == '\\' && !escaped;
                    end.then_some(i + 1)
                })
                .unwrap_or(line.len());
            ("code-string", last)
        } else if first.is_ascii_digit() {
            (
                "code-number",
                line.find(|ch: char| {
                    !ch.is_ascii_digit() && ch != '.'
                })
                .unwrap_or(line.len()),
            )
        } else if first.is_alphabetic() || first == '_' {
            let length = line
                .find(|ch: char| {
                    !ch.is_alphanumeric() && ch != '_'
                })
                .unwrap_or(line.len());
            let kind = if matches!(
                &line[..length],
                "let"
                    | "fn"
                    | "mut"
                    | "if"
                    | "else"
                    | "for"
                    | "while"
                    | "loop"
                    | "in"
                    | "return"
                    | "match"
                    | "pub"
                    | "struct"
                    | "use"
                    | "impl"
                    | "true"
                    | "false"
                    | "break"
                    | "continue"
                    | "const"
            ) {
                "code-keyword"
            } else {
                ""
            };
            (kind, length)
        } else {
            ("", first.len_utf8())
        };
        tokens.push((kind, &line[..length]));
        line = &line[length..];
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::work_block;

    #[test]
    fn only_the_exact_heading_starts_a_work_block() {
        assert_eq!(
            work_block("### Ход работы\n\nшаг"),
            Some(("Ход работы", "шаг"))
        );
        assert_eq!(
            work_block(
                "### Ход работы · размышления\r\nшаг"
            ),
            Some(("Размышления", "шаг"))
        );
        for source in [
            "### Ход работы над проектом\n\nОтвет",
            "### Ход работы",
            "Ответ",
        ] {
            assert_eq!(
                work_block(source),
                None,
                "{source}"
            );
        }
    }
}
