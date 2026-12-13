use super::{
    code_editor::{CodeEditor, EditorEdit},
    file_compare,
};
use crate::{
    app::{
        chat::messages::message::markdown_html,
        state::{AppState, WorkspaceWrite},
    },
    services::{
        db::Store,
        external_editor::{self, Editor},
        runtime::{background, blocking, runtime},
        workspace_document::{self, Document},
        workspace_layout::{self, Layout},
        workspace_watch,
        workspaces::Workspace,
    },
};
use dioxus::prelude::{
    dioxus_core::{Runtime, current_scope_id},
    *,
};
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    rc::Rc,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot, watch};

const FILE_LIMIT: usize = 200;
// The layout store keeps at most this many tabs and recent paths.
const TAB_LIMIT: usize = 32;
const RECENT_LIMIT: usize = 16;
const FILES_WIDTH: (u16, u16) = (160, 360);
const EDITOR_WIDTH: (u16, u16) = (260, 720);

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
            style { {include_str!("workspace.css")} }
        }
    }
}

type LayoutStatus = watch::Sender<Option<String>>;

enum LayoutJob {
    Load(
        Store,
        Arc<Workspace>,
        oneshot::Sender<anyhow::Result<Layout>>,
    ),
    Save(Store, Arc<Workspace>, Layout, LayoutStatus),
}

fn layout_queue() -> &'static mpsc::Sender<LayoutJob> {
    static QUEUE: OnceLock<mpsc::Sender<LayoutJob>> =
        OnceLock::new();
    QUEUE.get_or_init(|| {
        let (sender, receiver) = mpsc::channel(64);
        runtime().spawn(write_layouts(receiver));
        sender
    })
}

async fn write_layouts(
    mut jobs: mpsc::Receiver<LayoutJob>,
) {
    let mut next = jobs.recv().await;
    while let Some(job) = next.take() {
        match job {
            LayoutJob::Load(store, workspace, reply) => {
                let result = blocking(move || {
                    workspace_layout::load(
                        &store, &workspace,
                    )
                })
                .await;
                let _ = reply.send(result);
                next = jobs.recv().await;
            }
            LayoutJob::Save(
                mut store,
                mut workspace,
                mut layout,
                status,
            ) => {
                // Only coalesce snapshots from the same mount. A load (including on a quick
                // return to this project) always runs after the earlier snapshots reach disk.
                let following = loop {
                    match tokio::time::timeout(
                        Duration::from_millis(300),
                        jobs.recv(),
                    )
                    .await
                    {
                        Ok(Some(LayoutJob::Save(
                            s,
                            w,
                            l,
                            other,
                        ))) if status
                            .same_channel(&other) =>
                        {
                            (store, workspace, layout) =
                                (s, w, l);
                        }
                        Ok(job) => break Some(job),
                        Err(_) => break None,
                    }
                };
                let result = blocking(move || {
                    workspace_layout::save(
                        &store, &workspace, &layout,
                    )
                })
                .await;
                status
                    .send_replace(result.err().map(|error| {
                    format!(
                        "Раскладка не сохранена: {error:#}"
                    )
                }));
                next = match following {
                    Some(job) => job,
                    None => jobs.recv().await,
                };
            }
        }
    }
}

struct TextBuffer {
    saved: String,
    draft: String,
    revision: String,
    markdown: bool,
}

enum BufferContent {
    Text(TextBuffer),
    Metadata(u64),
}

impl From<Document> for BufferContent {
    fn from(document: Document) -> Self {
        match document {
            Document::Text {
                text,
                revision,
                markdown,
            } => Self::Text(TextBuffer {
                draft: text.clone(),
                saved: text,
                revision,
                markdown,
            }),
            Document::Metadata { bytes } => {
                Self::Metadata(bytes)
            }
        }
    }
}

#[derive(Default)]
struct Buffer {
    content: Option<BufferContent>,
    loading: Option<u64>,
    error: Option<String>,
    epoch: u64,
    disk: Option<DiskChange>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum DiskChange {
    Changed { text: Arc<str>, revision: String },
    Unavailable(String),
}

impl Buffer {
    fn dirty(&self) -> bool {
        matches!(&self.content, Some(BufferContent::Text(text)) if text.draft != text.saved)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Pane {
    Files,
    Editor,
    Runs,
    Preview,
}

impl Pane {
    fn id(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::Editor => "editor",
            Self::Runs => "runs",
            Self::Preview => "preview",
        }
    }
}

#[derive(Clone, PartialEq)]
enum Confirm {
    Close(String),
    Reload(String),
    Replace(String, String),
}

#[derive(Clone)]
struct Bench {
    scope: ScopeId,
    state: Signal<AppState>,
    workspace: Arc<Workspace>,
    layout: Signal<Option<Layout>>,
    layout_error: Signal<Option<String>>,
    layout_status: LayoutStatus,
    buffers: Signal<HashMap<String, Buffer>>,
    read_number: Signal<u64>,
    pane: Signal<Pane>,
    confirm: Signal<Option<Confirm>>,
    dragging: Signal<Option<String>>,
    comparison: Signal<Option<String>>,
    watch_error: Signal<Option<String>>,
    tab_limit_notice: Signal<bool>,
}

impl Bench {
    fn spawn(
        &self,
        task: impl Future<Output = ()> + 'static,
    ) {
        // Tab changes replace the editor, not the project owning these tasks and buffers.
        Runtime::current().spawn(self.scope, task);
    }
    fn locked(&self) -> bool {
        self.state.peek().workspace_locked()
    }

    fn root(&self) -> anyhow::Result<PathBuf> {
        anyhow::ensure!(
            !self.workspace.folder.trim().is_empty(),
            "У проекта не задана папка."
        );
        Ok(PathBuf::from(&self.workspace.folder))
    }

    fn load_layout(&self) {
        let mut bench = self.clone();
        let store = self.state.peek().store.clone();
        bench.layout_error.set(None);
        let workspace = self.workspace.clone();
        self.spawn(async move {
            let started = Instant::now();
            let result = async {
                let store = store.ok_or_else(|| {
                    anyhow::anyhow!("Хранилище недоступно")
                })?;
                let (reply, result) = oneshot::channel();
                layout_queue()
                    .send(LayoutJob::Load(
                        store, workspace, reply,
                    )).await
                    .map_err(|_| {
                        anyhow::anyhow!(
                            "Очередь раскладки недоступна"
                        )
                    })?;
                result.await?
            }
            .await;
            match result {
                Ok(mut layout) => {
                    select_valid_tabs(&mut layout);
                    layout.files_width = layout.files_width.clamp(FILES_WIDTH.0, FILES_WIDTH.1);
                    layout.editor_width = layout.editor_width.clamp(EDITOR_WIDTH.0, EDITOR_WIDTH.1);
                    tracing::debug!(layout_ms = started.elapsed().as_millis(), tabs = layout.tabs.len(), "Раскладка проекта восстановлена");
                    bench.layout.set(Some(layout));
                }
                Err(error) => bench.layout_error.set(Some(format!("Не удалось загрузить раскладку: {error:#}"))),
            }
        });
    }

    fn change_layout(
        &mut self,
        change: impl FnOnce(&mut Layout),
    ) {
        let Some(mut next) = self.layout.peek().clone()
        else {
            return;
        };
        change(&mut next);
        if self.layout.peek().as_ref() == Some(&next) {
            return;
        }
        self.layout.set(Some(next.clone()));
        let store = self.state.peek().store.clone();
        let queued = store.is_some_and(|store| {
            layout_queue()
                .try_send(LayoutJob::Save(
                    store,
                    self.workspace.clone(),
                    next,
                    self.layout_status.clone(),
                ))
                .is_ok()
        });
        if !queued {
            self.layout_status.send_replace(Some("Раскладка не сохранена: хранилище недоступно".into()));
        }
    }

    fn activate(&mut self, path: String, from_files: bool) {
        if self.layout.peek().as_ref().is_some_and(
            |layout| {
                layout.tabs.len() >= TAB_LIMIT
                    && !layout.tabs.contains(&path)
            },
        ) {
            self.tab_limit_notice.set(true);
            return;
        }
        self.tab_limit_notice.set(false);
        self.change_layout(|layout| {
            if !layout.tabs.contains(&path) {
                layout.tabs.push(path.clone());
            }
            if layout.secondary.as_ref() == Some(&path) {
                layout.secondary = layout.active.take();
            }
            layout.active = Some(path.clone());
            layout.recent.retain(|item| item != &path);
            layout.recent.insert(0, path);
            layout.recent.truncate(RECENT_LIMIT);
            if from_files {
                layout.editor_open = true;
            }
        });
        if from_files {
            self.pane.set(Pane::Editor);
        }
    }

    fn reorder(&mut self, path: &str, step: isize) {
        self.change_layout(|layout| {
            if let Some(index) = layout
                .tabs
                .iter()
                .position(|tab| tab == path)
                && let Some(other) =
                    index.checked_add_signed(step)
                && other < layout.tabs.len()
            {
                layout.tabs.swap(index, other);
            }
        });
    }

    fn place_tab(&mut self, from: &str, at: &str) {
        self.change_layout(|layout| {
            move_tab(&mut layout.tabs, from, at)
        });
    }

    fn close(&mut self, path: &str) {
        self.tab_limit_notice.set(false);
        self.change_layout(|layout| {
            if let Some(index) = layout
                .tabs
                .iter()
                .position(|tab| tab == path)
            {
                layout.tabs.remove(index);
                if layout.active.as_deref() == Some(path) {
                    layout.active = layout
                        .tabs
                        .get(index)
                        .or_else(|| layout.tabs.last())
                        .cloned();
                }
                select_valid_tabs(layout);
            }
        });
        self.buffers.write().remove(path);
        self.sync_dirty();
    }

    fn discard_action(&mut self, action: Confirm) {
        if self.locked() {
            return;
        }
        let path = match &action {
            Confirm::Close(path)
            | Confirm::Reload(path)
            | Confirm::Replace(path, _) => path,
        };
        if self
            .buffers
            .peek()
            .get(path)
            .is_some_and(Buffer::dirty)
        {
            self.confirm.set(Some(action));
        } else {
            self.run_action(action);
        }
    }

    fn run_action(&mut self, action: Confirm) {
        if self.locked() {
            return;
        }
        self.confirm.set(None);
        match action {
            Confirm::Close(path) => self.close(&path),
            Confirm::Reload(path) => {
                self.read_document(path)
            }
            Confirm::Replace(path, revision) => self
                .save_with_expected(path, Some(revision)),
        }
    }

    fn sync_dirty(&mut self) {
        let dirty =
            self.buffers.peek().values().any(Buffer::dirty);
        if self.state.peek().workspace_unsaved != dirty {
            self.state.write().workspace_unsaved = dirty;
        }
    }

    fn apply_edit(&mut self, edit: EditorEdit) {
        let mut buffers = self.buffers.write();
        let Some(buffer) = buffers.get_mut(&edit.path)
        else {
            return;
        };
        if buffer.epoch != edit.epoch
            || buffer.loading.is_some()
        {
            return;
        }
        if let Some(BufferContent::Text(text)) =
            &mut buffer.content
        {
            match edit.apply(&text.draft) {
                Ok(draft) => text.draft = draft,
                Err(error) => {
                    buffer.error = Some(format!(
                        "Редактор не синхронизирован: {error:#}. Черновик сохранён."
                    ))
                }
            }
        }
        drop(buffers);
        self.sync_dirty();
    }

    async fn observe_disk(&mut self) {
        if self.locked() {
            return;
        }
        let Ok(root) = self.root() else {
            return;
        };
        let paths: Vec<_> = self
            .buffers
            .peek()
            .iter()
            .filter_map(|(path, buffer)| {
                match &buffer.content {
                    Some(BufferContent::Text(text))
                        if buffer.loading.is_none() =>
                    {
                        Some((
                            path.clone(),
                            buffer.epoch,
                            text.revision.clone(),
                        ))
                    }
                    _ => None,
                }
            })
            .collect();
        if paths.is_empty() {
            return;
        }
        let result = blocking(move || Ok(paths.into_iter().map(|(path, epoch, expected)| {
            let disk = match workspace_document::open(&root, &path) {
                Ok(Document::Text { revision, text, .. }) if revision != expected => Some(DiskChange::Changed { text: text.into(), revision: revision }),
                Ok(Document::Text { .. }) => None,
                Ok(Document::Metadata { .. }) => Some(DiskChange::Unavailable("Файл на диске больше не доступен как текст.".into())),
                Err(error) => Some(DiskChange::Unavailable(format!("Исходный путь недоступен: файл удалён, перемещён или не читается. {error:#}"))),
            };
            (path, epoch, expected, disk)
        }).collect::<Vec<_>>())).await;
        if self.locked() {
            return;
        }
        let Ok(observed) = result else {
            return;
        };
        // Пока ОС читала файл, вкладку могли закрыть, перечитать или сохранить.
        let matches =
            |buffer: &Buffer,
             epoch: u64,
             expected: &str| {
                buffer.epoch == epoch
                    && buffer.loading.is_none()
                    && matches!(&buffer.content, Some(BufferContent::Text(text)) if text.revision == expected)
            };
        if !observed.iter().any(
            |(path, epoch, expected, disk)| {
                self.buffers.peek().get(path).is_some_and(
                    |buffer| {
                        matches(buffer, *epoch, expected)
                            && &buffer.disk != disk
                    },
                )
            },
        ) {
            return;
        }
        let mut buffers = self.buffers.write();
        for (path, epoch, expected, disk) in observed {
            if let Some(buffer) = buffers.get_mut(&path)
                && matches(buffer, epoch, &expected)
            {
                buffer.disk = disk;
            }
        }
    }

    async fn monitor_disk(&mut self, files: Vec<String>) {
        self.watch_error.set(None);
        if files.is_empty() {
            return;
        }
        let Ok(root) = self.root() else {
            return;
        };
        let (sender, mut events) = watch::channel(0);
        let watcher = runtime().spawn(
            workspace_watch::watch(root, files, sender),
        );
        self.observe_disk().await;
        while events.changed().await.is_ok() {
            self.observe_disk().await;
        }
        if let Err(error) = watcher
            .await
            .map_err(anyhow::Error::from)
            .and_then(|result| result)
        {
            self.watch_error.set(Some(format!("Не удалось включить наблюдение: {error:#}. При сохранении ревизия всё равно проверяется.")));
        }
    }

    fn merge_disk(&mut self, path: &str) {
        if self.locked() {
            return;
        }
        let epoch = self.read_number.peek().wrapping_add(1);
        let mut buffers = self.buffers.write();
        let Some(buffer) = buffers.get_mut(path) else {
            return;
        };
        let (
            Some(BufferContent::Text(text)),
            Some(DiskChange::Changed {
                text: disk,
                revision,
            }),
        ) = (&mut buffer.content, &buffer.disk)
        else {
            return;
        };
        let Some(merged) = file_compare::merge(
            &text.saved,
            disk,
            &text.draft,
        ) else {
            buffer.error = Some("Изменения пересекаются или слишком велики. Сравните строки и объедините их вручную в черновике.".into());
            return;
        };
        text.saved = disk.to_string();
        text.revision = revision.clone();
        text.draft = merged;
        buffer.epoch = epoch;
        buffer.disk = None;
        buffer.error = None;
        drop(buffers);
        self.read_number.set(epoch);
        self.comparison.set(None);
        self.sync_dirty();
    }

    fn read_document(&self, path: String) {
        let mut bench = self.clone();
        let request =
            bench.read_number.peek().wrapping_add(1);
        bench.read_number.set(request);
        {
            let mut buffers = bench.buffers.write();
            let buffer =
                buffers.entry(path.clone()).or_default();
            buffer.loading = Some(request);
            buffer.error = None;
        }
        let root = self.root();
        let file = path.clone();
        self.spawn(async move {
            let started = Instant::now();
            let result = blocking(move || workspace_document::open(&root?, &file)).await;
            tracing::debug!(open_ms = started.elapsed().as_millis(), ok = result.is_ok(), "Чтение файла рабочей области");
            {
                let mut buffers = bench.buffers.write();
                let Some(buffer) = buffers.get_mut(&path)
                else {
                    return;
                };
                if buffer.loading != Some(request) {
                    return;
                }
                buffer.loading = None;
                match result {
                    Ok(document) => {
                        buffer.content = Some(document.into());
                        buffer.epoch = request;
                        buffer.disk = None;
                        if bench.comparison.peek().as_deref() == Some(&path) { bench.comparison.set(None); }
                    }
                    Err(error) => {
                        buffer.error = Some(format!(
                            "Не удалось прочитать файл: {error:#}"
                        ))
                    }
                }
            }
            bench.sync_dirty();
        });
    }

    fn save_with_expected(
        &self,
        path: String,
        force: Option<String>,
    ) {
        let mut bench = self.clone();
        let (draft, expected) = {
            let buffers = self.buffers.peek();
            let Some(buffer) = buffers.get(&path) else {
                return;
            };
            let Some(BufferContent::Text(text)) =
                &buffer.content
            else {
                return;
            };
            if buffer.loading.is_some() || !buffer.dirty() {
                return;
            }
            let expected = match (&buffer.disk, force) {
                (
                    Some(DiskChange::Changed {
                        revision,
                        ..
                    }),
                    Some(confirmed),
                ) if revision == &confirmed => confirmed,
                (None, None) => text.revision.clone(),
                _ => {
                    drop(buffers);
                    if let Some(buffer) =
                        bench.buffers.write().get_mut(&path)
                    {
                        buffer.error = Some("Файл изменён извне. Сначала сравните версию на диске с черновиком.".into());
                    }
                    bench.comparison.set(Some(path));
                    return;
                }
            };
            (text.draft.clone(), expected)
        };
        let Some(guard) = WorkspaceWrite::begin(self.state)
        else {
            return;
        };
        let root = self.root();
        let file = path.clone();
        if bench.confirm.peek().as_ref().is_some_and(
            |action| match action {
                Confirm::Close(file)
                | Confirm::Reload(file)
                | Confirm::Replace(file, _) => {
                    file == &path
                }
            },
        ) {
            bench.confirm.set(None);
        }
        if let Some(buffer) =
            bench.buffers.write().get_mut(&path)
        {
            buffer.error = None;
        }
        self.spawn(async move {
            let started = Instant::now();
            let result = blocking(move || {
                let revision = workspace_document::save(
                    &root?, &file, &draft, &expected,
                )?;
                Ok((draft, revision))
            })
            .await;
            tracing::debug!(save_ms = started.elapsed().as_millis(), ok = result.is_ok(), "Сохранение файла рабочей области");
            let failed = result.is_err();
            {
                let mut buffers = bench.buffers.write();
                let Some(buffer) = buffers.get_mut(&path)
                else {
                    return;
                };
                match result {
                    Ok((saved, revision)) => {
                        if let Some(BufferContent::Text(
                            text,
                        )) = &mut buffer.content
                        {
                            text.saved = saved;
                            text.revision = revision;
                        }
                        buffer.disk = None;
                        if bench.comparison.peek().as_deref() == Some(&path) { bench.comparison.set(None); }
                    }
                    Err(error) => {
                        buffer.error = Some(format!(
                            "Не удалось сохранить: {error:#}. Черновик сохранён в редакторе."
                        ))
                    }
                }
            }
            bench.sync_dirty();
            drop(guard);
            if failed {
                bench.observe_disk().await;
                if bench.buffers.peek().get(&path).is_some_and(|buffer| buffer.disk.is_some()) {
                    bench.comparison.set(Some(path));
                }
            }
        });
    }
}

fn select_valid_tabs(layout: &mut Layout) {
    if !layout
        .active
        .as_ref()
        .is_some_and(|path| layout.tabs.contains(path))
    {
        layout.active = layout.tabs.first().cloned();
    }
    if layout.secondary == layout.active
        || !layout
            .secondary
            .as_ref()
            .is_some_and(|path| layout.tabs.contains(path))
    {
        layout.secondary = None;
    }
}

#[component]
fn WorkspacePanels(workspace: Workspace) -> Element {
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
                        for (target, label) in [(Pane::Files, "Файлы"), (Pane::Editor, "Редактор"), (Pane::Runs, "Запуск / Терминал"), (Pane::Preview, "Превью")] {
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
                        }, "Повторить" }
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
                    super::project_runs::ProjectRuns { key: "{session}:{active_chat:?}", chat: active_chat, workspace: workspace.id.clone(), folder: workspace.folder.clone() }
                }
                if *pane.read() == Pane::Preview { WorkspacePreview {} }
            }
        }
    }
}

#[derive(Clone, PartialEq)]
enum PreviewDocument {
    Server(String),
    Html(String),
}

#[component]
fn WorkspacePreview() -> Element {
    let bench = use_context::<Bench>();
    let mut port = use_signal(String::new);
    let mut file = use_signal(|| "index.html".to_owned());
    let mut showing =
        use_signal(|| None::<(u64, PreviewDocument)>);
    let mut serial = use_signal(|| 0u64);
    let mut error = use_signal(|| None::<String>);
    let mut loading = use_signal(|| false);
    let source = showing.read().clone();
    let server = source.as_ref().and_then(|(_, item)| {
        if let PreviewDocument::Server(url) = item {
            Some(url.clone())
        } else {
            None
        }
    });
    rsx! {
        section { class: "workbench-preview", "aria-label": "Превью проекта",
            label { class: "field", "Порт локального сервера (127.0.0.1)"
                input { value: "{port}", placeholder: "5173", inputmode: "numeric", oninput: move |event| port.set(event.value()) }
            }
            label { class: "field", "Или HTML-файл в папке проекта"
                input { value: "{file}", oninput: move |event| file.set(event.value()) }
            }
            div { class: "row workspaces-actions",
                button { r#type: "button", disabled: *loading.read(),
                    onclick: move |_| {
                        if *loading.peek() { return; }
                        error.set(None);
                        let port_text = port.peek().trim().to_owned();
                        let update = serial.peek().wrapping_add(1);
                        serial.set(update);
                        if !port_text.is_empty() {
                            match port_text.parse::<u16>() {
                                Ok(port) if port != 0 => showing.set(Some((update, PreviewDocument::Server(format!("http://127.0.0.1:{port}/"))))),
                                _ => error.set(Some("Введите порт от 1 до 65535".into())),
                            }
                            return;
                        }
                        let file = file.peek().trim().to_owned();
                        let root = bench.root();
                        loading.set(true);
                        spawn(async move {
                            let result = blocking(move || workspace_document::preview_html(&root?, &file)).await;
                            loading.set(false);
                            match result {
                                Ok(text) => showing.set(Some((update, PreviewDocument::Html(text)))),
                                Err(err) => error.set(Some(format!("{err:#}"))),
                            }
                        });
                    },
                    "Открыть / обновить"
                }
                if let Some(url) = server {
                    button { r#type: "button",
                        onclick: move |_| if let Err(err) = crate::services::platform_links::open(&url) { error.set(Some(format!("{err:#}"))); },
                        "Открыть в браузере"
                    }
                }
            }
            if let Some(err) = error.read().as_ref() { p { role: "alert", "{err}" } }
            if matches!(source, Some((_, PreviewDocument::Server(_)))) {
                small { "Во встроенном превью скрипты отключены. Для интерактивного просмотра откройте сервер в браузере." }
            }
            if let Some((revision, item)) = source {
                match item {
                    PreviewDocument::Server(url) => rsx! { iframe { key: "{revision}", title: "Локальный сервер", src: "{url}", "sandbox": "", referrerpolicy: "no-referrer" } },
                    PreviewDocument::Html(text) => rsx! { iframe { key: "{revision}", title: "Статический HTML проекта", "sandbox": "", referrerpolicy: "no-referrer",
                        srcdoc: format!("<!doctype html><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data:; form-action 'none'; base-uri 'none'\">{text}") } },
                }
            }
        }
    }
}

#[component]
fn ExternalEditorControls(
    active: Option<String>,
    locked: bool,
) -> Element {
    let bench = use_context::<Bench>();
    let mut choice =
        use_signal(|| String::from("preferred"));
    let mut launching = use_signal(|| false);
    let mut result =
        use_signal(|| None::<Result<(), String>>);
    let launch = EventHandler::new(
        move |path: Option<String>| {
            if *launching.peek() || bench.locked() {
                return;
            }
            let override_kind = match choice.peek().as_str()
            {
                "code" => Some(Editor::VsCode),
                "zed" => Some(Editor::Zed),
                _ => None,
            };
            let store = bench.state.peek().store.clone();
            let workspace = bench.workspace.clone();
            launching.set(true);
            result.set(None);
            spawn(async move {
                let opened = background(async move {
                let mut preference = blocking(move || {
                    let store = store.ok_or_else(|| anyhow::anyhow!("Хранилище недоступно"))?;
                    external_editor::load(&store)
                }).await?;
                if let Some(editor) = override_kind { preference.kind = editor; }
                anyhow::ensure!(preference.kind != Editor::BuiltIn,
                    "Выберите VS Code, Zed или укажите внешний редактор в «Персонализации»");
                external_editor::open(&workspace, path.as_deref(), &preference).await
            }).await;
                launching.set(false);
                result.set(Some(opened.map_err(|error| {
                    format!("{error:#}")
                })));
            });
        },
    );
    let busy = *launching.read();
    rsx! {
        details { class: "workbench-external",
            summary { "Внешний редактор" }
            label {
                "Открыть в"
                select {
                    "aria-label": "Внешний редактор для открытия",
                    value: "{choice}",
                    disabled: busy,
                    onchange: move |event| choice.set(event.value()),
                    option { value: "preferred", "По настройкам" }
                    option { value: "code", "VS Code" }
                    option { value: "zed", "Zed" }
                }
            }
            button { r#type: "button", disabled: locked || busy || active.is_none(),
                onclick: move |_| { if let Some(path) = active.clone() { launch.call(Some(path)); } },
                "Открыть файл во внешнем редакторе"
            }
            button { r#type: "button", disabled: locked || busy, onclick: move |_| launch.call(None),
                "Открыть папку во внешнем редакторе"
            }
            p { class: "workbench-hint", "Откроется отдельное приложение со своими правами. Несохранённые вкладки не передаются." }
            if busy { p { role: "status", "Запуск редактора…" } }
            match result.read().as_ref() {
                Some(Ok(())) => rsx! { p { role: "status", "Запрос передан внешнему редактору." } },
                Some(Err(error)) => rsx! { p { role: "alert", "{error}" } },
                None => rsx! {},
            }
        }
    }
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

fn file_name(path: &str) -> &str {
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
fn FilePanel() -> Element {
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
                        button { r#type: "submit", disabled: blocked, if matches!(edit.read().as_ref(), Some(TreeEdit::Delete(_))) { "Удалить" } else { "Сохранить" } }
                        button { r#type: "button", disabled: bench.state.read().writing_workspace, onclick: move |_| edit.set(None), "Отмена" }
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

#[component]
fn WidthControl(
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
fn EditorPanel() -> Element {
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

fn move_tab(tabs: &mut Vec<String>, from: &str, at: &str) {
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
            button { class: "workbench-tab-name", r#type: "button", title: "{path}{marker}",
                "aria-label": if dirty { format!("{path}, не сохранён") } else { path.clone() },
                "aria-current": active.to_string(),
                draggable: "true",
                ondragstart: { let path = path.clone(); move |_| dragging.set(Some(path.clone())) },
                ondragend: move |_| dragging.set(None),
                onclick: { let path = path.clone(); move |_| activate.activate(path.clone(), false) },
                "{name}{marker}"
            }
            button { r#type: "button", title: "Сдвинуть влево", "aria-label": "Сдвинуть {path} влево",
                disabled: !can_left, onclick: { let path = path.clone(); move |_| left.reorder(&path, -1) }, "←" }
            button { r#type: "button", title: "Сдвинуть вправо", "aria-label": "Сдвинуть {path} вправо",
                disabled: !can_right, onclick: { let path = path.clone(); move |_| right.reorder(&path, 1) }, "→" }
            button { r#type: "button", title: "Закрыть", "aria-label": "Закрыть {path}",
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
