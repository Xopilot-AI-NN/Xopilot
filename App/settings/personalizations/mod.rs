// Описание: Объявления модулей personalizations в общей структуре приложения.
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod external_editor;
pub mod main;
pub mod memory;
