// Описание: Корневая рамка проекта, управление шириной панелей и координация интерфейса.
use super::bench::{Bench, Buffer, Pane};
use super::editor_panel::EditorPanel;
use super::file_panel::FilePanel;
use super::layout_queue::TAB_LIMIT;
use super::preview::ExternalEditorControls;
use super::preview::WorkspacePreview;
use crate::app::i18n::tr;
use crate::{
    app::state::AppState,
    services::{
        workspace_layout::Layout, workspaces::Workspace,
    },
};
use dioxus::prelude::{dioxus_core::current_scope_id, *};
use std::{collections::HashMap, sync::Arc};
use tokio::sync::watch;

#[component]
pub(crate) fn WorkspaceFrame(
    workspace: Option<Workspace>,
    children: Element,
) -> Element {
    let state = use_context::<Signal<AppState>>();
    let project = workspace
        .filter(|_| state.read().workspace_view)
        .map(|project| {
            // A length prefix prevents collisions when an ID or folder contains a separator.
            let key = format!(
                "{}:{}{}",
                project.id.len(),
                project.id,
                project.folder
            );
            (key, project)
        });
    let mode =
        if project.is_some() { "project" } else { "chat" };
    rsx! {
        div { class: "workbench-frame", "data-mode": mode,
            div { class: "workbench-grid",
                div { class: "workbench-chat", {children} }
                if let Some((key, project)) = project {
                    WorkspacePanels { key: "{key}", workspace: project }
                }
            }
            style { {include_str!("../workspace.css")} }
        }
    }
}

#[component]
pub(super) fn WorkspacePanels(
    workspace: Workspace,
) -> Element {
    let state = use_context::<Signal<AppState>>();
    let layout = use_signal(|| None::<Layout>);
    let layout_error = use_signal(|| None::<String>);
    let mut save_error = use_signal(|| None::<String>);
    let status = use_hook(|| watch::channel(None).0);
    let buffers =
        use_signal(HashMap::<String, Buffer>::new);
    let pane = use_signal(|| Pane::Files);
    let bench = use_context_provider(|| Bench {
        scope: current_scope_id(),
        state,
        workspace: Arc::new(workspace.clone()),
        layout,
        layout_error,
        layout_status: status.clone(),
        buffers,
        read_number: Signal::new(0),
        pane,
        confirm: Signal::new(None),
        dragging: Signal::new(None),
        comparison: Signal::new(None),
        watch_error: Signal::new(None),
        tab_limit_notice: Signal::new(false),
    });
    use_effect({
        let bench = bench.clone();
        move || bench.load_layout()
    });
    use_future(move || {
        let mut errors = status.subscribe();
        async move {
            loop {
                let current =
                    errors.borrow_and_update().clone();
                save_error.set(current);
                if errors.changed().await.is_err() {
                    break;
                }
            }
        }
    });
    use_effect({
        let bench = bench.clone();
        move || {
            let Some(layout) = layout.read().clone() else {
                return;
            };
            for path in [layout.active, layout.secondary]
                .into_iter()
                .flatten()
            {
                if !buffers.peek().contains_key(&path) {
                    bench.read_document(path);
                }
            }
        }
    });
    let pending = use_memo(move || {
        state.read().workspace_file.clone()
    });
    use_effect({
        let mut bench = bench.clone();
        move || {
            if layout.read().is_none() {
                return;
            }
            let Some((chat, path)) = pending() else {
                return;
            };
            if state.peek().active == Some(chat) {
                let mut state = state;
                state.write().workspace_file = None;
                bench.activate(path, true);
            }
        }
    });
    let watched = use_memo(move || {
        let mut paths = layout
            .read()
            .as_ref()
            .map(|layout| layout.tabs.clone())
            .unwrap_or_default();
        paths.sort_unstable();
        paths
    });
    let _watcher = use_resource({
        let bench = bench.clone();
        move || {
            let mut bench = bench.clone();
            let files = watched.read().clone();
            async move { bench.monitor_disk(files).await }
        }
    });
    use_drop(move || {
        let mut state = state;
        if buffers.try_peek().is_ok_and(|map| {
            map.values().any(Buffer::dirty)
        }) && let Ok(mut value) = state.try_write()
        {
            value.workspace_unsaved = false;
        }
    });
    let current_layout = layout.read();
    let load_error = layout_error.read();
    let persist_error = save_error.read();
    let (dirty, locked) = {
        let value = state.read();
        (value.workspace_unsaved, value.workspace_locked())
    };
    let retry = bench.clone();
    #[cfg(target_os = "linux")]
    let (active_chat, session) = {
        let app = state.read();
        (app.active, app.session_revision)
    };
    rsx! {
        div { class: "workbench-panels", "data-pane": pane.read().id(),
            style: current_layout.as_ref().map(|layout| format!("--workspace-panel-width: {}px", if *pane.read() == Pane::Files { layout.files_width } else { layout.editor_width })),
            header { class: "workbench-toolbar",
                strong { title: "{workspace.name}", "{workspace.name}" }
                if let Some(layout) = current_layout.as_ref() {
                    div { class: "workbench-switch", role: "group", "aria-label": "Рабочая панель проекта",
                        for (target, label) in [(Pane::Files, "Файлы"), (Pane::Editor, "Редактор"), (Pane::Runs, if cfg!(target_os="android"){tr("Запуск файла")}else{"Запуск / Терминал"}), (Pane::Preview, "Превью")] {
                            button { r#type: "button", "aria-pressed": (*pane.read() == target).to_string(),
                                onclick: move |_| { let mut pane = pane; pane.set(target); },
                                "{label}"
                            }
                        }
                    }
                    if *pane.read() == Pane::Editor { ExternalEditorControls { active: layout.active.clone(), locked } }
                }
                if dirty {
                    span { class: "workbench-dirty", role: "status", "Есть несохранённые файлы" }
                }
                if *bench.tab_limit_notice.read() {
                    span { role: "status", "Достигнут лимит вкладок ({TAB_LIMIT}). Закройте одну из открытых вкладок." }
                }
                button { r#type: "button", class: "workbench-exit", disabled: dirty || locked,
                    title: "Выключить режим проекта",
                    onclick: move |_| {
                        let mut state = state;
                        let mut value = state.write();
                        if !value.workspace_unsaved && !value.workspace_locked() {
                            value.workspace_view = false;
                        }
                    },
                    "Выйти из режима проекта"
                }
                if let Some(error) = bench.watch_error.read().as_ref() { p { role: "status", "{error}" } }
                if let Some(error) = load_error.as_ref() {
                    span { role: "alert", "{error}" }
                    button { r#type: "button", onclick: move |_| {
                            if retry.layout_error.peek().is_some() {
                                retry.load_layout();
                            }
                        }, {tr("Повторить")} }
                } else if let Some(error) = persist_error.as_ref() {
                    span { role: "alert", "{error}" }
                } else if current_layout.is_none() {
                    span { role: "status", "Загрузка раскладки…" }
                }
            }
            if current_layout.is_some() {
                FilePanel {}
                EditorPanel {}
                if *pane.read() == Pane::Runs {
                    if cfg!(target_os="android") {
                        section {class:"workbench-preview", ActiveFileRunner {} }
                    } else if let Some(reason) = crate::services::platform_capabilities::capabilities()
                        .local_code_execution
                        .reason()
                    {
                        div { class: "workbench-empty", role: "status", "{reason}" }
                    } else {
                        {
                            #[cfg(target_os = "linux")]
                            {
                                rsx! { super::super::project_runs::ProjectRuns { key: "{session}:{active_chat:?}", chat: active_chat, workspace: workspace.id.clone(), folder: workspace.folder.clone() } }
                            }
                            #[cfg(not(target_os = "linux"))]
                            {
                                rsx! { div { class: "workbench-empty", role: "status", "Среда запуска недоступна на текущей платформе." } }
                            }
                        }
                    }
                }
                if *pane.read() == Pane::Preview { WorkspacePreview {} }
            }
        }
    }
}

#[component]
pub(super) fn WidthControl(
    label: &'static str,
    value: u16,
    limits: (u16, u16),
    onchange: EventHandler<u16>,
) -> Element {
    let (min, max) = limits;
    rsx! {
        label { class: "workbench-width",
            "{label}"
            input { r#type: "range", min: "{min}", max: "{max}", value: "{value}",
                "aria-valuetext": "{value} пикселей",
                oninput: move |event| {
                    if let Ok(value) = event.value().parse::<u16>() {
                        onchange.call(value.clamp(min, max));
                    }
                },
            }
        }
    }
}

#[component]
pub(super) fn ActiveFileRunner() -> Element {
    let bench = use_context::<Bench>();
    let layout = bench.layout.read();
    let buffers = bench.buffers.read();
    if let Some(path)=layout.as_ref().and_then(|layout|layout.active.as_ref())
        && let Some((_, ext))=path.rsplit_once('.')
        && crate::services::snippet_runner::Language::from_label(&ext.to_ascii_lowercase()).is_some()
        && let Some(super::bench::BufferContent::Text(text))=buffers.get(path).and_then(|buffer|buffer.content.as_ref()){
        return rsx! {
            div {key:"{path}",
                strong {"{path}"}
                p { small {{tr("Запускается копия из редактора без доступа к папке проекта.")}} }
                crate::app::shared::snippets::Runner {label:ext.to_owned(), code:text.draft.clone()}
            }
        };
    }
    rsx! {p {role:"status",{tr("Откройте файл Rhai, Rust, Python, JavaScript или TypeScript в редакторе.")}}}
}
