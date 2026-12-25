// Описание: Рабочая область Canvas с локальным сохранением и предпросмотром.
use super::drawing::build_drawing;
use crate::app::i18n::tr;
use crate::{
    app::{
        shared::{
            icons, popover::build_popover,
            select::build_select,
        },
        state::{self, AppState},
    },
    services::{
        self,
        canvases::{self, Document},
    },
};
use dioxus::prelude::*;

// Таблица хранится как TSV в текстовом Canvas, совместимом с прежними версиями.
const TABLE_VIEW: &str = "canvas_table_view";
const KINDS: [(&str, &str, &str); 6] = [
    ("text", "Текст / Markdown", "Текст Markdown"),
    ("table", "Таблица", "Таблица · TSV"),
    ("code", "Код", "Исходный код"),
    ("web", "HTML-сайт", "Исходный HTML"),
    ("site", "Веб-сайт (HTTPS)", "Адрес сайта"),
    ("drawing", "Рисунок", "Холст"),
];

fn canvas_kind(document: &Document) -> &str {
    if document.kind == "text"
        && document
            .extra
            .get(TABLE_VIEW)
            .and_then(|value| value.as_bool())
            == Some(true)
    {
        "table"
    } else {
        &document.kind
    }
}

fn canvas_kind_icon(kind: &str) -> &'static str {
    match kind {
        "table" => "table_chart",
        "code" => "code",
        "web" => "language",
        "site" => "public",
        "drawing" => "draw",
        _ => "description",
    }
}

fn code_extension(language: Option<&str>) -> &'static str {
    match language
        .unwrap_or("rhai")
        .to_ascii_lowercase()
        .as_str()
    {
        "rust" | "rs" => "rs",
        "python" | "py" => "py",
        "javascript" | "js" => "js",
        "typescript" | "ts" => "ts",
        "html" => "html",
        "css" => "css",
        "json" => "json",
        "sql" => "sql",
        "bash" | "sh" | "shell" => "sh",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "c" => "c",
        "cpp" | "c++" => "cpp",
        "go" => "go",
        _ => "rhai",
    }
}

fn canvas_export_formats(
    kind: &str,
    language: Option<&str>,
) -> Vec<&'static str> {
    let mut out = match kind {
        "table" => vec!["csv", "tsv", "xlsx", "md", "txt"],
        "web" => vec!["html", "txt", "md"],
        "code" => {
            vec![code_extension(language), "txt", "md"]
        }
        _ => vec!["md", "txt", "html", "docx", "xlsx"],
    };
    out.dedup();
    out
}

fn set_canvas_kind(document: &mut Document, kind: String) {
    if kind == "table" {
        document.kind = "text".into();
        document
            .extra
            .insert(TABLE_VIEW.into(), true.into());
    } else {
        document.kind = kind;
        document.extra.remove(TABLE_VIEW);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum View {
    Edit,
    Split,
    Preview,
    Changes,
}

impl View {
    fn name(self) -> &'static str {
        match self {
            Self::Edit => "edit",
            Self::Split => "split",
            Self::Preview => "preview",
            Self::Changes => "changes",
        }
    }
}

fn new_document(state: Signal<AppState>) -> Document {
    Document {
        kind: "text".into(),
        chat_id: state.peek().active,
        ..Default::default()
    }
}

#[derive(Clone, Copy, Default)]
struct SaveVersion {
    document: u64,
    edits: u64,
}

impl SaveVersion {
    fn apply_saved(
        self,
        active: Self,
        current: &mut Document,
        saved: Document,
    ) -> Option<bool> {
        if self.document != active.document {
            return None;
        }
        // A first save assigns an ID even if the draft has since changed.
        current.id = saved.id;
        current.updated_at = saved.updated_at;
        Some(self.edits == active.edits)
    }
}

fn insert_markup(
    prefix: &'static str,
    suffix: &'static str,
) {
    let prefix = serde_json::to_string(prefix).unwrap();
    let suffix = serde_json::to_string(suffix).unwrap();
    // Используем нативную вставку для истории Undo и запасной путь для старых WebView.
    document::eval(&format!(
        r#"
        const field = document.getElementById('canvas-content');
        if (!field || field.closest('[hidden], [inert]')) return;
        const start = field.selectionStart, end = field.selectionEnd;
        const prefix = {prefix}, suffix = {suffix};
        const text = prefix + field.value.slice(start, end) + suffix;
        field.focus({{preventScroll: true}});
        field.setSelectionRange(start, end);
        if (!document.execCommand('insertText', false, text)) {{
            field.setRangeText(text, start, end, 'end');
            field.dispatchEvent(new Event('input', {{bubbles: true}}));
        }}
        field.setSelectionRange(start + prefix.length, end + prefix.length);
    "#
    ));
}

/// Редактирует документы Canvas с защитой несохранённых изменений.
#[component]
pub fn build_canvas_dialog() -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut docs = use_signal(Vec::<Document>::new);
    let mut current = use_signal(|| {
        state
            .peek()
            .canvas_import
            .clone()
            .unwrap_or_else(|| new_document(state))
    });
    let imported =
        use_hook(|| state.peek().canvas_import.is_some());
    let mut baseline =
        use_signal(|| current.peek().content.clone());
    let mut revision = use_signal(|| 0u64);
    let mut status = use_signal(String::new);
    let mut dirty = use_signal(|| imported);
    let mut pending = use_signal(|| None::<Document>);
    let mut deleting = use_signal(|| false);
    let mut editor_session = use_signal(|| 0u64);
    let mut save_version = use_signal(SaveVersion::default);
    let mut saving = use_signal(|| false);
    let mut removing = use_signal(|| false);
    let mut actions = use_signal(|| false);
    let mut view = use_signal(|| View::Edit);
    let mut focus_target = use_signal(|| imported);
    let mut wrap_source = use_signal(|| false);
    use_effect(move || {
        state.write().unsaved = *dirty.read()
    });
    use_drop(move || {
        let mut app = state.write();
        app.unsaved = false;
        app.watching_canvas = None;
    });
    let mut open_document = move |next: Document| {
        baseline.set(next.content.clone());
        current.set(next);
        save_version.write().document += 1;
        editor_session += 1;
        view.set(View::Edit);
        dirty.set(false);
        status.set(String::new());
        deleting.set(false);
    };
    let mut choose_document = move |next| {
        deleting.set(false);
        if *dirty.peek() {
            pending.set(Some(next));
        } else {
            open_document(next);
        }
    };
    let mut target =
        use_signal(|| state.peek().canvas_target.clone());
    use_effect(move || {
        if imported {
            state.write().canvas_import = None;
        }
        let next_target =
            state.read().canvas_target.clone();
        if let Some(next_target) = next_target {
            target.set(Some(next_target));
            revision += 1;
            state.write().canvas_target = None;
        }
    });
    let running = use_memo(move || state.read().busy);
    // Пока ИИ выполняет запрос, обновляем список и открытый Canvas в реальном времени.
    use_effect(move || {
        if !running() {
            return;
        }
        spawn(async move {
            while state.peek().busy {
                tokio::time::sleep(
                    std::time::Duration::from_millis(1200),
                )
                .await;
                if state.peek().busy {
                    revision += 1;
                }
            }
            revision += 1;
        });
    });
    let _load = use_resource(move || {
        let _revision = *revision.read();
        let requested = target.peek().clone();
        async move {
            let result = async {
                let store = state::store(state)?;
                let documents =
                    services::runtime::blocking(
                        move || {
                            canvases::list_documents(&store)
                        },
                    )
                    .await?;
                if let Some(id) = requested {
                    target.set(None);
                    if let Some(next) = documents
                        .iter()
                        .find(|doc| doc.id == id)
                    {
                        focus_target.set(true);
                        choose_document(next.clone());
                    } else {
                        status.set(
                            "Документ Canvas не найден"
                                .into(),
                        );
                    }
                } else if !*dirty.peek() {
                    let active_id =
                        current.peek().id.clone();
                    if !active_id.is_empty()
                        && let Some(fresh) = documents
                            .iter()
                            .find(|doc| doc.id == active_id)
                        && (fresh.content
                            != current.peek().content
                            || fresh.title
                                != current.peek().title
                            || fresh.kind
                                != current.peek().kind
                            || fresh.extra
                                != current.peek().extra)
                    {
                        baseline.set(fresh.content.clone());
                        current.set(fresh.clone());
                        status.set(
                            "Canvas обновлён ИИ".into(),
                        );
                    }
                }
                docs.set(documents);
                Ok(())
            }
            .await;
            state::report(state, result);
        }
    });
    use_effect(move || {
        if *focus_target.read() {
            focus_target.set(false);
            document::eval(
                r#"
                await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
                const editor = document.querySelector('.dialog-canvas #canvas-content');
                if (editor && !editor.closest('[inert], [hidden]')) editor.focus({preventScroll:true});
                "#,
            );
        }
    });
    let mut mark_dirty = move || {
        save_version.write().edits += 1;
        dirty.set(true);
        status.set(String::new());
    };
    let document = current.read().clone();
    let kind = canvas_kind(&document);
    let drawing = kind == "drawing";
    let can_toggle_wrap =
        matches!(kind, "code" | "web" | "table");
    let wraps = !can_toggle_wrap || *wrap_source.read();
    let can_preview = matches!(
        kind,
        "text" | "table" | "web" | "site" | "code"
    );
    let can_delete = !document.id.is_empty();
    let active_view = if can_preview
        || (!drawing && *view.read() == View::Changes)
    {
        *view.read()
    } else {
        View::Edit
    };
    let session = *editor_session.read();
    let source_label = KINDS
        .iter()
        .find(|(id, _, _)| *id == kind)
        .map_or("Текст", |(_, _, label)| *label);
    let placeholder = match kind {
        "table" => {
            "Вставьте данные из таблицы или начните с первой ячейки…"
        }
        "web" => {
            tr("Введите HTML, встроенные CSS и JavaScript…")
        }
        "site" => "https://example.org",
        "code" => tr("Введите код…"),
        _ => tr("Начните писать…"),
    };
    let busy = *saving.read() || *removing.read();
    let state_label = if busy {
        tr("Подождите…")
    } else if *dirty.read() {
        tr("Есть несохранённые изменения")
    } else if can_delete {
        tr("Сохранено на устройстве")
    } else {
        tr("Новый документ")
    };
    let app = state.read();
    if let Some((key, text)) = &app.canvas_preview
        && app.watching_canvas == Some(*key)
        && app.active_request == Some(*key)
        && !*dirty.read()
    {
        return rsx! {
            style { {include_str!("workbench.css")} }
            section { class:"canvas-live",
                strong { {tr("Пишу в Canvas")} }
                pre { "{text}" }
            }
        };
    }
    rsx! {
        style { {include_str!("workbench.css")} }
        div {
            class: "canvas-workbench",
            onmounted: move |_| { document::eval(include_str!("shortcuts.js")); },
            inert: if *removing.read() { Some("") } else { None },
            aside { class: "canvas-sidebar", "aria-label": tr("Список Canvas"),
                div { class: "canvas-sidebar-head",
                    button {
                        class: "canvas-tool canvas-new",
                        title: tr("Новый Canvas"),
                        "aria-label": tr("Новый Canvas"),
                        onclick: move |_| choose_document(new_document(state)),
                        icons::build_icon { name: "add" }
                        span { {tr("Новый Canvas")} }
                    }
                }
                div { class: "canvas-sidebar-label",
                    span { {tr("Все Canvas")} }
                    span { class: "canvas-sidebar-count", "{docs.read().len()}" }
                }
                nav { class: "canvas-list", "aria-label": tr("Документы Canvas"),
                    if document.id.is_empty() {
                        button {
                            class: "canvas-item",
                            "data-active": "true",
                            "aria-current": "true",
                            onclick: move |_| {},
                            icons::build_icon { name: canvas_kind_icon(kind) }
                            span { class: "canvas-item-title",
                                if document.title.trim().is_empty() {
                                    {tr("Новый документ")}
                                } else {
                                    "{document.title}"
                                }
                            }
                        }
                    }
                    for doc in docs.read().iter().cloned() {
                        {
                            let doc_id = doc.id.clone();
                            let active = !document.id.is_empty() && doc_id == document.id;
                            let item_title = if doc.title.trim().is_empty() {
                                tr("Без названия").to_owned()
                            } else {
                                doc.title.clone()
                            };
                            let item_icon = canvas_kind_icon(canvas_kind(&doc));
                            rsx! {
                                button {
                                    key: "{doc_id}",
                                    class: "canvas-item",
                                    "data-active": active,
                                    "aria-current": if active { Some("true") } else { None },
                                    title: "{item_title}",
                                    onclick: move |_| {
                                        if doc.id == current.peek().id { return; }
                                        choose_document(doc.clone());
                                    },
                                    icons::build_icon { name: item_icon }
                                    span { class: "canvas-item-title", "{item_title}" }
                                }
                            }
                        }
                    }
                    if docs.read().is_empty() && !document.id.is_empty() {
                        p { class: "canvas-list-empty", {tr("Сохранённых Canvas пока нет")} }
                    }
                }
            }
            div { class: "canvas-main",
                header { class: "canvas-header",
                    div { class: "canvas-titlebar",
                    input {
                        id: "canvas-title",
                        class: "canvas-title-input",
                        "aria-label": tr("Название"),
                        placeholder: "Без названия",
                        value: "{document.title}",
                        oninput: move |e| {
                            current.write().title = e.value();
                            mark_dirty();
                        },
                    }
                    build_select {
                        id: "canvas-kind",
                        label: tr("Вид Canvas"),
                        value: kind.to_owned(),
                        options: KINDS.iter().map(|(id, name, _)| ((*id).into(), tr(name).into())).collect::<Vec<_>>(),
                        onchange: move |kind: String| {
                            if canvas_kind(&current.peek()) == kind { return; }
                            set_canvas_kind(&mut current.write(), kind);
                            editor_session += 1;
                            view.set(View::Edit);
                            mark_dirty();
                        },
                    }
                    div { class: "canvas-actions",
                        if !drawing || can_delete {
                            button {
                                id: "canvas-actions-trigger",
                                class: "canvas-tool",
                                "aria-label": tr("Действия Canvas"),
                                title: tr("Действия Canvas"),
                                "aria-haspopup": "menu",
                                "aria-expanded": *actions.read(),
                                "aria-controls": "canvas-actions-menu",
                                onclick: move |_| { actions.toggle(); },
                                icons::build_icon { name: "more_horiz" }
                            }
                            if *actions.read() {
                                build_popover {
                                    id: "canvas-actions-menu",
                                    anchor: "canvas-actions-trigger",
                                    onclose: move |_| actions.set(false),
                                    if !drawing {
                                        for format in canvas_export_formats(
                                            kind,
                                            document.extra.get("language").and_then(|v| v.as_str()),
                                        ) {
                                            button {
                                                class: "popup-item",
                                                role: "menuitem",
                                                onclick: move |_| {
                                                    actions.set(false);
                                                    document::eval("document.getElementById('canvas-actions-trigger')?.focus({preventScroll:true});");
                                                    let document = current.peek().clone();
                                                    spawn(async move {
                                                        let result = services::runtime::blocking(move || {
                                                            if matches!(format, "docx" | "xlsx") {
                                                                services::office::save(&document.title, &document.content, format)
                                                            } else {
                                                                services::exports::save_canvas_file(&document.title, &document.content, format)
                                                            }
                                                        }).await;
                                                        match result {
                                                            Ok(path) if *editor_session.peek() == session => {
                                                                status.set(format!("Файл сохранён: {}", path.display()));
                                                            }
                                                            Ok(_) => {},
                                                            Err(error) => state::report(state, Err(error)),
                                                        }
                                                    });
                                                },
                                                icons::build_icon { name: "download" }
                                                "Экспорт .{format}"
                                            }
                                        }
                                    }
                                    if can_delete {
                                        button {
                                            class: "popup-item canvas-delete-action",
                                            role: "menuitem",
                                            onclick: move |_| {
                                                actions.set(false);
                                                pending.set(None);
                                                deleting.set(true);
                                            },
                                            icons::build_icon { name: "delete_outline" }
                                            "Удалить Canvas"
                                        }
                                    }
                                }
                            }
                        }
                        button {
                            class: "button primary canvas-save",
                            title: tr("Сохранить (Ctrl/⌘+S)"),
                            "aria-keyshortcuts": "Control+S Meta+S",
                            disabled: busy,
                            onclick: move |_| {
                                if *saving.peek() || *removing.peek() { return; }
                                let started = *save_version.peek();
                                let value = current.peek().clone();
                                let store = state::store(state);
                                saving.set(true);
                                spawn(async move {
                                    let result = async {
                                        let store = store?;
                                        let saved = services::runtime::blocking(move || canvases::save_document(&store, value)).await?;
                                        let active = *save_version.peek();
                                        if started.document == active.document {
                                            baseline.set(saved.content.clone());
                                        }
                                        if started.apply_saved(active, &mut current.write(), saved) == Some(true) {
                                            dirty.set(false);
                                            state.write().unsaved = false;
                                            pending.set(None);
                                            status.set("Canvas сохранён".into());
                                        }
                                        revision += 1;
                                        Ok(())
                                    }.await;
                                    saving.set(false);
                                    state::report(state, result);
                                });
                            },
                            {tr("Сохранить")}
                        }
                    }
                }
            }
            if pending.read().is_some() {
                div { class: "canvas-guard", role: "alert",
                    p { {tr("Есть несохранённые изменения. Переключить документ?")} }
                    div { class: "canvas-guard-actions",
                        button {
                            class: "button danger",
                            onclick: move |_| {
                                let next = pending.write().take();
                                if let Some(next) = next { open_document(next); }
                            },
                            {tr("Отбросить изменения")}
                        }
                        button {
                            class: "button",
                            onclick: move |_| pending.set(None),
                            {tr("Продолжить редактирование")}
                        }
                    }
                }
            }
            if *deleting.read() {
                div { class: "canvas-guard", role: "alert",
                    p { "Удалить этот Canvas вместе с несохранёнными изменениями?" }
                    div { class: "canvas-guard-actions",
                        button { class: "button", onclick: move |_| deleting.set(false), {tr("Отмена")} }
                        button {
                            class: "button danger",
                            disabled: busy,
                            onclick: move |_| {
                                if *saving.peek() || *removing.peek() { return; }
                                let id = current.peek().id.clone();
                                removing.set(true);
                                spawn(async move {
                                    let result = async {
                                        let store = state::store(state)?;
                                        services::runtime::blocking(move || canvases::delete_document(&store, &id)).await?;
                                        pending.set(None);
                                        open_document(new_document(state));
                                        revision += 1;
                                        status.set("Canvas удалён".into());
                                        Ok(())
                                    }.await;
                                    removing.set(false);
                                    state::report(state, result);
                                });
                            },
                            "Подтвердить удаление Canvas"
                        }
                    }
                }
            }
            div { class: "canvas-artifact",
                if !drawing {
                    div { class: "canvas-toolbar",
                        div { class: "canvas-views", role: "group", "aria-label": tr("Режим просмотра Canvas"),
                            for (choice, label) in [
                                (View::Edit, "Редактор"), (View::Split, "Рядом"),
                                (View::Preview, "Предпросмотр"), (View::Changes, "Изменения")
                            ].into_iter().filter(|(choice, _)| can_preview || matches!(choice, View::Edit | View::Changes)) {
                                button {
                                    class: "canvas-view",
                                    "aria-pressed": active_view == choice,
                                    onclick: move |_| view.set(choice),
                                    {tr(label)}
                                }
                            }
                        }
                    }
                }
                if drawing {
                    build_drawing {
                        key: "{session}",
                        strokes: document.extra.get("strokes").cloned(),
                        size: document.extra.get("drawing_size").cloned(),
                        status,
                        onchange: move |(strokes, size)| {
                            if *editor_session.peek() != session { return; }
                            let mut value = current.write();
                            value.extra.insert("strokes".into(), strokes);
                            value.extra.insert("drawing_size".into(), size);
                            mark_dirty();
                        },
                    }
                } else {
                    div { class: "canvas-panes", "data-view": active_view.name(),
                        section { class: "canvas-pane canvas-source", "aria-label": tr("Редактор Canvas"),
                            hidden: matches!(active_view, View::Preview | View::Changes),
                            div { class: "canvas-pane-heading",
                                span { {tr(source_label)} }
                                div { class: "canvas-source-tools",
                                    for (command, icon, label) in [("undo", "↶", "Отменить правку"), ("redo", "↷", "Повторить правку")] {
                                        button {
                                            class: "canvas-tool", title: tr(label), "aria-label": tr(label),
                                            onclick: move |_| {
                                                document::eval(&format!("const field = document.getElementById('canvas-content'); if (field && !field.closest('[hidden], [inert]')) {{ field.focus(); document.execCommand('{command}'); }}"));
                                            },
                                            span { class: "canvas-history-icon", "aria-hidden": "true", "{icon}" }
                                        }
                                    }
                                    button {
                                        class: "canvas-tool",
                                        title: tr("Копировать содержимое Canvas"),
                                        "aria-label": tr("Копировать содержимое Canvas"),
                                        onclick: move |_| {
                                            let text = current.peek().content.clone();
                                            let encoded = serde_json::to_string(&text).unwrap_or_else(|_| "\"\"".into());
                                            spawn(async move {
                                                let ok = document::eval(&format!(
                                                    r#"const text={encoded};try{{if(navigator.clipboard){{await navigator.clipboard.writeText(text);return true;}}}}catch(_){{}}const item=document.createElement('textarea');item.value=text;item.style.position='fixed';item.style.left='-10000px';document.body.appendChild(item);const from=document.activeElement;item.select();const ok=document.execCommand('copy');item.remove();from?.focus();return ok;"#
                                                )).await.and_then(|v| v.as_bool().ok_or_else(|| dioxus::document::EvalError::Communication("copy".into()))).unwrap_or(false);
                                                status.set(if ok { "Скопировано в буфер обмена" } else { "Не удалось скопировать" }.into());
                                            });
                                        },
                                        icons::build_icon { name: "content_copy" }
                                    }
                                    button {
                                        class: "canvas-tool", title: tr("Добавить выделенный фрагмент в черновик чата"),
                                        onclick: move |_| {
                                            let chat = state.peek().active;
                                            let edits = save_version.peek().edits;
                                            spawn(async move {
                                                let result = document::eval(r#"
                                                    const field = document.getElementById('canvas-content');
                                                    return field?.value.slice(field.selectionStart, field.selectionEnd);
                                                "#).await;
                                                if session != *editor_session.peek() || edits != save_version.peek().edits
                                                    || state.peek().active != chat { return; }
                                                let Ok(serde_json::Value::String(text)) = result else {
                                                    status.set("Не удалось получить выделение".into());
                                                    return;
                                                };
                                                if text.trim().is_empty() {
                                                    status.set("Выделите фрагмент в редакторе".into());
                                                    return;
                                                }
                                                let mut app = state.write();
                                                if !app.draft.text.is_empty() { app.draft.text.push_str("\n\n"); }
                                                app.draft.text.push_str(&format!("Фрагмент Canvas «{}»:\n{text}\n\n", current.peek().title));
                                                status.set("Фрагмент добавлен в черновик чата".into());
                                            });
                                        },
                                        {tr("В черновик чата")}
                                    }
                                }
                                if kind == "text" {
                                    div {
                                        class: "canvas-markup-tools",
                                        role: "group",
                                        "aria-label": tr("Форматирование текста"),
                                        for (icon, label, prefix, suffix, shortcut, keys) in [
                                            ("format_bold", "Жирный текст", "**", "**", "b", "Control+B Meta+B"),
                                            ("format_italic", "Курсив", "*", "*", "i", "Control+I Meta+I"),
                                            ("code", "Моноширинный текст", "`", "`", "", ""),
                                        ] {
                                            button {
                                                class: "canvas-tool canvas-markup-tool",
                                                title: tr(label),
                                                "aria-label": tr(label),
                                                "aria-keyshortcuts": (!keys.is_empty()).then_some(keys),
                                                "data-canvas-shortcut": (!shortcut.is_empty()).then_some(shortcut),
                                                onclick: move |_| insert_markup(prefix, suffix),
                                                if shortcut == "b" {
                                                    strong { "B" }
                                                } else if shortcut == "i" {
                                                    em { "I" }
                                                } else {
                                                    icons::build_icon { name: icon }
                                                }
                                            }
                                        }
                                    }
                                } else if can_toggle_wrap {
                                    div { class: "canvas-source-tools", role: "group", "aria-label": tr("Инструменты редактора"),
                                        if kind == "table" {
                                            button {
                                                class: "canvas-tool canvas-tab",
                                                onclick: move |_| insert_markup("\t", ""),
                                                {tr("Вставить табуляцию")}
                                            }
                                        }
                                        button {
                                            class: "canvas-tool canvas-wrap",
                                            title: tr("Перенос длинных строк"),
                                            "aria-pressed": wraps,
                                            "aria-controls": "canvas-content",
                                            onclick: move |_| wrap_source.toggle(),
                                            {tr("Перенос строк")}
                                        }
                                    }
                                }
                            }
                            textarea {
                                key: "{session}",
                                id: "canvas-content",
                                class: "canvas-content",
                                "aria-label": tr("Содержимое Canvas"),
                                "aria-describedby": if kind == "table" { Some("canvas-table-hint") } else { None },
                                spellcheck: kind == "text",
                                wrap: if wraps { "soft" } else { "off" },
                                placeholder: tr(placeholder),
                                value: "{document.content}",
                                oninput: move |e| {
                                    current.write().content = e.value();
                                    mark_dirty();
                                },
                            }
                            if kind == "table" {
                                p { id: "canvas-table-hint", class: "canvas-pane-hint",
                                    "Табуляция разделяет ячейки, новая строка — строки таблицы."
                                }
                            }
                        }
                        if active_view == View::Changes {
                            section { class: "canvas-pane canvas-changes", "aria-label": tr("Изменения Canvas"),
                                CanvasChanges {
                                    key:"{session}:{revision}",
                                    id:document.id.clone(),
                                    baseline:baseline.read().clone(),
                                    draft:document.content.clone(),
                                    locked:busy || *dirty.read(),
                                    restore:move |text:String| {
                                        if *dirty.peek() || *saving.peek() || *editor_session.peek()!=session {return;}
                                        current.write().content=text;
                                        mark_dirty();
                                        view.set(View::Edit);
                                    }
                                }
                            }
                        } else if active_view != View::Edit {
                            section { class: "canvas-pane canvas-preview", "aria-label": tr("Предпросмотр"),
                                div { class: "canvas-pane-heading", {tr("Предпросмотр")} }
                                if kind == "code" {
                                    crate::app::shared::snippets::Runner {
                                        key:"{session}",
                                        code:document.content.clone(),
                                        label:document.extra.get("language").and_then(|v|v.as_str()).unwrap_or("rhai").to_owned(),
                                        onlanguage:move |label:String| {
                                            if *editor_session.peek() != session {return;}
                                            current.write().extra.insert("language".into(),label.into());
                                            mark_dirty();
                                        }
                                    }
                                } else if (kind == "table" && document.content.is_empty()) || (kind != "table" && document.content.trim().is_empty()) {
                                    div { class: "canvas-empty",
                                        icons::build_icon { name: "description" }
                                        p { {tr("Здесь появится предпросмотр, когда вы добавите содержимое.")} }
                                    }
                                } else if matches!(kind, "web" | "site") {
                                    CanvasWebPreview { key: "{session}", site: kind == "site", content: document.content.clone() }
                                } else if kind == "table" {
                                    CanvasTable { content: document.content.clone() }
                                } else {
                                    div {
                                        class: "canvas-markdown markdown",
                                        tabindex: 0,
                                        role: "region",
                                        "aria-label": tr("Предпросмотр Markdown"),
                                        dangerous_inner_html: crate::app::chat::messages::message::markdown_html(&document.content),
                                    }
                                }
                            }
                        }
                    }
                }
            }
            footer { class: "canvas-footer",
                span { class: "canvas-save-state", "data-dirty": dirty(), "{state_label}" }
                span { class: "canvas-feedback", role: "status", "{status}" }
            }
            }
        }
    }
}

#[component]
fn CanvasTable(content: String) -> Element {
    const ROW_LIMIT: usize = 100;
    const COLUMN_LIMIT: usize = 32;
    let mut source = services::spreadsheets::tsv_rows(
        &content,
        COLUMN_LIMIT,
    );
    let mut clipped = false;
    let rows = source
        .by_ref()
        .take(ROW_LIMIT)
        .map(|(cells, extra_columns)| {
            clipped |= extra_columns;
            cells
        })
        .collect::<Vec<_>>();
    clipped |= source.next().is_some();
    let width =
        rows.iter().map(Vec::len).max().unwrap_or_default();
    rsx! {
        div { class: "canvas-table-scroll", tabindex: 0, role: "region", "aria-label": "Ячейки таблицы",
            table { class: "canvas-table", "aria-label": "Предпросмотр таблицы",
                thead { tr {
                    th { "aria-label": "Номер строки", "#" }
                    for col in 1..=width { th { scope: "col", "{col}" } }
                } }
                tbody {
                    for (index, row) in rows.iter().enumerate() {
                        tr {
                            th { scope: "row", "{index + 1}" }
                            for col in 0..width { td { {row.get(col).map(|cell| cell.as_ref()).unwrap_or_default()} } }
                        }
                    }
                }
            }
        }
        if clipped {
            p { class: "canvas-pane-hint", "Показаны первые {ROW_LIMIT} строк и {COLUMN_LIMIT} столбца. Экспорт не ограничен предпросмотром." }
        }
    }
}

#[component]
fn CanvasWebPreview(
    site: bool,
    content: String,
) -> Element {
    let mut error = use_signal(String::new);
    let address = site.then(|| {
        canvases::site_url(&content)
            .map_err(|error| error.to_string())
    });
    #[cfg(all(target_os = "linux", feature = "desktop"))]
    let preview_button = {
        use super::web_preview::{Preview, Source};
        use dioxus::desktop::wry::WebViewExtUnix;
        use gtk::prelude::*;
        use std::{cell::RefCell, rc::Rc};
        let preview = use_hook(|| {
            Rc::new(RefCell::new(None::<Preview>))
        });
        use_drop({
            let preview = preview.clone();
            move || {
                preview.borrow_mut().take();
            }
        });
        let parent = try_consume_context::<
            dioxus::desktop::DesktopContext,
        >()
        .and_then(|desktop| {
            desktop.webview.webview().toplevel()
        })
        .and_downcast::<gtk::Window>();
        let source = if let Some(address) = &address {
            address.clone().map(Source::Site)
        } else {
            Ok(Source::Local(content))
        };
        let open_preview = move |_| match source
            .clone()
            .and_then(|source| {
                preview.borrow_mut().take();
                Preview::open(source, parent.as_ref())
                    .map_err(|error| error.to_string())
            }) {
            Ok(window) => {
                *preview.borrow_mut() = Some(window);
                error.set(String::new());
            }
            Err(message) => error.set(message),
        };
        rsx! {
            button { class: "button", onclick: open_preview,
                if site { "Открыть сайт в Canvas" } else { "Запустить локальный предпросмотр" }
            }
        }
    };
    #[cfg(not(all(
        target_os = "linux",
        feature = "desktop"
    )))]
    let preview_button = rsx! {};
    rsx! {
        div { class: "canvas-web-actions",
            if let Some(Err(message)) = &address {
                p { role: "status", "{message}" }
            } else {
                {preview_button}
                if let Some(Ok(url)) = address {
                    if cfg!(any(target_os = "linux", target_os = "android", target_os = "windows", target_os = "macos")) {
                        button { class: "button",
                            onclick: move |_| match services::platform_links::open(url.as_str()) {
                                Ok(()) => error.set(String::new()),
                                Err(result) => error.set(format!("Не удалось открыть браузер: {result}")),
                            },
                            "Открыть в системном браузере"
                        }
                    } else {
                        p { "Скопируйте HTTPS-адрес из редактора и откройте его в браузере вручную." }
                    }
                }
                if !cfg!(all(target_os = "linux", feature = "desktop")) {
                    p { "Изолированный просмотр доступен только на Linux Desktop с WebKitGTK. Исходный документ можно редактировать и сохранять на этой платформе." }
                } else if site {
                    p { "Сайт откроется в отдельном окне. Если сайт запретил встраивание или не работает в песочнице, откройте его в системном браузере." }
                } else {
                    p { "Отдельное окно запускает снимок текущего HTML со встроенными CSS и JavaScript. Сеть и доступ к файлам отключены. Чтобы показать изменения, запустите предпросмотр заново." }
                }
                if !error.read().is_empty() {
                    p { role: "status", "{error}" }
                }
            }
        }
    }
}

#[component]
fn CanvasChanges(
    id: String,
    baseline: String,
    draft: String,
    locked: bool,
    restore: EventHandler<String>,
) -> Element {
    let state = use_context::<Signal<AppState>>();
    let mut selected = use_signal(|| 0usize);
    let saved = !id.is_empty();
    let history = use_resource(move || {
        let id = id.clone();
        async move {
            if id.is_empty() {
                return Ok(Vec::new());
            }
            let store = state::store(state)?;
            services::runtime::blocking(move || {
                canvases::text_versions(&store, &id)
            })
            .await
        }
    });
    let data = history.read();
    let versions = data
        .as_ref()
        .and_then(|res| res.as_ref().ok())
        .map(Vec::as_slice)
        .unwrap_or_default();
    let previous = selected()
        .checked_sub(1)
        .and_then(|i| versions.get(i))
        .cloned();
    rsx! {
        div {class:"canvas-pane-heading",
            if !versions.is_empty(){
                div {class:"snippet-history",
                    button {class:"button", "aria-pressed":selected()==0, onclick:move |_|selected.set(0), {tr("Текущее сохранение")}}
                    for i in 1..=versions.len() {
                        button {class:"button", "aria-pressed":selected()==i, onclick:move |_|selected.set(i), "−{i}"}
                    }
                    if let Some(text)=previous.clone(){
                        button {class:"button primary",disabled:locked || text==draft,onclick:move |_|restore.call(text.clone()),
                            if locked {{tr("Сначала сохраните черновик")}} else {{tr("Восстановить текст")}}
                        }
                    }
                }
            } else if saved {{tr("Сравнение с последним сохранением")}} else {{tr("Сравнение с исходным текстом")}}
            if let Some(Err(error))=data.as_ref(){span {role:"alert","{error}"}}
        }
        if let Some(text)=previous{
            crate::app::chat::messages::code_block::Diff {before:draft,after:text}
        } else {
            crate::app::chat::messages::code_block::Diff {before:baseline,after:draft}
        }
    }
}

#[cfg(test)]
#[path = "canvas_tests.rs"]
mod tests;
