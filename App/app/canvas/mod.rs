// Описание: Объявления модулей canvas в общей структуре приложения.
pub mod canvas_editor;
mod drawing;
#[cfg(all(target_os = "linux", feature = "desktop"))]
mod web_preview;
