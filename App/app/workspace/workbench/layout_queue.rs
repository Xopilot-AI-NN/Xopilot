// Описание: Ограничения раскладки, очередь сохранения в БД и валидация вкладок.
use crate::services::{
    db::Store,
    runtime::{blocking, runtime},
    workspace_layout::{self, Layout},
    workspaces::Workspace,
};
use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::sync::{mpsc, oneshot, watch};

pub(super) const FILE_LIMIT: usize = 200;
// The layout store keeps at most this many tabs and recent paths.
pub(super) const TAB_LIMIT: usize = 32;
pub(super) const RECENT_LIMIT: usize = 16;
pub(super) const FILES_WIDTH: (u16, u16) = (160, 360);
pub(super) const EDITOR_WIDTH: (u16, u16) = (260, 720);

pub(super) type LayoutStatus =
    watch::Sender<Option<String>>;

pub(super) enum LayoutJob {
    Load(
        Store,
        Arc<Workspace>,
        oneshot::Sender<anyhow::Result<Layout>>,
    ),
    Save(Store, Arc<Workspace>, Layout, LayoutStatus),
}

pub(super) fn layout_queue()
-> &'static mpsc::Sender<LayoutJob> {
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

pub(super) fn select_valid_tabs(layout: &mut Layout) {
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
