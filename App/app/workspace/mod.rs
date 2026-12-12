// Описание: Объявления модулей workspace в общей структуре приложения.
#[cfg(target_os = "linux")]
mod code_editor;
#[cfg(target_os = "linux")]
mod file_compare;
pub mod project_editor;
#[cfg(target_os = "linux")]
mod project_runs;
#[cfg(target_os = "linux")]
pub(crate) mod workbench;
pub mod workspace_browser;
