use crate::app::i18n::tr;
use crate::{
    app::{
        shared::icons,
        state::{self, AppState, Screen},
    },
    services,
    services::profiles::Usage,
};
use dioxus::prelude::*;

fn size_label(bytes: u64) -> String {
    match bytes {
        0 => "0 Б".into(),
        1..=1023 => format!("{bytes} Б"),
        1024..=1_048_575 => {
            format!("{:.1} КиБ", bytes as f64 / 1024.0)
        }
        1_048_576..=1_073_741_823 => {
            format!("{:.1} МиБ", bytes as f64 / 1_048_576.0)
        }
        _ => format!(
            "{:.2} ГиБ",
            bytes as f64 / 1_073_741_824.0
        ),
    }
    .replace('.', ",")
}

#[component]
pub(super) fn build_storage() -> Element {
    let state = use_context::<Signal<AppState>>();
    let mut usage = use_resource(move || async move {
        let store = state::store(state)?;
        services::runtime::blocking(move || {
            let root = services::paths::app_data_dir()?;
            services::profiles::usage(&store, &root)
        })
        .await
    });
    let measured = usage.read();
    rsx! {
        div { class: "storage-privacy-page",
            section { class: "storage-privacy-card storage-summary", "aria-labelledby": "local-storage-title",
                div { class: "settings-panel-icon", icons::build_icon { name: "storage" } }
                div { class: "storage-summary-copy",
                    h2 { id: "local-storage-title", "Данные на устройстве" }
                    match measured.as_ref() {
                        Some(Ok(stats)) => rsx! {
                            strong { class: "storage-total", "{size_label(stats.bytes)}" }
                            p { "Примерно, без весов моделей и среды их запуска." }
                        },
                        Some(Err(_)) => rsx! { p { role: "status", "Не удалось подсчитать объём данных." } },
                        None => rsx! { p { role: "status", "Подсчитываем данные…" } },
                    }
                }
                if measured.is_some() {
                    button { class: "button", onclick: move |_| usage.restart(), "Обновить подсчёт" }
                }
            }
            if let Some(Ok(stats)) = measured.as_ref() {
                StorageBreakdown { stats: stats.clone() }
            }
            section { class: "storage-privacy-card", "aria-labelledby": "manage-storage-title",
                h2 { id: "manage-storage-title", "Управление данными" }
                div { class: "settings-panel-actions",
                    PanelAction { icon: "history", label: "Управлять историей", description: "Просмотр и удаление чатов", onclick: move |_| state::select_settings_section(state, Some(3)) }
                    PanelAction { icon: "download_outlined", label: "Управлять моделями", description: "Каталог локальных моделей", onclick: move |_| state::select_settings_section(state, Some(2)) }
                }
            }
        }
    }
}

#[component]
fn StorageBreakdown(stats: Usage) -> Element {
    let rows = [
        (
            "database",
            "База приложения",
            stats.storage.database,
        ),
        ("materials", "Вложения", stats.storage.materials),
        (
            "exports",
            "Экспортированные файлы",
            stats.storage.exports,
        ),
        ("cache", "Кэш медиа", stats.storage.media_cache),
        ("other", "Прочие данные", stats.storage.other),
    ];
    rsx! {
        section { class: "storage-privacy-card", "aria-labelledby": "storage-breakdown-title",
            div { class: "storage-breakdown-header",
                h2 { id: "storage-breakdown-title", "Что занимает место" }
                span { "{stats.chats} — чаты · {stats.messages} — сообщения" }
            }
            if stats.bytes > 0 {
                div { class: "storage-breakdown-bar", "aria-hidden": "true",
                    for (category, _, bytes) in rows.into_iter().filter(|row| row.2 > 0) {
                        span { key: "{category}", "data-category": category, style: "flex-grow: {bytes}" }
                    }
                }
            }
            dl { class: "storage-breakdown-list",
                for (category, name, bytes) in rows {
                    div { key: "{category}", "data-category": category,
                        dt { span { class: "storage-breakdown-dot", "aria-hidden": "true" } "{name}" }
                        dd { "{size_label(bytes)}" }
                    }
                }
            }
        }
    }
}

#[component]
pub(super) fn build_privacy() -> Element {
    let state = use_context::<Signal<AppState>>();
    let (mode, label, description) = {
        let app = state.read();
        if app.model.is_empty() {
            (
                "unset",
                "Модель не выбрана",
                "Выберите модель, чтобы начать диалог.",
            )
        } else if app.model_local {
            (
                "local",
                "Локальная модель",
                "Запрос к модели обрабатывается на устройстве.",
            )
        } else {
            (
                "api",
                "Подключение через API",
                "Ответы генерирует выбранный API-сервер.",
            )
        }
    };
    let privacy_blur = state.read().privacy_blur_media;
    rsx! {
        div { class: "storage-privacy-page",
            section { class: "storage-privacy-card storage-summary privacy-summary", "aria-labelledby": "privacy-mode-title",
                div { class: "settings-panel-icon", icons::build_icon { name: "lock_outline" } }
                div { class: "storage-summary-copy",
                    h2 { id: "privacy-mode-title", "Режим обработки запросов" }
                    strong { class: "privacy-mode", "data-mode": mode, "{label}" }
                    p { "{description}" }
                }
            }
            section { class: "storage-privacy-card", "aria-labelledby": "privacy-visual-title",
                h2 { id: "privacy-visual-title", "Приватный режим" }
                div { class: "settings-panel-actions",
                    button {
                        class: "settings-navigation-row",
                        r#type: "button",
                        role: "switch",
                        "aria-label": "Приватный режим",
                        "aria-checked": privacy_blur.to_string(),
                        onclick: move |_| {
                            let mut state = state;
                            let next = !state.peek().privacy_blur_media;
                            let result = state::store(state).and_then(|store| store.with(|db| {
                                Ok(db.set_setting("privacy_blur_media", if next { "true" } else { "false" })?)
                            }));
                            if result.is_ok() {
                                state.write().privacy_blur_media = next;
                            }
                            state::report(state, result);
                        },
                        div { class: "settings-panel-icon", icons::build_icon { name: "visibility_off" } }
                        span { class: "settings-row-copy",
                            strong { "Размывать миниатюры" }
                            small { "Скрывает превью материалов блюром (~85%) в строке ввода и чате" }
                        }
                        span { if privacy_blur { "Вкл" } else { "Выкл" } }
                    }
                }
            }
            div { class: "storage-privacy-notes",
                section { class: "storage-privacy-card",
                    h2 { icons::build_icon { name: "storage" } "На устройстве" }
                    p { "История чатов, настройки и ключ API хранятся в зашифрованной базе SQLCipher. Файлы вне базы, включая экспорт, не защищены её шифрованием." }
                }
                section { class: "storage-privacy-card",
                    h2 { icons::build_icon { name: "api" } "Сетевые запросы" }
                    p { "При использовании внешнего API запрос и контекст, включая передаваемые вложения, уходят выбранному провайдеру. Веб-поиск агента отправляет поисковые запросы отдельно, даже с локальной моделью." }
                }
            }
            Permissions {}
            section { class: "storage-privacy-card", "aria-labelledby": "privacy-controls-title",
                h2 { id: "privacy-controls-title", "Управление конфиденциальностью" }
                div { class: "settings-panel-actions",
                    PanelAction { icon: "memory", label: "Управлять памятью", description: "Что приложение запоминает о вас", onclick: move |_| state::navigate(state, Screen::Memory) }
                    PanelAction { icon: "api", label: "Настроить API", description: "Куда отправляются запросы", onclick: move |_| state::navigate(state, Screen::Api) }
                    PanelAction { icon: "person_outline", label: tr("Профиль и аккаунт"), description: "Настройки профиля и входа", onclick: move |_| state::navigate(state, Screen::Account) }
                    PanelAction { icon: "description", label: "О приложении и диагностика", description: "Диагностический архив", onclick: move |_| state::select_settings_section(state, Some(5)) }
                }
            }
        }
    }
}

#[component]
fn Permissions() -> Element {
    rsx! {
        section { class: "storage-privacy-card", "aria-labelledby": "privacy-permissions-title",
            h2 { id: "privacy-permissions-title", {tr("Разрешения")} }
            div { class: "settings-panel-actions", PermissionRows {} }
        }
    }
}

#[cfg(not(target_os = "android"))]
#[component]
fn PermissionRows() -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut device = use_resource(move || async move {
        let store = state::store(state)?;
        services::runtime::blocking(move || {
            services::pc_session::allowed(&store)
        })
        .await
    });
    let (device_allowed, supported, notifications) = (
        device
            .read()
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .copied(),
        services::platform_capabilities::capabilities()
            .computer_control
            .is_supported(),
        !state.read().notifications_muted,
    );
    rsx! {
                    button { class: "settings-navigation-row", r#type: "button", role: "switch", "aria-label": tr("Уведомления приложения"),
                        "aria-checked": notifications.to_string(),
                        onclick: move |_| {
                            let next = state.peek().notifications_muted;
                            let result = state::store(state).and_then(|store| store.with(|db| {
                                Ok(db.set_setting("app_notifications", if next { "true" } else { "false" })?)
                            }));
                            if result.is_ok() {
                                state.write().notifications_muted = !next;
                            }
                            state::report(state, result);
                        },
                        div { class: "settings-panel-icon", icons::build_icon { name: "notifications_none" } }
                        span { class: "settings-row-copy", strong { {tr("Уведомления приложения")} } small { "Показывать уведомления о завершённых действиях" } }
                        span { if notifications { "Вкл" } else { "Выкл" } }
                    }
                    button { class: "settings-navigation-row", r#type: "button", role: "switch", "aria-label": "Управление устройством",
                        "aria-checked": (supported && device_allowed == Some(true)).to_string(),
                        disabled: !supported || device_allowed.is_none(),
                        onclick: move |_| {
                            let Some(allowed) = device_allowed else { return };
                            let result = state::store(state).and_then(|store| {
                                store.with(|db| Ok(db.set_setting(services::pc_session::DEVICE_CONTROL_SETTING, if allowed { "false" } else { "true" })?))?;
                                if allowed { services::pc_session::revoke(&store); }
                                Ok(())
                            });
                            if result.is_ok() { device.restart(); }
                            state::report(state, result);
                        },
                        div { class: "settings-panel-icon", icons::build_icon { name: "devices" } }
                        span { class: "settings-row-copy", strong { "Управление устройством" }
                            small { if supported { "Агент запрашивает доступ перед действием" } else { "Недоступно в этой сборке" } }
                        }
                        span { if device_allowed == Some(true) && supported { "Вкл" } else { "Выкл" } }
                    }
    }
}

#[cfg(target_os = "android")]
#[component]
fn PermissionRows() -> Element {
    let app = use_context::<Signal<AppState>>();
    rsx! {
            PanelAction { icon: "notifications_none", label: tr("Уведомления приложения"), description: "Настройки уведомлений Android",
                onclick: move |_| state::report(app, services::android::open_permission_settings(true)) }
            PanelAction { icon: "devices", label: "Управление устройством", description: "Системные разрешения Xopilot",
                onclick: move |_| state::report(app, services::android::open_permission_settings(false)) }
        PanelAction { icon: "notifications", label: "Чтение уведомлений", description: "Доступ Xopilot к активным уведомлениям Android",
            onclick: move |_| state::report(app, services::android::open_notification_access()) }
    }
}

#[component]
fn PanelAction(
    icon: &'static str,
    label: &'static str,
    description: &'static str,
    onclick: EventHandler<MouseEvent>,
) -> Element {
    rsx! {
        button {
            class: "settings-navigation-row",
            title: label,
            "aria-label": label,
            onclick: move |event| onclick.call(event),
            div { class: "settings-panel-icon", icons::build_icon { name: icon } }
            span { class: "settings-row-copy", strong { "{label}" } small { "{description}" } }
            icons::build_icon { name: "chevron_right" }
        }
    }
}
