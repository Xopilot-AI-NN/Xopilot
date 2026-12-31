// Описание: Дерево файлов проекта, поиск, создание, переименование и удаление.
use super::bench::Bench;
use super::layout_queue::{FILE_LIMIT, RECENT_LIMIT};
use crate::app::i18n::tr;
use crate::{
    app::state::WorkspaceWrite,
    services::{runtime::blocking, workspace_document},
};
use dioxus::prelude::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    time::Instant,
};

fn expanded_key(workspace_id: &str) -> String {
    format!("workbench_expanded:{workspace_id}")
}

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

fn save_expanded(
    state: Signal<crate::app::state::AppState>,
    workspace_id: String,
    set: BTreeSet<String>,
) {
    let Ok(store) = crate::app::state::store(state) else {
        return;
    };
    let key = expanded_key(&workspace_id);
    std::mem::drop(crate::services::runtime::blocking(
        move || store.write(&key, &set),
    ));
}

#[component]
fn TreeRows(
    tree: Rc<FileTree>,
    active: Option<String>,
    parent: String,
    expanded: Signal<BTreeSet<String>>,
    workspace_id: String,
) -> Element {
    let bench = use_context::<Bench>();
    let mut limit = use_signal(|| FILE_LIMIT);
    let visible = *limit.read();
    let total = tree.folders.len() + tree.files.len();
    rsx! {
        ul { class: "workbench-tree",
            for (name, folder) in tree.folders.iter().take(visible) {
                {
                    let path = join_path(&parent, name);
                    let is_open = expanded.read().contains(&path);
                    let toggle_path = path.clone();
                    let ws_id = workspace_id.clone();
                    let state = bench.state;
                    rsx! {
                        li { key: "folder:{name}",
                            div { class: "workbench-folder-row",
                                button {
                                    r#type: "button",
                                    class: "workbench-folder-toggle",
                                    title: "{path}",
                                    "aria-expanded": is_open.to_string(),
                                    onclick: move |_| {
                                        let mut next = expanded.peek().clone();
                                        if !next.remove(&toggle_path) {
                                            next.insert(toggle_path.clone());
                                        }
                                        expanded.set(next.clone());
                                        save_expanded(state, ws_id.clone(), next);
                                    },
                                    crate::app::shared::icons::build_icon {
                                        name: if is_open { "expand_more" } else { "chevron_right" }
                                    }
                                    crate::app::shared::icons::build_icon { name: "folder_open" }
                                    span { class: "workbench-folder-name", "{name}" }
                                }
                                TreeActions { path: path.clone(), folder: true }
                            }
                            if is_open {
                                TreeRows {
                                    tree: folder.clone(),
                                    active: active.clone(),
                                    parent: path.clone(),
                                    expanded,
                                    workspace_id: workspace_id.clone(),
                                }
                            }
                        }
                    }
                }
            }
            for path in tree.files.iter().take(visible.saturating_sub(tree.folders.len())) {
                li { key: "file:{path}",
                    FileLink { path: path.clone(), current: active.as_ref() == Some(path), full: false }
                    TreeActions { path: path.clone(), folder: false }
                }
            }
            if total > visible {
                li {
                    button { onclick: move |_| limit += FILE_LIMIT, "Показать ещё · {visible} из {total}" }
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
            crate::app::shared::icons::build_icon { name: "description" }
            span { class: "workbench-file-label", "{label}" }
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
            summary { class: "workbench-tree-more", title: tr("Действия"), "⋯" }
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
    let mut expanded = use_signal(BTreeSet::<String>::new);
    let workspace_id = bench.workspace.id.clone();
    {
        let ws_id = workspace_id.clone();
        let app = bench.state;
        use_effect(move || {
            let key = expanded_key(&ws_id);
            let Ok(store) = crate::app::state::store(app)
            else {
                return;
            };
            let mut expanded = expanded;
            spawn(async move {
                let loaded = blocking(move || {
                    store.read::<BTreeSet<String>>(&key)
                })
                .await;
                if let Ok(set) = loaded {
                    expanded.set(set);
                }
            });
        });
    }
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
    let tree = use_memo(move || {
        let mut tree = FileTree::default();
        if let Some(Ok(paths)) = files.read().as_ref() {
            for path in paths {
                tree.add(path);
            }
        }
        Rc::new(tree)
    });
    let mut search_limit = use_signal(|| FILE_LIMIT);
    let content = files.read();
    let search = query.read().trim().to_lowercase();
    let layout = bench.layout.read();
    let Some(layout) = layout.as_ref() else {
        return rsx! {};
    };
    let active = layout.active.clone();
    let worker = bench.clone();
    let app = bench.state.read();
    let blocked = app.workspace_locked()
        || app.workspace_unsaved
        || app.busy;
    // Both desktop tree scanners return sorted project-relative paths.
    let available = |path: &str| {
        search.is_empty()
            && !path.ends_with('/')
            && matches!(content.as_ref(), Some(Ok(paths))
                if paths.binary_search_by(|entry| entry.as_str().cmp(path)).is_ok())
    };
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
                    && available(path)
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
    let recent: Vec<_> = layout
        .recent
        .iter()
        .filter(|path| {
            available(path) && !modified.contains(path)
        })
        .take(RECENT_LIMIT)
        .cloned()
        .collect();
    rsx! {
        aside { class: "workbench-files", "aria-label": "Файлы проекта",
            "data-open": layout.files_open.to_string(),
            style: "--workbench-files-width: {layout.files_width}px",
            div { class: "workbench-panel-bar",
                input { r#type: "search", placeholder: "Поиск файла…", "aria-label": "Поиск по пути файла",
                    value: query.read().clone(), oninput: move |event| { search_limit.set(FILE_LIMIT); query.set(event.value()); },
                }
                button {
                    r#type: "button",
                    class: "workbench-icon-btn",
                    title: "Свернуть все папки",
                    "aria-label": "Свернуть все папки",
                    onclick: {
                        let ws_id = workspace_id.clone();
                        let state = bench.state;
                        move |_| {
                            let empty = BTreeSet::new();
                            expanded.set(empty.clone());
                            save_expanded(state, ws_id.clone(), empty);
                        }
                    },
                    crate::app::shared::icons::build_icon { name: "expand_less" }
                }
                button {
                    r#type: "button",
                    class: "workbench-icon-btn",
                    title: "Обновить список",
                    "aria-label": "Обновить список",
                    onclick: move |_| files.restart(),
                    crate::app::shared::icons::build_icon { name: "refresh" }
                }
                button {
                    r#type: "button",
                    class: "workbench-icon-btn",
                    title: "Новый файл",
                    "aria-label": "Новый файл",
                    disabled: blocked || edit.read().is_some(),
                    onclick: move |_| edit.set(Some(TreeEdit::Create(String::new(), false))),
                    crate::app::shared::icons::build_icon { name: "description" }
                }
                button {
                    r#type: "button",
                    class: "workbench-icon-btn",
                    title: "Новая папка",
                    "aria-label": "Новая папка",
                    disabled: blocked || edit.read().is_some(),
                    onclick: move |_| edit.set(Some(TreeEdit::Create(String::new(), true))),
                    crate::app::shared::icons::build_icon { name: "folder_open" }
                }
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
            div { class: "workbench-file-scroll",
                if !modified.is_empty() {
                    details { open: true, class: "workbench-recent themed-disclosure", summary { "Изменённые агентом" }
                        ul { class: "workbench-tree",
                            for path in modified {
                                li { key: "{path}", FileLink { path: path.clone(), current: active.as_ref() == Some(&path), full: true } }
                            }
                        }
                    }
                }
                if !recent.is_empty() {
                    details { open: true, class: "workbench-recent themed-disclosure",
                        summary { "Недавние" }
                        ul { class: "workbench-tree",
                            for path in &recent {
                                li { key: "{path}",
                                    FileLink { path: path.clone(), current: active.as_ref() == Some(path), full: true }
                                }
                            }
                        }
                    }
                }
                match content.as_ref() {
                    Some(Ok(paths)) => {
                        let mut matches = paths.iter().filter(|path| !path.ends_with('/') && path.to_lowercase().contains(&search));
                        let shown: Vec<_> = if search.is_empty() { Vec::new() } else { matches.by_ref().take(*search_limit.read()).collect() };
                        let truncated = !search.is_empty() && matches.next().is_some();
                        let empty = if search.is_empty() { "Нет доступных файлов" } else { "Файлы не найдены" };
                        rsx! {
                            if paths.is_empty() || (!search.is_empty() && shown.is_empty()) {
                                p { class: "workbench-hint", "{empty}" }
                            } else if search.is_empty() {
                                TreeRows {
                                    tree: tree(),
                                    active: active.clone(),
                                    parent: String::new(),
                                    expanded,
                                    workspace_id: workspace_id.clone(),
                                }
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
                                button { onclick: move |_| search_limit += FILE_LIMIT, "Ещё результаты" }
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
