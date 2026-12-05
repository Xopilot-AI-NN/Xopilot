// Описание: Объявления модулей messages в общей структуре приложения.
#[cfg(all(target_os = "linux", feature = "desktop"))]
mod chat_media;
#[cfg(any(
    test,
    all(target_os = "linux", feature = "desktop")
))]
mod chat_media_source;
mod code_block;
mod generated_image;
pub mod message;
