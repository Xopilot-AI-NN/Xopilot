// Описание: Рабочая область Canvas с локальным сохранением и предпросмотром.
use super::drawing::build_drawing;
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
const KINDS: [(&str, &str, &str); 5] = [
    ("text", "Текст / Markdown", "Текст Markdown"),
    ("table", "Таблица", "Таблица · TSV"),
    ("code", "Код", "Исходный код"),
    ("web", "HTML-сайт", "Исходный HTML"),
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
}

impl View {
    fn name(self) -> &'static str {
        match self {
            Self::Edit => "edit",
            Self::Split => "split",
            Self::Preview => "preview",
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
    let mut current = use_signal(|| new_document(state));
    let mut revision = use_signal(|| 0u64);
    let mut status = use_signal(String::new);
    let mut dirty = use_signal(|| false);
    let mut pending = use_signal(|| None::<Document>);
    let mut deleting = use_signal(|| false);
    let mut editor_session = use_signal(|| 0u64);
    let mut save_version = use_signal(SaveVersion::default);
    let mut saving = use_signal(|| false);
    let mut removing = use_signal(|| false);
    let mut actions = use_signal(|| false);
    let mut view = use_signal(|| View::Edit);
    use_effect(move || {
        state.write().unsaved = *dirty.read()
    });
    use_drop(move || state.write().unsaved = false);
    let _load = use_resource(move || {
        let _revision = *revision.read();
        async move {
            let result = async {
                let store = state::store(state)?;
                docs.set(
                    services::runtime::blocking(
                        move || {
                            canvases::list_documents(&store)
                        },
                    )
                    .await?,
                );
                Ok(())
            }
            .await;
            state::report(state, result);
        }
    });
    let mut open_document = move |next: Document| {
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
    let mut mark_dirty = move || {
        save_version.write().edits += 1;
        dirty.set(true);
        status.set(String::new());
    };
    let document = current.read().clone();
    let kind = canvas_kind(&document);
    let drawing = kind == "drawing";
    let can_preview =
        matches!(kind, "text" | "table" | "web");
    let can_delete = !document.id.is_empty();
    let active_view = if can_preview {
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
        "web" => "Введите HTML…",
        "code" => "Введите код…",
        _ => "Начните писать…",
    };
    let busy = *saving.read() || *removing.read();
    let state_label = if busy {
        "Подождите…"
    } else if *dirty.read() {
        "Есть несохранённые изменения"
    } else if can_delete {
        "Сохранено на устройстве"
    } else {
        "Новый документ"
    };
    rsx! {
        style { {include_str!("workbench.css")} }
        div {
            class: "canvas-workbench",
            inert: if *removing.read() { Some("") } else { None },
            header { class: "canvas-header",
                div { class: "canvas-library",
                    icons::build_icon { name: "folder_open" }
                    build_select {
                        id: "canvas-document",
                        label: "Документ",
                        value: document.id.clone(),
                        options: std::iter::once((String::new(), "Новый документ".to_owned()))
                            .chain(docs.read().iter().map(|doc| (doc.id.clone(), doc.title.clone())))
                            .collect::<Vec<_>>(),
                        onchange: move |id: String| {
                            if !id.is_empty() && id == current.peek().id { return; }
                            let selected = if id.is_empty() {
                                Some(new_document(state))
                            } else {
                                docs.peek().iter().find(|doc| doc.id == id).cloned()
                            };
                            if let Some(selected) = selected { choose_document(selected); }
                        },
                    }
                    button {
                        class: "canvas-tool canvas-new",
                        title: "Новый Canvas",
                        "aria-label": "Новый Canvas",
                        onclick: move |_| choose_document(new_document(state)),
                        icons::build_icon { name: "add" }
                        span { "Новый" }
                    }
                }
                div { class: "canvas-titlebar",
                    label { class: "canvas-title-field",
                        span { "Название" }
                        input {
                            id: "canvas-title",
                            placeholder: "Без названия",
                            value: "{document.title}",
                            oninput: move |e| {
                                current.write().title = e.value();
                                mark_dirty();
                            },
                        }
                    }
                    div { class: "canvas-actions",
                        if !drawing || can_delete {
                            button {
                                id: "canvas-actions-trigger",
                                class: "canvas-tool",
                                "aria-label": "Действия Canvas",
                                title: "Действия Canvas",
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
                                        for format in ["docx", "xlsx"] {
                                            button {
                                                class: "popup-item",
                                                role: "menuitem",
                                                onclick: move |_| {
                                                    actions.set(false);
                                                    document::eval("document.getElementById('canvas-actions-trigger')?.focus({preventScroll:true});");
                                                    let document = current.peek().clone();
                                                    spawn(async move {
                                                        let result = services::runtime::blocking(move || {
                                                            services::office::save(&document.title, &document.content, format)
                                                        }).await;
                                                        match result {
                                                            Ok(path) if *editor_session.peek() == session => {
                                                                status.set(format!("Документ сохранён: {}", path.display()));
                                                            }
                                                            Ok(_) => {},
                                                            Err(error) => state::report(state, Err(error)),
                                                        }
                                                    });
                                                },
                                                icons::build_icon { name: "download" }
                                                "Экспорт {format}"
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
                                        if started.apply_saved(active, &mut current.write(), saved) == Some(true) {
                                            dirty.set(false);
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
                            "Сохранить"
                        }
                    }
                }
            }
            if pending.read().is_some() {
                div { class: "canvas-guard", role: "alert",
                    p { "Есть несохранённые изменения. Переключить документ?" }
                    div { class: "canvas-guard-actions",
                        button {
                            class: "button danger",
                            onclick: move |_| {
                                let next = pending.write().take();
                                if let Some(next) = next { open_document(next); }
                            },
                            "Отбросить изменения"
                        }
                        button {
                            class: "button",
                            onclick: move |_| pending.set(None),
                            "Продолжить редактирование"
                        }
                    }
                }
            }
            if *deleting.read() {
                div { class: "canvas-guard", role: "alert",
                    p { "Удалить этот Canvas вместе с несохранёнными изменениями?" }
                    div { class: "canvas-guard-actions",
                        button { class: "button", onclick: move |_| deleting.set(false), "Отмена" }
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
                div { class: "canvas-toolbar",
                    div { class: "canvas-format",
                        span { "Вид" }
                        build_select {
                            id: "canvas-kind",
                            label: "Вид Canvas",
                            value: kind.to_owned(),
                            options: KINDS.iter().map(|(id, name, _)| ((*id).into(), (*name).into())).collect::<Vec<_>>(),
                            onchange: move |kind: String| {
                                if canvas_kind(&current.peek()) == kind { return; }
                                set_canvas_kind(&mut current.write(), kind);
                                editor_session += 1;
                                view.set(View::Edit);
                                mark_dirty();
                            },
                        }
                    }
                    if can_preview {
                        div { class: "canvas-views", role: "group", "aria-label": "Режим просмотра Canvas",
                            for (choice, label) in [(View::Edit, "Редактор"), (View::Split, "Рядом"), (View::Preview, "Предпросмотр")] {
                                button {
                                    class: "canvas-view",
                                    "aria-pressed": active_view == choice,
                                    onclick: move |_| view.set(choice),
                                    "{label}"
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
                        section { class: "canvas-pane canvas-source", "aria-label": "Редактор Canvas",
                            hidden: active_view == View::Preview,
                            div { class: "canvas-pane-heading",
                                span { "{source_label}" }
                                if kind == "text" {
                                    div {
                                        class: "canvas-markup-tools",
                                        role: "group",
                                        "aria-label": "Форматирование текста",
                                        for (icon, label, prefix, suffix) in [
                                            ("format_bold", "Жирный текст", "**", "**"),
                                            ("format_italic", "Курсив", "*", "*"),
                                            ("code", "Моноширинный текст", "`", "`"),
                                        ] {
                                            button {
                                                class: "canvas-tool canvas-markup-tool",
                                                title: label,
                                                "aria-label": label,
                                                onclick: move |_| insert_markup(prefix, suffix),
                                                icons::build_icon { name: icon }
                                            }
                                        }
                                    }
                                } else if kind == "table" {
                                    button {
                                        class: "canvas-tool canvas-tab",
                                        onclick: move |_| insert_markup("\t", ""),
                                        "Вставить табуляцию"
                                    }
                                }
                            }
                            textarea {
                                key: "{session}",
                                id: "canvas-content",
                                class: "canvas-content",
                                "aria-label": "Содержимое Canvas",
                                "aria-describedby": if kind == "table" { Some("canvas-table-hint") } else { None },
                                spellcheck: kind == "text",
                                placeholder,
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
                        if active_view != View::Edit {
                            section { class: "canvas-pane canvas-preview", "aria-label": "Предпросмотр",
                                div { class: "canvas-pane-heading", "Предпросмотр" }
                                if (kind == "table" && document.content.is_empty()) || (kind != "table" && document.content.trim().is_empty()) {
                                    div { class: "canvas-empty",
                                        icons::build_icon { name: "description" }
                                        p { "Здесь появится предпросмотр, когда вы добавите содержимое." }
                                    }
                                } else if kind == "web" {
                                    iframe {
                                        class: "canvas-html-preview",
                                        title: "Предпросмотр Canvas",
                                        "sandbox": "",
                                        referrerpolicy: "no-referrer",
                                        srcdoc: format!(
                                            "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:;\">{}",
                                            document.content,
                                        ),
                                    }
                                } else if kind == "table" {
                                    CanvasTable { content: document.content.clone() }
                                } else {
                                    div {
                                        class: "canvas-markdown markdown",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_completion_keeps_newer_edits_and_assigns_first_save_id()
     {
        let started = SaveVersion::default();
        let saved = Document {
            id: "assigned".into(),
            title: "Snapshot".into(),
            kind: "text".into(),
            content: "Old text".into(),
            updated_at: 1.0,
            ..Default::default()
        };
        let mut current = Document {
            title: "New title".into(),
            kind: "drawing".into(),
            content: "New text".into(),
            ..Default::default()
        };
        current.extra.insert(
            "strokes".into(),
            serde_json::json!([[1, 2]]),
        );
        let mut expected = current.clone();
        expected.id = saved.id.clone();
        expected.updated_at = saved.updated_at;
        let active = SaveVersion {
            edits: 1,
            ..started
        };
        assert_eq!(
            started.apply_saved(
                active,
                &mut current,
                saved
            ),
            Some(false)
        );
        assert_eq!(current, expected);
        assert_eq!(
            active.apply_saved(
                active,
                &mut current,
                expected.clone()
            ),
            Some(true)
        );
    }

    #[test]
    fn stale_save_completion_leaves_new_document_session_untouched()
     {
        let started = SaveVersion::default();
        let active = SaveVersion {
            document: 1,
            ..started
        };
        let saved = Document {
            id: "assigned".into(),
            updated_at: 1.0,
            ..Default::default()
        };
        let mut current = Document::default();
        assert_eq!(
            started.apply_saved(
                active,
                &mut current,
                saved
            ),
            None
        );
        assert_eq!(current, Document::default());
    }

    #[test]
    fn table_preview_renders_quoted_fields_and_empty_cells()
    {
        fn fixture() -> Element {
            rsx! { CanvasTable { content: "\t\"a\tb\n\"\"c\"\"\"\t".to_owned() } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert_eq!(html.matches("<tr>").count(), 2);
        assert_eq!(html.matches("<td>").count(), 3);
        assert_eq!(html.matches("<td></td>").count(), 2);
        assert!(html.contains("a\tb\n"));
    }

    #[test]
    fn table_view_round_trips_as_text_without_mutating_content_or_other_metadata()
     {
        let database =
            advanced_xopilot::db::Database::open(
                ":memory:",
                &"a".repeat(64),
            )
            .unwrap();
        let store = services::db::Store::new(database);
        let mut doc = Document {
            title: "Таблица".into(),
            kind: "text".into(),
            content: "А\tБ\n1\t2".into(),
            ..Default::default()
        };
        doc.extra.insert("other".into(), 42.into());
        set_canvas_kind(&mut doc, "table".into());
        canvases::save_document(&store, doc).unwrap();
        let mut saved = canvases::list_documents(&store)
            .unwrap()
            .remove(0);
        assert_eq!(saved.kind, "text");
        assert_eq!(canvas_kind(&saved), "table");
        set_canvas_kind(&mut saved, "web".into());
        assert_eq!(canvas_kind(&saved), "web");
        assert!(!saved.extra.contains_key(TABLE_VIEW));
        assert_eq!(saved.extra["other"], 42);
        assert_eq!(saved.content, "А\tБ\n1\t2");
    }
}
