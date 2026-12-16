// Файл: App/app/settings/api_settings.rs
// Описание: Gemini, OpenRouter и любой совместимый сервер, в том числе локальный.
use crate::{
    app::{
        shared::icons,
        state::{self, AppState},
    },
    services::{
        self,
        api_chat::{self, ApiConfig},
    },
};
use dioxus::prelude::*;

const PROVIDERS: &[(&str, &str, &str)] = &[
    (
        "Google AI Studio",
        "Облако",
        "https://generativelanguage.googleapis.com/v1beta/openai",
    ),
    (
        "OpenRouter",
        "Облако",
        "https://openrouter.ai/api/v1",
    ),
    (
        "llama-server",
        "Локально",
        "http://127.0.0.1:8080/v1",
    ),
    ("Ollama", "Локально", "http://127.0.0.1:11434/v1"),
];

/// Редактирует провайдера API, адрес, модель и защищённый ключ.
#[component]
pub fn build_api_settings() -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut url = use_signal(String::new);
    let mut model = use_signal(String::new);
    let mut key = use_signal(String::new);
    let mut show_key = use_signal(|| false);
    let mut trust = use_signal(|| false);
    let mut checking = use_signal(|| false);
    let mut probe =
        use_signal(|| None::<Result<Vec<String>, String>>);
    let mut loaded = use_signal(|| false);
    let mut saving = use_signal(|| false);
    let mut status = use_signal(String::new);
    let mut dirty = use_signal(|| false);
    crate::app::shared::unsaved::use_unsaved(dirty);
    use_future(move || async move {
        let result = async {
            let store = state::store(state)?;
            let config =
                services::runtime::blocking(move || {
                    api_chat::configuration(&store)
                })
                .await?;
            url.set(config.url);
            model.set(config.model);
            key.set(config.key);
            trust.set(config.http_private);
            probe.set(None);
            loaded.set(true);
            Ok(())
        }
        .await;
        loaded.set(true);
        state::report(state, result);
    });
    let app = state.read();
    let busy = app.busy || app.live_active || app.uploading;
    drop(app);
    let locked = busy || !*loaded.read() || *saving.read();
    let needs_trust =
        api_chat::private_http_hint(&url.read());
    let joined = probe
        .read()
        .as_ref()
        .and_then(|probe| probe.as_ref().ok())
        .map_or_else(String::new, |models| {
            models.join(", ")
        });
    let has_values =
        !url.read().is_empty() || !model.read().is_empty();
    let key_visible = *show_key.read();

    rsx! {
        section {
            class: "api-settings",
            div {
                class: "api-card api-intro-card",
                div {
                    class: "api-header-row",
                    div {
                        class: "api-title-group",
                        span {
                            class: "api-title-badge",
                            icons::build_icon { name: "api" }
                        }
                        h2 { "Модель и API" }
                    }
                    if has_values {
                        button {
                            class: "api-reset-btn",
                            r#type: "button",
                            disabled: locked,
                            onclick: move |_| {
                                url.set(String::new());
                                model.set(String::new());
                                key.set(String::new());
                                show_key.set(false);
                                trust.set(false);
                                probe.set(None);
                                status.set(String::new());
                                dirty.set(true);
                            },
                            icons::build_icon { name: "add" }
                            span { "Новое подключение" }
                        }
                    }
                }
                p {
                    class: "api-subtitle",
                    "Сохранённая модель появится в каталоге. У каждой модели свой ключ в зашифрованной базе; запросы идут напрямую выбранному провайдеру."
                }
            }

            div {
                class: "api-card",
                div { class: "api-section-label", "Провайдер" }
                div {
                    class: "api-presets-grid",
                    for (label, kind, endpoint) in PROVIDERS.iter().copied() {
                        button {
                            class: if *url.read() == endpoint {
                                "api-preset-btn active"
                            } else {
                                "api-preset-btn"
                            },
                            r#type: "button",
                            "aria-pressed": *url.read() == endpoint,
                            disabled: locked,
                            onclick: move |_| {
                                // Смена провайдера не переносит ему ключ от прежнего подключения.
                                if *url.peek() != endpoint {
                                    key.set(String::new());
                                    trust.set(false);
                                    probe.set(None);
                                }
                                url.set(endpoint.into());
                                dirty.set(true);
                            },
                            strong { "{label}" }
                            small { "{kind}" }
                        }
                    }
                }
            }

            div {
                class: "api-card api-fields-card",
                div { class: "api-section-label", "Параметры подключения" }
                label {
                    class: "field api-field",
                    span { class: "api-field-label", "Адрес API" }
                    input {
                        r#type: "url",
                        value: "{url}",
                        placeholder: "https://example.com/v1",
                        disabled: locked,
                        oninput: move |e| {
                            let next = e.value();
                            if next != *url.peek() {
                                key.set(String::new());
                                trust.set(false);
                                probe.set(None);
                            }
                            url.set(next);
                            dirty.set(true);
                        },
                    }
                }
                label {
                    class: "field api-field",
                    span { class: "api-field-label", "Идентификатор модели" }
                    input {
                        value: "{model}",
                        placeholder: "Идентификатор из каталога провайдера",
                        disabled: locked,
                        oninput: move |e| {
                            model.set(e.value());
                            dirty.set(true);
                        },
                    }
                }
                label {
                    class: "field api-field",
                    span { class: "api-field-label", "API-ключ" }
                    div {
                        class: "api-key-wrap",
                        input {
                            r#type: if key_visible { "text" } else { "password" },
                            autocomplete: "off",
                            placeholder: "Вставьте секретный ключ",
                            value: "{key}",
                            disabled: locked,
                            oninput: move |e| {
                                key.set(e.value());
                                dirty.set(true);
                            },
                        }
                        button {
                            class: "api-key-toggle",
                            r#type: "button",
                            "aria-label": if key_visible { "Скрыть ключ" } else { "Показать ключ" },
                            "aria-pressed": key_visible,
                            disabled: locked,
                            onclick: move |_| show_key.set(!key_visible),
                            if key_visible {
                                svg {
                                    width: "18",
                                    height: "18",
                                    view_box: "0 0 24 24",
                                    fill: "none",
                                    stroke: "currentColor",
                                    stroke_width: "2",
                                    stroke_linecap: "round",
                                    stroke_linejoin: "round",
                                    path { d: "M17.94 17.94A10.07 10.07 0 0 1 12 20c-7 0-11-8-11-8a18.45 18.45 0 0 1 5.06-5.94" }
                                    path { d: "M9.9 4.24A9.12 9.12 0 0 1 12 4c7 0 11 8 11 8a18.5 18.5 0 0 1-2.16 3.19" }
                                    line { x1: "1", y1: "1", x2: "23", y2: "23" }
                                }
                            } else {
                                svg {
                                    width: "18",
                                    height: "18",
                                    view_box: "0 0 24 24",
                                    fill: "none",
                                    stroke: "currentColor",
                                    stroke_width: "2",
                                    stroke_linecap: "round",
                                    stroke_linejoin: "round",
                                    path { d: "M1 12s4-8 11-8 11 8 11 8-4 8-11 8-11-8-11-8z" }
                                    circle { cx: "12", cy: "12", r: "3" }
                                }
                            }
                        }
                    }
                }
                if needs_trust {
                    div {
                        class: "api-trust-box",
                        label {
                            class: "api-trust-toggle",
                            input {
                                r#type: "checkbox",
                                checked: *trust.read(),
                                disabled: locked,
                                onchange: move |event| {
                                    trust.set(event.checked());
                                    probe.set(None);
                                    dirty.set(true);
                                },
                            }
                            span { "Доверять HTTP в частной сети" }
                        }
                        p {
                            class: "api-trust-note",
                            role: "note",
                            "Адрес в частной сети (10.x, 172.16–31.x, 192.168.x). Запросы и API-ключ пойдут без шифрования: включайте только для собственных серверов. HTTPS надёжнее. Имена вроде server.local использовать нельзя — укажите IP."
                        }
                    }
                }
            }

            match probe.read().as_ref() {
                Some(Ok(_models)) => rsx! {
                    div {
                        class: "api-banner success",
                        role: "status",
                        icons::build_icon { name: "check" }
                        span { "Подключение работает. Модели: {joined} (совместимость чата не проверялась)" }
                    }
                },
                Some(Err(error)) => rsx! {
                    div {
                        class: "api-banner error",
                        role: "alert",
                        icons::build_icon { name: "info_outline" }
                        span { "{error}" }
                    }
                },
                None => rsx! {},
            }

            if !status.read().is_empty() {
                div {
                    class: "api-banner info",
                    role: "status",
                    icons::build_icon { name: "check" }
                    span { "{status}" }
                }
            }

            div {
                class: "api-actions",
                button {
                    class: "button api-action-btn",
                    r#type: "button",
                    disabled: locked || *checking.read(),
                    onclick: move |_| {
                        if *checking.peek() || state.peek().busy { return; }
                        let config = ApiConfig {
                            url: url.peek().clone(),
                            model: model.peek().clone(),
                            key: key.peek().clone(),
                            http_private: *trust.peek(),
                        };
                        checking.set(true);
                        probe.set(None);
                        spawn(async move {
                            let result = services::runtime::background(
                                async move { api_chat::check_connection(&config).await },
                            ).await;
                            checking.set(false);
                            probe.set(Some(result.map_err(|error| format!("{error:#}"))));
                        });
                    },
                    icons::build_icon {
                        name: if *checking.read() { "hourglass_empty" } else { "refresh" }
                    }
                    span {
                        if *checking.read() { "Проверяем…" } else { "Проверить подключение" }
                    }
                }
                button {
                    class: "button primary api-action-btn",
                    r#type: "button",
                    disabled: locked,
                    onclick: move |_| {
                        if *saving.peek() || state.peek().busy || state.peek().live_active || state.peek().uploading { return; }
                        let config = ApiConfig {
                            url: url.peek().clone(),
                            model: model.peek().clone(),
                            key: key.peek().clone(),
                            http_private: *trust.peek(),
                        };
                        saving.set(true);
                        spawn(async move {
                            let result = async {
                                let store = state::store(state)?;
                                let saved = services::runtime::blocking(move || {
                                    api_chat::save_configuration(&store, &config)?;
                                    Ok(config)
                                }).await?;
                                {
                                    let mut app = state.write();
                                    app.model = saved.model.clone();
                                    app.model_local = false;
                                    app.model_connection_changed();
                                    app.unsaved = false;
                                }
                                url.set(saved.url);
                                model.set(saved.model);
                                key.set(saved.key);
                                dirty.set(false);
                                status.set("Настройки модели сохранены".into());
                                Ok(())
                            }.await;
                            saving.set(false);
                            state::report(state, result);
                        });
                    },
                    icons::build_icon { name: "check" }
                    span { "Сохранить модель" }
                }
            }

            div {
                class: "api-footer-note",
                icons::build_icon { name: "info_outline" }
                p {
                    "Для встроенной Gemma выберите локальную модель в каталоге. llama-server и Ollama запускаются отдельно."
                }
            }
        }
    }
}
