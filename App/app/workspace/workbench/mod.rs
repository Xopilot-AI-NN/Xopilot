// Файл: App/app/workspace/workbench/mod.rs
// Описание: Рабочая область проекта: дерево файлов, редактор, предпросмотр и разметка панелей.
mod bench;
mod editor_panel;
mod file_panel;
mod layout_queue;
mod panels;
mod preview;
mod terminal_panel;

pub(crate) use panels::WorkspaceFrame;

#[cfg(target_os = "linux")]
mod pty;
