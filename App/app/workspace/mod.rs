// Описание: Объявления модулей workspace в общей структуре приложения.
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod code_editor;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod file_compare;
pub mod project_editor;
#[cfg(target_os = "linux")]
mod project_runs;
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(crate) mod workbench;
pub mod workspace_browser;
