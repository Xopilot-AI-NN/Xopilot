// Описание: Панель вкладок редактора, перетаскивание, подтверждение сброса и дифф с диском.
use super::super::{code_editor::CodeEditor, file_compare};
use super::bench::{
    Bench, Buffer, BufferContent, Confirm, DiskChange,
};
use super::file_panel::file_name;
use super::layout_queue::{
    EDITOR_WIDTH, select_valid_tabs,
};
use super::panels::WidthControl;
use crate::app::chat::messages::message::markdown_html;
use dioxus::prelude::*;

#[component]
pub(super) fn EditorPanel() -> Element {
    let bench = use_context::<Bench>();
    let locked = bench.state.read().workspace_locked();
    let layout = bench.layout.read();
    let Some(layout) = layout.as_ref() else {
        return rsx! {};
    };
    let mut width = bench.clone();
    let mut split = bench.clone();
    rsx! {
        aside { class: "workbench-editor", "aria-label": "Редактор проекта",
            "data-open": layout.editor_open.to_string(),
            style: "--workbench-editor-width: {layout.editor_width}px",
            WidthControl { label: "Ширина редактора", value: layout.editor_width, limits: EDITOR_WIDTH,
                onchange: move |value| width.change_layout(|layout| layout.editor_width = value),
            }
            if !layout.tabs.is_empty() {
                ul { class: "workbench-tabs", "aria-label": "Открытые файлы",
                    for (index, path) in layout.tabs.iter().enumerate() {
                        EditorTab { key: "{path}", path: path.clone(), active: layout.active.as_ref() == Some(path),
                            can_left: index > 0, can_right: index + 1 < layout.tabs.len(), locked,
                        }
                    }
                }
            }
            ConfirmDiscard {}
            if let Some(path) = layout.active.as_ref() {
                if layout.tabs.len() > 1 {
                    label { class: "workbench-split-select",
                        "Вторая вкладка (чтение)"
                        select {
                            value: layout.secondary.clone().unwrap_or_default(),
                            onchange: move |event| split.change_layout(|layout| {
                                let path = event.value();
                                layout.secondary = layout.tabs.contains(&path).then_some(path);
                                select_valid_tabs(layout);
                            }),
                            option { value: "", selected: layout.secondary.is_none(), "Нет" }
                            for tab in layout.tabs.iter().filter(|tab| *tab != path) {
                                option { key: "{tab}", value: "{tab}", selected: layout.secondary.as_ref() == Some(tab), "{tab}" }
                            }
                        }
                    }
                }
                div { class: "workbench-documents", "data-split": layout.secondary.is_some().to_string(),
                    DocumentPane { path: path.clone(), secondary: false, locked }
                    if let Some(other) = layout.secondary.as_ref() {
                        DocumentPane { path: other.clone(), secondary: true, locked }
                    }
                }
            } else {
                p { class: "workbench-hint", "Откройте файл из дерева или списка недавних." }
            }
        }
    }
}

pub(super) fn move_tab(
    tabs: &mut Vec<String>,
    from: &str,
    at: &str,
) {
    let (Some(from), Some(at)) = (
        tabs.iter().position(|tab| tab == from),
        tabs.iter().position(|tab| tab == at),
    ) else {
        return;
    };
    if from != at {
        let tab = tabs.remove(from);
        tabs.insert(at, tab);
    }
}

#[cfg(test)]
#[test]
fn tab_drop_moves_only_a_tab_from_the_current_project() {
    let mut tabs = ["a.rs", "b.rs", "c.rs"]
        .map(str::to_owned)
        .to_vec();
    move_tab(&mut tabs, "a.rs", "c.rs");
    assert_eq!(tabs, ["b.rs", "c.rs", "a.rs"]);
    move_tab(&mut tabs, "a.rs", "b.rs");
    move_tab(&mut tabs, "another-project.rs", "c.rs");
    assert_eq!(tabs, ["a.rs", "b.rs", "c.rs"]);
}

#[component]
fn EditorTab(
    path: String,
    active: bool,
    can_left: bool,
    can_right: bool,
    locked: bool,
) -> Element {
    let bench = use_context::<Bench>();
    let dirty = bench
        .buffers
        .read()
        .get(&path)
        .is_some_and(Buffer::dirty);
    let name = file_name(&path);
    let marker = if dirty { " •" } else { "" };
    let mut activate = bench.clone();
    let mut left = bench.clone();
    let mut right = bench.clone();
    let mut dragging = bench.dragging;
    let mut dropped = bench.clone();
    let mut close = bench;
    rsx! {
        li { class: "workbench-tab", "data-active": active.to_string(),
            ondragover: move |event| { if dragging.peek().is_some() { event.prevent_default(); } },
            ondrop: { let target = path.clone(); move |event| {
                let source = dragging.peek().clone();
                if let Some(source) = source {
                    event.prevent_default();
                    dragging.set(None);
                    dropped.place_tab(&source, &target);
                }
            } },
            button { class: "workbench-tab-name", r#type: "button", title: format!("{path}{marker}"),
                "aria-label": if dirty { format!("{path}, не сохранён") } else { path.clone() },
                "aria-current": active.to_string(),
                draggable: "true",
                ondragstart: { let path = path.clone(); move |_| dragging.set(Some(path.clone())) },
                ondragend: move |_| dragging.set(None),
                onclick: { let path = path.clone(); move |_| activate.activate(path.clone(), false) },
                {format!("{name}{marker}")}
            }
            button { r#type: "button", title: "Сдвинуть влево", "aria-label": format!("Сдвинуть {path} влево"),
                disabled: !can_left, onclick: { let path = path.clone(); move |_| left.reorder(&path, -1) }, "←" }
            button { r#type: "button", title: "Сдвинуть вправо", "aria-label": format!("Сдвинуть {path} вправо"),
                disabled: !can_right, onclick: { let path = path.clone(); move |_| right.reorder(&path, 1) }, "→" }
            button { r#type: "button", title: "Закрыть", "aria-label": format!("Закрыть {path}"),
                disabled: locked, onclick: move |_| close.discard_action(Confirm::Close(path.clone())), "×" }
        }
    }
}

#[component]
fn ConfirmDiscard() -> Element {
    let mut bench = use_context::<Bench>();
    let mut confirm = bench.confirm;
    let action = confirm.read().clone();
    let Some(action) = action else { return rsx! {} };
    let (path, label) = match &action {
        Confirm::Close(path) => {
            (path, "Закрыть без сохранения")
        }
        Confirm::Reload(path) => {
            (path, "Перечитать с диска")
        }
        Confirm::Replace(path, _) => {
            (path, "Подтвердить замену версии на диске")
        }
    };
    let locked = bench.state.read().workspace_locked();
    rsx! {
        div { class: "workbench-confirm", role: "group", "aria-label": "Подтверждение потери изменений",
            if matches!(action, Confirm::Replace(..)) {
                p { role: "alert", "Заменить показанную версию файла «{path}» черновиком? Если файл снова изменится, сохранение будет отклонено." }
            } else {
                p { role: "alert", "В файле «{path}» есть несохранённые изменения." }
            }
            button { r#type: "button", onclick: move |_| confirm.set(None), "Отмена" }
            button { r#type: "button", disabled: locked, onclick: move |_| bench.run_action(action.clone()), "{label}" }
        }
    }
}

#[component]
fn DocumentPane(
    path: String,
    secondary: bool,
    locked: bool,
) -> Element {
    let bench = use_context::<Bench>();
    let mut preview = use_signal(|| false);
    let buffers = bench.buffers.read();
    let buffer = buffers.get(&path);
    let content =
        buffer.and_then(|buffer| buffer.content.as_ref());
    let loading = buffer
        .is_none_or(|buffer| buffer.loading.is_some());
    let markdown = matches!(content, Some(BufferContent::Text(text)) if text.markdown);
    let show_preview = markdown && *preview.read();
    let dirty = buffer.is_some_and(Buffer::dirty);
    let save = bench.clone();
    let mut reload = bench.clone();
    let mut edit = bench.clone();
    let mut comparison = bench.comparison;
    let show_comparison =
        comparison.read().as_deref() == Some(&path);
    let status_path = path.clone();
    rsx! {
        section { class: "workbench-document", "aria-label": "{path}",
            div { class: "workbench-panel-bar",
                strong { title: "{path}", "{path}" }
                if secondary {
                    small { "Только чтение" }
                } else {
                    if matches!(content, Some(BufferContent::Text(_))) {
                        button { r#type: "button", disabled: locked || loading || !dirty,
                            onclick: { let file = path.clone(); move |_| save.save_with_expected(file.clone(), None) }, "Сохранить" }
                    }
                    button { r#type: "button", disabled: loading || locked,
                        onclick: { let file = path.clone(); move |_| reload.discard_action(Confirm::Reload(file.clone())) },
                        "Перечитать"
                    }
                }
                if markdown {
                    button { r#type: "button", "aria-pressed": show_preview.to_string(),
                        onclick: move |_| { let next = !*preview.peek(); preview.set(next); }, "Markdown" }
                }
            }
            if let Some(error) = buffer.and_then(|buffer| buffer.error.as_ref()) {
                p { class: "workbench-hint", role: "alert", "{error}" }
            }
            if !secondary && let Some(disk) = buffer.and_then(|buffer| buffer.disk.as_ref()) {
                match disk {
                    DiskChange::Unavailable(message) => rsx! {
                        p { class: "workbench-hint", role: "status", "{message} Черновик оставлен в редакторе." }
                    },
                    DiskChange::Changed { text: disk_text, revision } => rsx! {
                        div { class: "workbench-external-change",
                            p { role: "status", "Файл изменён извне. Черновик и версия на диске сохранены отдельно." }
                            button { onclick: move |_| {
                                if show_comparison { comparison.set(None); } else { comparison.set(Some(status_path.clone())); }
                            }, if show_comparison { "Скрыть сравнение" } else { "Сравнить с диском" } }
                            if show_comparison && let Some(BufferContent::Text(text)) = content {
                                pre { class: "workbench-conflict-diff", tabindex: 0, "aria-label": "Различия по строкам", "{file_compare::diff(disk_text, &text.draft)}" }
                                div { class: "workbench-panel-bar",
                                    button { disabled: locked || loading, onclick: { let file = path.clone(); let mut bench = bench.clone(); move |_| bench.merge_disk(&file) }, "Объединить без записи" }
                                    if dirty {
                                        button { disabled: locked || loading, onclick: { let file = path.clone(); let revision = revision.clone(); let mut confirm = bench.confirm; move |_| confirm.set(Some(Confirm::Replace(file.clone(), revision.clone()))) }, "Заменить версию на диске…" }
                                    }
                                }
                            }
                        }
                    },
                }
            }
            if loading {
                p { class: "workbench-hint", role: "status", "Чтение файла…" }
            }
            match content {
                Some(BufferContent::Text(text)) => rsx! {
                    if show_preview {
                        div { class: "markdown workbench-preview", "aria-label": "Предпросмотр Markdown",
                            dangerous_inner_html: markdown_html(&text.draft),
                        }
                    } else {
                        CodeEditor { path: path.clone(), text: text.draft.clone(), epoch: buffer.map_or(0, |item| item.epoch), readonly: secondary || locked || loading,
                            on_edit: move |event| { if !secondary { edit.apply_edit(event); } },
                        }

                    }
                },
                Some(BufferContent::Metadata(bytes)) => rsx! {
                    p { class: "workbench-hint", "Только сведения о файле · {bytes} байт" }
                },
                None => rsx! {},
            }
        }
    }
}
