// Описание: Объявления модулей shared в общей структуре приложения.
pub mod activity_dock;
#[cfg(target_os = "android")]
pub(in crate::app) mod android_drawer;
pub mod components;
pub mod dialog;
pub mod icons;
pub mod live_model;
#[cfg(target_os = "android")]
pub mod mobile_viewport;
pub mod notification_lifetime;
pub mod popover;
pub mod progress;
pub mod select;
pub mod session_lifecycle;
pub(crate) mod snippets;
pub mod static_assets;
pub mod unsaved;
pub(crate) mod virtual_models;
