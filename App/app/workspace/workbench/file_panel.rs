// Описание: Дерево файлов проекта, поиск, создание, переименование и удаление.
use crate::app::i18n::tr;
use super::bench::Bench;
use super::layout_queue::{
    FILE_LIMIT, FILES_WIDTH, RECENT_LIMIT,
};
use super::panels::WidthControl;
use crate::{
    app::state::WorkspaceWrite,
    services::{runtime::blocking, workspace_document},
};
use dioxus::prelude::*;
use std::{collections::BTreeMap, rc::Rc, time::Instant};

#[derive(Clone, Default, PartialEq)]
struct FileTree {
    folders: BTreeMap<String, Rc<FileTree>>,
    files: Vec<String>,
}

impl FileTree {
    fn add(&mut self, path: &str) {
        let mut node = self;
        if let Some(folder) = path.strip_suffix('/') {
            for part in folder.split('/') {
                node = Rc::make_mut(
                    node.folders
                        .entry(part.to_owned())
                        .or_default(),
                );
            }
            return;
        }
        if let Some((parent, _)) = path.rsplit_once('/') {
            for part in parent.split('/') {
                node = Rc::make_mut(
                    node.folders
                        .entry(part.to_owned())
                        .or_default(),
                );
            }
        }
        node.files.push(path.to_owned());
    }
}

pub(super) fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

#[component]
fn TreeRows(
    tree: Rc<FileTree>,
    active: Option<String>,
    parent: String,
) -> Element {
    rsx! {
        ul { class: "workbench-tree",
            for (name, folder) in &tree.folders {
                li { key: "folder:{name}",
                    details { open: true,
                        summary { "{name}" }
                        {
                            let path = join_path(&parent, name);
                            rsx! {
                                TreeActions { path: path.clone(), folder: true }
                                TreeRows { tree: folder.clone(), active: active.clone(), parent: path }
                            }
                        }
                    }
                }
            }
            for path in &tree.files {
                li { key: "file:{path}",
                    FileLink { path: path.clone(), current: active.as_ref() == Some(path), full: false }
                    TreeActions { path: path.clone(), folder: false }
                }
            }
        }
    }
}

#[component]
fn FileLink(
    path: String,
    current: bool,
    full: bool,
) -> Element {
    let mut bench = use_context::<Bench>();
    let label = if full {
        path.clone()
    } else {
        file_name(&path).to_owned()
    };
    rsx! {
        button { class: "workbench-file-link", r#type: "button", title: "{path}",
            "aria-current": current.to_string(),
            onclick: move |_| bench.activate(path.clone(), true),
            "{label}"
        }
    }
}

fn join_path(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}/{name}")
    }
}

#[derive(Clone, PartialEq)]
enum TreeEdit {
    Create(String, bool),
    Rename(String),
    Delete(String),
}

#[component]
fn TreeActions(path: String, folder: bool) -> Element {
    let mut edit =
        use_context::<Signal<Option<TreeEdit>>>();
    let bench = use_context::<Bench>();
    let disabled = edit.read().is_some()
        || bench.state.read().workspace_locked();
    let add_file = path.clone();
    let add_dir = path.clone();
    let rename = path.clone();
    rsx! {
        details { class: "workbench-tree-actions",
            summary { "Действия · {file_name(&path)}" }
            div { class: "row workspaces-actions",
                if folder {
                    button { r#type: "button", disabled, onclick: move |_| edit.set(Some(TreeEdit::Create(add_file.clone(), false))), "Новый файл" }
                    button { r#type: "button", disabled, onclick: move |_| edit.set(Some(TreeEdit::Create(add_dir.clone(), true))), "Новая папка" }
                }
                button { r#type: "button", disabled, onclick: move |_| edit.set(Some(TreeEdit::Rename(rename.clone()))), "Переименовать" }
                button { r#type: "button", disabled, onclick: move |_| edit.set(Some(TreeEdit::Delete(path.clone()))), "Удалить…" }
            }
        }
    }
}

#[component]
pub(super) fn FilePanel() -> Element {
    let bench = use_context::<Bench>();
    let mut query = use_signal(String::new);
    let mut edit = use_context_provider(|| {
        Signal::new(None::<TreeEdit>)
    });
    let mut name = use_signal(String::new);
    let mut error = use_signal(|| None::<String>);
    let revision = use_memo({
        let app = bench.state;
        move || app.read().workspace_files_revision
    });
    use_effect(move || {
        let _ = edit.read();
        name.set(String::new());
        error.set(None);
    });
    let mut files = use_resource({
        let bench = bench.clone();
        move || {
            let _ = revision();
            let root = bench.root();
            async move {
                let started = Instant::now();
                let result = blocking(move || {
                    workspace_document::list_tree(&root?)
                })
                .await;
                if let Ok(files) = &result {
                    tracing::debug!(
                        tree_ms =
                            started.elapsed().as_millis(),
                        files = files.len(),
                        path_bytes = files
                            .iter()
                            .map(String::len)
                            .sum::<usize>(),
                        "Список файлов рабочей области получен"
                    );
                }
                result
            }
        }
    });
    let content = files.read();
    let search = query.read().trim().to_lowercase();
    let layout = bench.layout.read();
    let Some(layout) = layout.as_ref() else {
        return rsx! {};
    };
    let active = layout.active.clone();
    let mut width = bench.clone();
    let worker = bench.clone();
    let app = bench.state.read();
    let blocked = app.workspace_locked()
        || app.workspace_unsaved
        || app.busy;
    let mut modified = Vec::<String>::new();
    for message in app
        .messages
        .iter()
        .rev()
        .filter(|msg| msg.role == "user")
    {
        if let Some(actions) =
            app.action_history.get(&message.id)
        {
            for action in actions.iter().rev() {
                if action.state == "completed"
                    && action.tool == "write_project_file"
                    && let Some(path) =
                        action.arguments["path"].as_str()
                    && !modified
                        .iter()
                        .any(|entry| entry == path)
                    && modified.len() < 8
                {
                    modified.push(path.to_owned());
                }
            }
        }
    }
    drop(app);
    rsx! {
        aside { class: "workbench-files", "aria-label": "Файлы проекта",
            "data-open": layout.files_open.to_string(),
            style: "--workbench-files-width: {layout.files_width}px",
            div { class: "workbench-panel-bar",
                input { r#type: "search", placeholder: "Поиск по имени файла", "aria-label": "Поиск по имени файла",
                    value: query.read().clone(), oninput: move |event| query.set(event.value()),
                }
                button { r#type: "button", onclick: move |_| files.restart(), "Обновить список" }
                button { r#type: "button", disabled: blocked || edit.read().is_some(), onclick: move |_| edit.set(Some(TreeEdit::Create(String::new(), false))), "Новый файл" }
                button { r#type: "button", disabled: blocked || edit.read().is_some(), onclick: move |_| edit.set(Some(TreeEdit::Create(String::new(), true))), "Новая папка" }
            }
            if let Some(operation) = edit.read().clone() {
                form { class: "workbench-file-edit",
                    onsubmit: move |event| {
                        event.prevent_default();
                        let state = worker.state;
                        if state.peek().workspace_unsaved || state.peek().busy { return; }
                        let Some(guard) = WorkspaceWrite::begin(state) else { return; };
                        let mut bench = worker.clone();
                        let root = bench.root();
                        let new_name = name.peek().trim().to_owned();
                        let operation = operation.clone();
                        error.set(None);
                        spawn(async move {
                            let result = blocking(move || {
                                use workspace_document::FileChange;
                                if !matches!(operation, TreeEdit::Delete(_)) {
                                    anyhow::ensure!(!new_name.is_empty() && !new_name.contains('/'), "Введите имя без пути");
                                }
                                let (path, change, invalidate) = match operation {
                                    TreeEdit::Create(parent, directory) => (join_path(&parent, &new_name), if directory { FileChange::CreateFolder } else { FileChange::CreateFile }, false),
                                    TreeEdit::Rename(path) => (path, FileChange::Rename(new_name), true),
                                    TreeEdit::Delete(path) => (path, FileChange::Delete, true),
                                };
                                workspace_document::change(&root?, &path, change)?;
                                Ok(invalidate.then_some(path))
                            }).await;
                            match result {
                                Ok(affected) => {
                                    if let Some(path) = affected {
                                        let prefix = format!("{path}/");
                                        let affected = |item: &str| item == path || item.starts_with(&prefix);
                                        let tabs = bench.layout.peek().as_ref().map(|layout| layout.tabs.iter().filter(|tab| affected(tab)).cloned().collect::<Vec<_>>()).unwrap_or_default();
                                        for tab in tabs { bench.close(&tab); }
                                        bench.change_layout(|layout| layout.recent.retain(|entry| !affected(entry)));
                                    }
                                    files.restart();
                                    edit.set(None);
                                }
                                Err(err) => error.set(Some(format!("{err:#}"))),
                            }
                            drop(guard);
                        });
                    },
                    match edit.read().as_ref() {
                        Some(TreeEdit::Delete(path)) => rsx! { p { "Удалить «{path}»? Удаляются только файлы и пустые папки." } },
                        Some(TreeEdit::Rename(path)) => rsx! { label { class: "field", "Новое имя для «{path}»"
                            input { value: "{name}", required: true, oninput: move |event| name.set(event.value()) } } },
                        _ => rsx! { label { class: "field", "Имя новой записи"
                            input { value: "{name}", required: true, oninput: move |event| name.set(event.value()) } } },
                    }
                    if let Some(message) = error.read().as_ref() { p { role: "alert", "{message}" } }
                    if blocked { p { role: "status", "Завершите генерацию и сохраните файлы перед изменением дерева." } }
                    div { class: "row workspaces-actions",
                        button { r#type: "submit", disabled: blocked, if matches!(edit.read().as_ref(), Some(TreeEdit::Delete(_))) { {tr("Удалить")} } else { {tr("Сохранить")} } }
                        button { r#type: "button", disabled: bench.state.read().writing_workspace, onclick: move |_| edit.set(None), {tr("Отмена")} }
                    }
                }
            }
            WidthControl { label: "Ширина панели файлов", value: layout.files_width, limits: FILES_WIDTH,
                onchange: move |value| width.change_layout(|layout| layout.files_width = value),
            }
            div { class: "workbench-file-scroll",
                if !modified.is_empty() {
                    details { open: true, class: "workbench-recent", summary { "Изменённые агентом" }
                        ul { class: "workbench-tree",
                            for path in modified {
                                li { key: "{path}", FileLink { path: path.clone(), current: active.as_ref() == Some(&path), full: true } }
                            }
                        }
                    }
                }
                if !layout.recent.is_empty() {
                    details { open: true, class: "workbench-recent",
                        summary { "Недавние" }
                        ul { class: "workbench-tree",
                            for path in layout.recent.iter().take(RECENT_LIMIT) {
                                li { key: "{path}",
                                    FileLink { path: path.clone(), current: active.as_ref() == Some(path), full: true }
                                }
                            }
                        }
                    }
                }
                match content.as_ref() {
                    Some(Ok(paths)) => {
                        let mut matches = paths.iter().filter(|path| search.is_empty() || (!path.ends_with('/') && file_name(path).to_lowercase().contains(&search)));
                        let shown: Vec<_> = matches.by_ref().take(FILE_LIMIT).collect();
                        let truncated = matches.next().is_some();
                        let tree = if search.is_empty() && !shown.is_empty() {
                            let mut tree = FileTree::default();
                            for path in &shown { tree.add(path); }
                            Some(Rc::new(tree))
                        } else { None };
                        let empty = if search.is_empty() { "Нет доступных файлов" } else { "Файлы не найдены" };
                        rsx! {
                            if shown.is_empty() {
                                p { class: "workbench-hint", "{empty}" }
                            } else if let Some(tree) = tree {
                                TreeRows { tree, active: active.clone(), parent: String::new() }
                            } else {
                                ul { class: "workbench-tree",
                                    for path in shown {
                                        li { key: "{path}",
                                            FileLink { path: path.clone(), current: active.as_ref() == Some(path), full: true }
                                        }
                                    }
                                }
                            }
                            if truncated {
                                p { class: "workbench-hint", "Первые {FILE_LIMIT} файлов. Уточните поиск." }
                            }
                        }
                    }
                    Some(Err(error)) => rsx! { p { role: "alert", "Не удалось получить список файлов: {error:#}" } },
                    None => rsx! { p { role: "status", "Чтение списка файлов…" } },
                }
            }
        }
    }
}
