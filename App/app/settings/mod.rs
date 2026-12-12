// Описание: Объявления модулей settings в общей структуре приложения.
pub mod api_settings;
#[cfg(all(
    feature = "desktop",
    not(target_os = "android")
))]
pub(crate) mod pet_settings;
