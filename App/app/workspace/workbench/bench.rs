// Описание: Состояние открытых буферов, вкладок, слежения за диском и операций с файлами.
use super::super::{code_editor::EditorEdit, file_compare};
use super::editor_panel::move_tab;
use super::layout_queue::{
    EDITOR_WIDTH, FILES_WIDTH, LayoutJob, LayoutStatus,
    RECENT_LIMIT, TAB_LIMIT, layout_queue,
    select_valid_tabs,
};
use crate::{
    app::state::{AppState, WorkspaceWrite},
    services::{
        runtime::{blocking, runtime},
        workspace_document::{self, Document},
        workspace_layout::Layout,
        workspace_watch,
        workspaces::Workspace,
    },
};
use dioxus::prelude::{dioxus_core::Runtime, *};
use std::{
    collections::HashMap, path::PathBuf, sync::Arc,
    time::Instant,
};
use tokio::sync::{oneshot, watch};

pub(super) struct TextBuffer {
    pub(super) saved: String,
    pub(super) draft: String,
    pub(super) revision: String,
    pub(super) markdown: bool,
}

pub(super) enum BufferContent {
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
pub(super) struct Buffer {
    pub(super) content: Option<BufferContent>,
    pub(super) loading: Option<u64>,
    pub(super) error: Option<String>,
    pub(super) epoch: u64,
    pub(super) disk: Option<DiskChange>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum DiskChange {
    Changed { text: Arc<str>, revision: String },
    Unavailable(String),
}

impl Buffer {
    pub(super) fn dirty(&self) -> bool {
        matches!(&self.content, Some(BufferContent::Text(text)) if text.draft != text.saved)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Pane {
    Files,
    Editor,
    Runs,
    Preview,
}

impl Pane {
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::Editor => "editor",
            Self::Runs => "runs",
            Self::Preview => "preview",
        }
    }
}

#[derive(Clone, PartialEq)]
pub(super) enum Confirm {
    Close(String),
    Reload(String),
    Replace(String, String),
}

#[derive(Clone)]
pub(super) struct Bench {
    pub(super) scope: ScopeId,
    pub(super) state: Signal<AppState>,
    pub(super) workspace: Arc<Workspace>,
    pub(super) layout: Signal<Option<Layout>>,
    pub(super) layout_error: Signal<Option<String>>,
    pub(super) layout_status: LayoutStatus,
    pub(super) buffers: Signal<HashMap<String, Buffer>>,
    pub(super) read_number: Signal<u64>,
    pub(super) pane: Signal<Pane>,
    pub(super) confirm: Signal<Option<Confirm>>,
    pub(super) dragging: Signal<Option<String>>,
    pub(super) comparison: Signal<Option<String>>,
    pub(super) watch_error: Signal<Option<String>>,
    pub(super) tab_limit_notice: Signal<bool>,
}

impl Bench {
    pub(super) fn spawn(
        &self,
        task: impl Future<Output = ()> + 'static,
    ) {
        // Tab changes replace the editor, not the project owning these tasks and buffers.
        Runtime::current().spawn(self.scope, task);
    }
    pub(super) fn locked(&self) -> bool {
        self.state.peek().workspace_locked()
    }

    pub(super) fn root(&self) -> anyhow::Result<PathBuf> {
        anyhow::ensure!(
            !self.workspace.folder.trim().is_empty(),
            "У проекта не задана папка."
        );
        Ok(PathBuf::from(&self.workspace.folder))
    }

    pub(super) fn load_layout(&self) {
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

    pub(super) fn change_layout(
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

    pub(super) fn activate(
        &mut self,
        path: String,
        from_files: bool,
    ) {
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

    pub(super) fn reorder(
        &mut self,
        path: &str,
        step: isize,
    ) {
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

    pub(super) fn place_tab(
        &mut self,
        from: &str,
        at: &str,
    ) {
        self.change_layout(|layout| {
            move_tab(&mut layout.tabs, from, at)
        });
    }

    pub(super) fn close(&mut self, path: &str) {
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

    pub(super) fn discard_action(
        &mut self,
        action: Confirm,
    ) {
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

    pub(super) fn run_action(&mut self, action: Confirm) {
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

    pub(super) fn sync_dirty(&mut self) {
        let dirty =
            self.buffers.peek().values().any(Buffer::dirty);
        if self.state.peek().workspace_unsaved != dirty {
            self.state.write().workspace_unsaved = dirty;
        }
    }

    pub(super) fn apply_edit(&mut self, edit: EditorEdit) {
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

    pub(super) async fn observe_disk(&mut self) {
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
                Ok(Document::Text { revision, text, .. }) if revision != expected => Some(DiskChange::Changed { text: text.into(), revision }),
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

    pub(super) async fn monitor_disk(
        &mut self,
        files: Vec<String>,
    ) {
        self.watch_error.set(None);
        if files.is_empty() {
            return;
        }
        if !crate::services::platform_capabilities::capabilities()
            .workspace_watch
            .is_supported()
        {
            self.observe_disk().await;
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

    pub(super) fn merge_disk(&mut self, path: &str) {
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

    pub(super) fn read_document(&self, path: String) {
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

    pub(super) fn save_with_expected(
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
