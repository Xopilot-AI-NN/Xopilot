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
    ("OneFast", "Облако", onefast::ENDPOINT),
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
    let mut model_filter = use_signal(String::new);
    let mut onefast_connected = use_signal(|| false);
    crate::app::shared::unsaved::use_unsaved(dirty);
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
    let locked = busy
        || !*loaded.read()
        || *saving.read()
        || *checking.read();
    let is_onefast = url.read().trim_end_matches('/')
        == onefast::ENDPOINT;
    let probe_data = probe.read();
    let onefast_models = if is_onefast {
        probe_data
            .as_ref()
            .and_then(|result| result.as_ref().ok())
    } else {
        None
    };
    let reload_models =
        EventHandler::new(move |silent_if_no_key: bool| {
            let config = ApiConfig {
                url: url.peek().clone(),
                model: model.peek().clone(),
                key: key.peek().clone(),
                http_private: *trust.peek(),
            };
            let onefast_route =
                config.url.trim_end_matches('/')
                    == onefast::ENDPOINT;
            if *checking.peek() || state.peek().busy {
                return;
            }
            checking.set(true);
            probe.set(None);
            model_filter.set(String::new());
            form_error.set(String::new());
            status.set(String::new());
            spawn(async move {
                let result = async {
                    if onefast_route {
                        let store = state::store(state)?;
                        services::runtime::background(
                            onefast::connect(
                                store, config.key,
                            ),
                        )
                        .await
                    } else {
                        services::runtime::background(
                            async move {
                                api_chat::check_connection(
                                    &config,
                                )
                                .await
                                .map(Some)
                            },
                        )
                        .await
                    }
                }
                .await;
                match result {
                    Ok(Some(models)) => {
                        if onefast_route {
                            onefast_connected.set(true);
                            key.set(String::new());
                            show_key.set(false);
                        }
                        probe.set(Some(Ok(models)));
                    }
                    Ok(None) if !silent_if_no_key => {
                        form_error.set(
                            "Введите API-ключ OneFast"
                                .into(),
                        );
                    }
                    Ok(None) => {}
                    Err(error) => probe.set(Some(Err(
                        format!("{error:#}"),
                    ))),
                }
                checking.set(false);
            });
        });
    use_effect(move || {
        if !loaded()
            || state.peek().api_provider_target.is_none()
        {
            return;
        }
        let Some(endpoint) =
            state.write().api_provider_target.take()
        else {
            return;
        };
        url.set(endpoint.into());
        if let Some(config) = active_config
            .peek()
            .as_ref()
            .filter(|config| config.url == endpoint)
        {
            model.set(config.model.clone());
        }
        if endpoint == onefast::ENDPOINT {
            reload_models.call(true);
        }
    });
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
                                    if endpoint == onefast::ENDPOINT {
                                        model.set(String::new());
                                    }
                                    key.set(String::new());
                                    show_key.set(false);
                                    trust.set(false);
                                    probe.set(None);
                                }
                                url.set(endpoint.into());
                                status.set(String::new());
                                form_error.set(String::new());
                                dirty.set(true);
                                if endpoint == onefast::ENDPOINT {
                                    reload_models.call(true);
                                }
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
                    span { class: "api-field-label", if is_onefast { "Base URL" } else { "Адрес API" } }
                    input {
                        r#type: "url",
                        value: "{url}",
                        placeholder: "https://example.com/v1",
                        disabled: locked,
                        readonly: is_onefast,
                        oninput: move |e| {
                            let next = e.value();
                            if next.trim_end_matches('/') == onefast::ENDPOINT {
                                key.set(String::new());
                                show_key.set(false);
                            }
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
                if onefast_models.is_none() {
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
                }
                label {
                    class: "field api-field",
                    span { class: "api-field-label", if is_onefast { "API-ключ OneFast" } else { "API-ключ" } }
                    div {
                        class: "api-key-wrap",
                        input {
                            r#type: if key_visible { "text" } else { "password" },
                            autocomplete: "off",
                            placeholder: if is_onefast && onefast_connected() { "Ключ сохранён · для замены введите новый" } else { "Вставьте секретный ключ" },
                            value: "{key}",
                            disabled: locked,
                            oninput: move |e| {
                                key.set(e.value());
                                if is_onefast {
                                    probe.set(None);
                                }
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
                if is_onefast {
                    button {
                        class: "api-load-btn onefast-console-link",
                        r#type: "button",
                        onclick: move |_| state::report(state, services::platform_links::open(onefast::CONSOLE)),
                        if onefast_connected() { "Личный кабинет OneFast" } else { "Получить API-ключ в OneFast" }
                        icons::build_icon { name: "open_in_new" }
                    }
                }
                if let Some(models) = onefast_models {
                    OneFastModels { models: models.clone(), current: model(), query: model_filter, disabled: locked,
                        on_selected: move |item| {
                            model.set(item);
                            dirty.set(true);
                            status.set(String::new());
                            form_error.set(String::new());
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

            match probe_data.as_ref() {
                Some(Ok(models)) if !is_onefast => rsx! {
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
                _ => rsx! {},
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
                    onclick: move |_| reload_models.call(false),
                    icons::build_icon {
                        name: if *checking.read() { "hourglass_empty" } else { "refresh" }
                    }
                    span {
                        if *checking.read() { "Загружаем…" }
                        else if is_onefast { "Проверить и загрузить модели" }
                        else { "Проверить подключение" }
                    }
                }
                button {
                    class: "button primary api-action-btn",
                    r#type: "button",
                    disabled: locked || (is_onefast && model.read().trim().is_empty()),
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
                                let saved = if is_onefast {
                                    if !config.key.trim().is_empty() {
                                        let connect_store = store.clone();
                                        services::runtime::background(onefast::connect(connect_store, config.key)).await?;
                                        onefast_connected.set(true);
                                        key.set(String::new());
                                        show_key.set(false);
                                    }
                                    services::runtime::blocking(move || onefast::select(&store, config.model)).await?
                                } else {
                                    services::runtime::blocking(move || {
                                        api_chat::save_configuration(&store, &config)?;
                                        Ok(config)
                                    }).await?
                                };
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
fn OneFastModels(
    models: Vec<String>,
    current: String,
    mut query: Signal<String>,
    disabled: bool,
    on_selected: EventHandler<String>,
) -> Element {
    let search = query().trim().to_lowercase();
    let filtered = models.iter().filter(|model| {
        model.to_lowercase().contains(&search)
    });
    let mut options =
        vec![(String::new(), "Выберите модель".into())];
    options.extend(
        filtered
            .take(60)
            .map(|name| (name.clone(), name.clone())),
    );
    if !current.is_empty()
        && !options.iter().any(|(id, _)| id == &current)
    {
        options
            .insert(1, (current.clone(), current.clone()));
    }

    rsx! {
        div { class: "api-probe-box onefast-models",
            small { role: "status", "Доступно моделей OneFast · {models.len()}" }
            if models.len() > 12 {
                label { class: "field api-field",
                    span { class: "api-field-label", "Поиск моделей" }
                    input { r#type: "search", value: "{query}", disabled,
                        oninput: move |event| query.set(event.value())
                    }
                }
            }
            crate::app::shared::select::build_select {
                id: "onefast-model", label: "Модель OneFast", value: current,
                disabled: disabled || options.len() <= 1, options, onchange: on_selected,
            }
        }
    }
}
