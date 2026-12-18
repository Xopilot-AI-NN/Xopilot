use crate::app::i18n::tr;
use crate::{
    app::{
        shared::icons,
        state::{self, AppState, Screen},
    },
    services::{
        self,
        api_chat::{
            self, ApiConfig, ConnectResult,
            ProviderSummary, onefast,
        },
    },
};
use dioxus::prelude::*;

pub(crate) const PROVIDERS: &[(&str, &str, &str)] = &[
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

#[component]
pub fn build_api_settings() -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut url = use_signal(String::new);
    let mut key = use_signal(String::new);
    let mut show_key = use_signal(|| false);
    let mut trust = use_signal(|| false);
    let mut manual = use_signal(String::new);
    let mut manual_allowed = use_signal(|| false);
    let mut editing = use_signal(|| None::<String>);
    let mut confirming = use_signal(|| false);
    let mut working = use_signal(|| false);
    let mut error = use_signal(String::new);
    let mut status = use_signal(String::new);
    let mut dirty = use_signal(|| false);
    crate::app::shared::unsaved::use_unsaved(dirty);

    let mut providers = use_resource(move || async move {
        let store = state::store(state)?;
        services::runtime::blocking(move || {
            api_chat::providers(&store)
        })
        .await
    });
    let mut choose = move |endpoint: String,
                           provider: Option<
        ProviderSummary,
    >| {
        url.set(endpoint);
        key.set(String::new());
        show_key.set(false);
        trust.set(
            provider.as_ref().is_some_and(|provider| {
                provider.http_private
            }),
        );
        manual.set(String::new());
        manual_allowed.set(provider.as_ref().is_some_and(
            |provider| provider.catalog == Some(false),
        ));
        editing.set(provider.map(|provider| provider.id));
        confirming.set(false);
        error.set(String::new());
        status.set(String::new());
        dirty.set(false);
    };
    use_effect(move || {
        let catalog = providers.read();
        let Some(Ok(connections)) = catalog.as_ref() else {
            return;
        };
        let (endpoint, id) = {
            let app = state.peek();
            (
                app.api_provider_target,
                app.api_connection_target.clone(),
            )
        };
        if let Some(id) = id {
            state.write().api_connection_target = None;
            if let Some(provider) = connections
                .iter()
                .find(|provider| provider.id == id)
            {
                choose(
                    provider.url.clone(),
                    Some(provider.clone()),
                );
            }
        } else if let Some(endpoint) = endpoint {
            state.write().api_provider_target = None;
            let provider = connections
                .iter()
                .find(|provider| provider.url == endpoint)
                .cloned();
            choose(endpoint.into(), provider);
        }
    });

    let catalog = providers.read();
    let connections = catalog
        .as_ref()
        .and_then(|result| result.as_ref().ok());
    let selected_id = editing.read();
    let selected = connections.and_then(|connections| {
        connections.iter().find(|provider| {
            Some(&provider.id) == selected_id.as_ref()
        })
    });
    let locked = working()
        || state.read().any_busy()
        || state.read().live_active;
    let is_onefast = url.read().trim_end_matches('/')
        == onefast::ENDPOINT;
    let has_key =
        selected.is_some_and(|provider| provider.has_key);
    let needs_trust =
        api_chat::private_http_hint(&url.read());
    let ready = !url.read().trim().is_empty()
        && (!needs_trust || trust());

    let submit = move |_| {
        if working()
            || state.peek().any_busy()
            || state.peek().live_active
        {
            return;
        }
        let config = ApiConfig {
            url: url.peek().clone(),
            key: key.peek().clone(),
            http_private: trust(),
            model: manual.peek().clone(),
        };
        let id = editing.peek().clone();
        working.set(true);
        error.set(String::new());
        status.set(String::new());
        spawn(async move {
            let result = async {
                let store = state::store(state)?;
                let result = services::runtime::background(api_chat::connect_provider(store.clone(), id, config)).await?;
                match result {
                    ConnectResult::Unsupported(reason) => {
                        manual_allowed.set(true);
                        status.set(format!("{reason}. Можно добавить модель вручную."));
                    }
                    ConnectResult::Connected { id, catalog, model_count } => {
                        editing.set(Some(id));
                        key.set(String::new());
                        manual.set(String::new());
                        show_key.set(false);
                        manual_allowed.set(!catalog);
                        dirty.set(false);
                        providers.restart();
                        status.set(if model_count == 0 {
                            "Провайдер подключён. Каталог пока пуст.".into()
                        } else {
                            format!("Провайдер подключён · моделей {model_count}")
                        });
                        state::refresh_active_model(state, store).await?;
                    }
                }
                Ok::<_, anyhow::Error>(())
            }.await;
            working.set(false);
            if let Err(cause) = result {
                error.set(format!("{cause:#}"));
            }
        });
    };

    rsx! {
        section { class: "api-settings",
            div { class: "api-card api-intro-card",
                div { class: "api-header-row",
                    div { class: "api-title-group",
                        span { class: "api-title-badge", icons::build_icon { name: "api" } }
                        h2 { {tr("Подключение API")} }
                    }
                    if !url.read().is_empty() {
                        button { class: "api-reset-btn", r#type: "button", disabled: locked,
                            onclick: move |_| choose(String::new(), None),
                            icons::build_icon { name: "add" }
                            {tr("Новое подключение")}
                        }
                    }
                }
                p { class: "api-subtitle", {tr("Модели подключённого провайдера появятся в разделе «Модели» и в меню чата.")} }
            }

            if let Some(connections) = connections.filter(|connections| !connections.is_empty()) {
                div { class: "api-card",
                    div { class: "api-section-label", {tr("Подключённые провайдеры")} }
                    div { class: "api-presets-grid",
                        for provider in connections.iter().cloned() {
                            button { key: "{provider.id}",
                                class: if Some(&provider.id) == selected_id.as_ref() { "api-preset-btn active" } else { "api-preset-btn" },
                                "aria-pressed": Some(&provider.id) == selected_id.as_ref(),
                                r#type: "button", disabled: locked,
                                onclick: {
                                    let provider = provider.clone();
                                    move |_| choose(provider.url.clone(), Some(provider.clone()))
                                },
                                strong { "{crate::settings::models::main::api_provider(&provider.url)}" }
                                small { title: "{provider.url}", "{provider.url}" }
                                small { "Моделей · {provider.model_count}" }
                            }
                        }
                    }
                }
            } else if matches!(catalog.as_ref(), Some(Err(_))) {
                div { class: "api-banner error", role: "alert",
                    {tr("Не удалось загрузить сохранённые подключения")}
                    button { class: "button", onclick: move |_| providers.restart(), {tr("Повторить")} }
                }
            }

            div { class: "api-card",
                div { class: "api-section-label", {tr("Провайдер")} }
                div { class: "api-presets-grid",
                    for (label, kind, endpoint) in PROVIDERS.iter().copied() {
                        button {
                            class: if url.read().trim_end_matches('/') == endpoint { "api-preset-btn active" } else { "api-preset-btn" },
                            "aria-pressed": url.read().trim_end_matches('/') == endpoint,
                            r#type: "button", disabled: locked,
                            onclick: move |_| {
                                let connections = providers.peek();
                                let provider = connections.as_ref().and_then(|data| data.as_ref().ok())
                                    .and_then(|items| items.iter().find(|provider| provider.url == endpoint)).cloned();
                                let is_new = provider.is_none();
                                choose(endpoint.into(), provider);
                                dirty.set(is_new);
                            },
                            strong { "{label}" }
                            small { "{kind}" }
                        }
                    }
                }
            }

            div { class: "api-card api-fields-card",
                div { class: "api-section-label", {tr("Параметры подключения")} }
                label { class: "field api-field",
                    span { class: "api-field-label", if is_onefast { "Base URL" } else { {tr("Адрес API")} } }
                    input { r#type: "url", value: "{url}", placeholder: "https://example.com/v1",
                        readonly: is_onefast, disabled: locked,
                        oninput: move |event| {
                            let next = event.value();
                            if url.peek().trim().trim_end_matches('/') != next.trim().trim_end_matches('/') {
                                editing.set(None);
                                key.set(String::new());
                                show_key.set(false);
                                trust.set(false);
                                manual_allowed.set(false);
                                manual.set(String::new());
                            }
                            url.set(next);
                            error.set(String::new());
                            status.set(String::new());
                            dirty.set(true);
                        }
                    }
                }
                label { class: "field api-field",
                    span { class: "api-field-label", if is_onefast { {tr("API-ключ OneFast")} } else { {tr("API-ключ")} } }
                    div { class: "api-key-wrap",
                        input { r#type: if show_key() { "text" } else { "password" },
                            autocomplete: "off", disabled: locked, value: "{key}",
                            placeholder: if has_key { tr("Ключ сохранён · для замены введите новый") } else { tr("Вставьте секретный ключ") },
                            oninput: move |event| {
                                key.set(event.value());
                                error.set(String::new());
                                status.set(String::new());
                                dirty.set(true);
                            }
                        }
                        button { class: "api-key-toggle", r#type: "button",
                            "aria-label": if show_key() { tr("Скрыть ключ") } else { tr("Показать ключ") },
                            "aria-pressed": show_key(), disabled: locked,
                            onclick: move |_| show_key.toggle(),
                            icons::build_icon { name: if show_key() { "visibility_off" } else { "visibility" } }
                        }
                    }
                }
                if is_onefast {
                    button { class: "api-load-btn onefast-console-link", r#type: "button",
                        onclick: move |_| state::report(state, services::platform_links::open(onefast::CONSOLE)),
                        if has_key { {tr("Личный кабинет OneFast")} } else { {tr("Получить API-ключ в OneFast")} }
                        icons::build_icon { name: "open_in_new" }
                    }
                }
                if needs_trust {
                    div { class: "api-trust-box",
                        label { class: "api-trust-toggle",
                            input { r#type: "checkbox", checked: trust(), disabled: locked,
                                onchange: move |event| { trust.set(event.checked()); dirty.set(true); } }
                            {tr("Доверять HTTP в частной сети")}
                        }
                        p { class: "api-trust-note", {tr("Разрешайте HTTP только для собственного сервера в доверенной сети. Сообщения и ключ передаются без шифрования.")} }
                    }
                }
                if manual_allowed() {
                    label { class: "field api-field",
                        span { class: "api-field-label", {tr("Идентификатор модели")} }
                        input { value: "{manual}", placeholder: tr("Идентификатор модели"), disabled: locked,
                            oninput: move |event| { manual.set(event.value()); dirty.set(true); } }
                    }
                }
            }

            if working() {
                p { class: "api-banner info", role: "status", {tr("Загружаем каталог…")} }
            }
            if !error.read().is_empty() {
                p { class: "api-banner error", role: "alert", "{error}" }
            }
            if !status.read().is_empty() {
                p { class: "api-banner info", role: "status", "{status}" }
            }
            div { class: "api-actions",
                button { class: "button primary api-action-btn", r#type: "button",
                    disabled: locked || !ready || (manual_allowed() && selected.is_none() && manual.read().trim().is_empty()),
                    onclick: submit,
                    if manual_allowed() && !manual.read().trim().is_empty() { {tr("Добавить модель")} }
                    else if selected.is_some() && key.read().is_empty() { {tr("Обновить каталог")} }
                    else { {tr("Подключить провайдера")} }
                }
                if let Some(provider) = selected {
                    button { class: "button", disabled: locked, onclick: move |_| state::navigate(state, Screen::Model), {tr("Открыть модели")} }
                    if !confirming() {
                        button { class: "button", disabled: locked, onclick: move |_| confirming.set(true), {tr("Отключить")} }
                    } else {
                        div { class: "api-trust-box",
                            p { {tr("Ключ будет удалён, модели станут недоступны. История чатов сохранится.")} }
                            button { class: "button", onclick: move |_| confirming.set(false), {tr("Отмена")} }
                            button { class: "button danger", disabled: locked,
                                onclick: {
                                    let id = provider.id.clone();
                                    move |_| {
                                        if working() || state.peek().any_busy() || state.peek().live_active { return; }
                                        let id = id.clone();
                                        working.set(true);
                                        spawn(async move {
                                            let result = async {
                                                let store = state::store(state)?;
                                                let db = store.clone();
                                                services::runtime::blocking(move || api_chat::disconnect_provider(&db, &id)).await?;
                                                choose(String::new(), None);
                                                providers.restart();
                                                state::refresh_active_model(state, store).await
                                            }.await;
                                            working.set(false);
                                            state::report(state, result);
                                        });
                                    }
                                },
                                {tr("Отключить провайдера")}
                            }
                        }
                    }
                }
            }
        }
    }
}
