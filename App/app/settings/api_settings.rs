// Файл: App/app/settings/api_settings.rs
// Описание: Gemini, OpenRouter и любой совместимый сервер, в том числе локальный.
use crate::{
    app::{
        shared::icons,
        state::{self, AppState},
    },
    services::{
        self,
        api_chat::{self, ApiConfig, onefast},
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
    let mut active_config =
        use_signal(|| None::<ApiConfig>);
    let mut loaded = use_signal(|| false);
    let mut saving = use_signal(|| false);
    let mut status = use_signal(String::new);
    let mut form_error = use_signal(String::new);
    let mut dirty = use_signal(|| false);
    let onefast_dirty = use_signal(|| false);
    crate::app::shared::unsaved::use_unsaved_when(
        move || dirty() || onefast_dirty(),
    );
    use_future(move || async move {
        let result = async {
            let store = state::store(state)?;
            let config =
                services::runtime::blocking(move || {
                    api_chat::configuration(&store)
                })
                .await?;
            if !config.url.is_empty()
                || !config.model.is_empty()
            {
                active_config.set(Some(config));
            }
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
    let has_values = !url.read().is_empty()
        || !model.read().is_empty()
        || !key.read().is_empty();
    let key_visible = *show_key.read();
    let current_saved = active_config.read().clone();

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
                                form_error.set(String::new());
                                dirty.set(false);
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
                if let Some(saved_cfg) = current_saved {
                    div {
                        class: "api-active-bar",
                        div {
                            class: "api-active-copy",
                            span { class: "api-active-dot" }
                            span { "Текущая: " }
                            strong { "{saved_cfg.model}" }
                        }
                        button {
                            class: "api-load-btn",
                            r#type: "button",
                            disabled: locked,
                            onclick: move |_| {
                                url.set(saved_cfg.url.clone());
                                model.set(saved_cfg.model.clone());
                                key.set(saved_cfg.key.clone());
                                trust.set(saved_cfg.http_private);
                                show_key.set(false);
                                probe.set(None);
                                status.set(String::new());
                                form_error.set(String::new());
                                dirty.set(false);
                            },
                            "Загрузить в форму"
                        }
                    }
                }
            }

            OneFastCard { locked, dirty: onefast_dirty, saving,
                on_selected: move |config| active_config.set(Some(config)),
            }
            div {
                class: "api-card",
                div { class: "api-section-label", "Провайдер" }
                div {
                    class: "api-presets-grid",
                    for (label, kind, endpoint) in PROVIDERS.iter().copied() {
                        button {
                            class: if url.read().trim_end_matches('/') == endpoint {
                                "api-preset-btn active"
                            } else {
                                "api-preset-btn"
                            },
                            r#type: "button",
                            "aria-pressed": url.read().trim_end_matches('/') == endpoint,
                            disabled: locked,
                            onclick: move |_| {
                                // Смена провайдера не переносит ему ключ от прежнего подключения.
                                if url.peek().trim_end_matches('/') != endpoint {
                                    key.set(String::new());
                                    trust.set(false);
                                    probe.set(None);
                                }
                                url.set(endpoint.into());
                                status.set(String::new());
                                form_error.set(String::new());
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
                            if !api_chat::private_http_hint(&next) {
                                trust.set(false);
                            }
                            probe.set(None);
                            status.set(String::new());
                            form_error.set(String::new());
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
                            status.set(String::new());
                            form_error.set(String::new());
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
                                status.set(String::new());
                                form_error.set(String::new());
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
                                    status.set(String::new());
                                    form_error.set(String::new());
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
                Some(Ok(models)) => rsx! {
                    div {
                        class: "api-probe-box",
                        role: "status",
                        div {
                            class: "api-probe-header",
                            icons::build_icon { name: "check" }
                            if models.is_empty() {
                                span { "Подключение работает, но сервер не вернул список моделей" }
                            } else {
                                span { "Подключение работает · выберите модель ({models.len()}):" }
                            }
                        }
                        if !models.is_empty() {
                            div {
                                class: "api-probe-models",
                                for item in models.iter().cloned() {
                                    button {
                                        class: if *model.read() == item {
                                            "api-probe-chip active"
                                        } else {
                                            "api-probe-chip"
                                        },
                                        r#type: "button",
                                        disabled: locked,
                                        onclick: move |_| {
                                            model.set(item.clone());
                                            status.set(String::new());
                                            form_error.set(String::new());
                                            dirty.set(true);
                                        },
                                        "{item}"
                                    }
                                }
                            }
                        }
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

            if !form_error.read().is_empty() {
                div {
                    class: "api-banner error",
                    role: "alert",
                    icons::build_icon { name: "info_outline" }
                    span { "{form_error}" }
                }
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
                        form_error.set(String::new());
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
                        form_error.set(String::new());
                        status.set(String::new());
                        spawn(async move {
                            let result: anyhow::Result<()> = async {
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
                                }
                                let model_name = saved.model.clone();
                                let missing_trust = api_chat::private_http_hint(&saved.url) && !saved.http_private;
                                active_config.set(Some(saved));
                                dirty.set(false);
                                status.set(if missing_trust {
                                    format!("Модель «{model_name}» сохранена. Включите доверие HTTP для отправки запросов")
                                } else {
                                    format!("Модель «{model_name}» сохранена и выбрана")
                                });
                                Ok(())
                            }.await;
                            saving.set(false);
                            if let Err(err) = result {
                                form_error.set(format!("{err:#}"));
                            }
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

#[component]
fn OneFastCard(
    locked: bool,
    mut dirty: Signal<bool>,
    mut saving: Signal<bool>,
    on_selected: EventHandler<ApiConfig>,
) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut key = use_signal(String::new);
    let mut loading = use_signal(|| true);
    let mut connected = use_signal(|| false);
    let mut catalog = use_signal(|| None::<Vec<String>>);
    let mut query = use_signal(String::new);
    let mut selected = use_signal(String::new);
    let mut error = use_signal(String::new);
    let mut status = use_signal(String::new);

    use_future(move || async move {
        let result = async {
            let store = state::store(state)?;
            let check = store.clone();
            connected.set(
                services::runtime::blocking(move || {
                    onefast::is_connected(&check)
                })
                .await?,
            );
            if !connected() {
                return Ok(None);
            }
            services::runtime::background(onefast::connect(
                store,
                String::new(),
            ))
            .await
        }
        .await;
        match result {
            Ok(models) => catalog.set(models),
            Err(cause) => error.set(format!("{cause:#}")),
        }
        loading.set(false);
    });

    let search = query().trim().to_lowercase();
    let catalogs = catalog.read();
    let models = catalogs
        .as_ref()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let matches = models
        .iter()
        .filter(|model| {
            model.to_lowercase().contains(&search)
        })
        .collect::<Vec<_>>();
    let visible = std::iter::once((
        String::new(),
        "Выберите модель".into(),
    ))
    .chain(
        matches
            .iter()
            .take(60)
            .map(|&model| (model.clone(), model.clone())),
    )
    .collect::<Vec<_>>();
    rsx! {
        section { class: "api-card onefast-card", "aria-labelledby": "onefast-title",
            div { class: "api-title-group",
                span { class: "api-title-badge", icons::build_icon { name: "bolt" } }
                h2 { id: "onefast-title", "OneFast" }
            }
            form {
                onsubmit: move |event| {
                    event.prevent_default();
                    if locked || loading() || !connected() && key.read().trim().is_empty() {
                        return;
                    }
                    let entered = key.peek().trim().to_owned();
                    loading.set(true);
                    error.set(String::new());
                    status.set(String::new());
                    spawn(async move {
                        let result = async {
                            let store = state::store(state)?;
                            services::runtime::background(onefast::connect(store, entered)).await
                        }.await;
                        match result {
                            Ok(models) => {
                                connected.set(models.is_some());
                                catalog.set(models);
                                key.set(String::new());
                                dirty.set(false);
                                selected.set(String::new());
                            }
                            Err(cause) => error.set(format!("{cause:#}")),
                        }
                        loading.set(false);
                    });
                },
                label { class: "field api-field",
                    span { class: "api-field-label", "API-ключ OneFast" }
                    input { r#type: "password", autocomplete: "off", id: "onefast-key",
                        placeholder: if connected() { "Сохранён · введите новый для замены" } else { "sk-…" },
                        value: "{key}", maxlength: 512, disabled: locked || loading(),
                        oninput: move |event| {
                            let value = event.value();
                            dirty.set(!value.trim().is_empty());
                            key.set(value);
                        }
                    }
                }
                button { class: "button api-action-btn", r#type: "submit",
                    disabled: locked || loading() || !connected() && key.read().trim().is_empty(),
                    if loading() { "Загружаем модели…" }
                    else if connected() && key.read().trim().is_empty() { "Обновить модели OneFast" }
                    else { "Подключить OneFast" }
                }
            }
            if catalogs.is_some() {
                div { class: "api-probe-box",
                    small { role: "status", "Доступно моделей OneFast · {models.len()}" }
                    label { class: "field api-field",
                        span { class: "api-field-label", "Поиск моделей OneFast" }
                        input { r#type: "search", value: "{query}", disabled: loading(),
                            oninput: move |event| {
                                query.set(event.value());
                                selected.set(String::new());
                            }
                        }
                    }
                    crate::app::shared::select::build_select {
                        id: "onefast-model", label: "Модель OneFast", value: selected(),
                        options: visible, disabled: loading() || locked || matches.is_empty(),
                        onchange: move |value| selected.set(value),
                    }
                    if matches.len() > 60 {
                        small { "Уточните поиск, чтобы увидеть остальные модели." }
                    }
                    button { class: "button primary api-action-btn", r#type: "button",
                        disabled: locked || loading() || selected.read().is_empty() || dirty(),
                        onclick: move |_| {
                            if locked || saving() || loading() || dirty() || state.peek().any_busy() { return; }
                            let model = selected();
                            saving.set(true);
                            error.set(String::new());
                            status.set(String::new());
                            spawn(async move {
                                let result = async {
                                    let store = state::store(state)?;
                                    services::runtime::blocking(move || onefast::select(&store, model)).await
                                }.await;
                                match result {
                                    Ok(config) => {
                                        {
                                            let mut app = state.write();
                                            app.model = config.model.clone();
                                            app.model_local = false;
                                            app.model_connection_changed();
                                        }
                                        status.set(format!("Выбрана модель {}", config.model));
                                        on_selected.call(config);
                                    }
                                    Err(cause) => error.set(format!("{cause:#}")),
                                }
                                saving.set(false);
                            });
                        },
                        "Использовать модель OneFast"
                    }
                }
            }
            if !error.read().is_empty() { p { class: "api-banner error", role: "alert", "{error}" } }
            if !status.read().is_empty() { p { class: "api-banner info", role: "status", "{status}" } }
        }
    }
}
