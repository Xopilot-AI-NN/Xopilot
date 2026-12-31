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
        "OpenAI Codex",
        "ChatGPT",
        api_chat::codex_auth::CODEX_BASE_URL,
    ),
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
    ("Groq", "Облако", "https://api.groq.com/openai/v1"),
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
    let mut cli = use_signal(|| false);
    let mut url = use_signal(String::new);
    let mut account = use_signal(String::new);
    let mut key = use_signal(String::new);
    let mut new_key_label = use_signal(String::new);
    let mut new_key_value = use_signal(String::new);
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
        cli.set(false);
        url.set(endpoint);
        account.set(
            provider
                .as_ref()
                .map(|p| p.account.clone())
                .unwrap_or_default(),
        );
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
        new_key_value.set(String::new());
        new_key_label.set(String::new());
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
    let codex =
        api_chat::codex_auth::is_codex_url(&url.read());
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
        let name = account.peek().clone();
        working.set(true);
        error.set(String::new());
        status.set(String::new());
        spawn(async move {
            let result = async {
                let store = state::store(state)?;
                let result = services::runtime::background(api_chat::connect_provider(store.clone(), id, name, config)).await?;
                match result {
                    ConnectResult::Unsupported(reason) => {
                        manual_allowed.set(true);
                        status.set(format!("{reason}. Можно добавить модель вручную."));
                    }
                    ConnectResult::Connected { id, catalog, model_count } => {
                        let db=store.clone();
                        let target=id.clone();
                        let saved=services::runtime::blocking(move || Ok(api_chat::providers(&db)?.into_iter().find(|p|p.id==target))).await?;
                        if let Some(saved)=saved {account.set(saved.account);}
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

    #[cfg(target_os = "linux")]
    let claude =
        rsx! { super::claude_code::ClaudeCodeSection {} };
    #[cfg(not(target_os = "linux"))]
    let claude = rsx! {};
    rsx! {
        section { class: "api-settings",
            div { class: "api-card api-intro-card",
                div { class: "api-header-row",
                    div { class: "api-title-group",
                        span { class: "api-title-badge", icons::build_icon { name: "api" } }
                        h2 { "Способ подключения" }
                    }
                    if cli() || !url.read().is_empty() {
                        button { class: "api-reset-btn", r#type: "button", disabled: locked,
                            onclick: move |_| choose(String::new(), None),
                            icons::build_icon { name: "add" }
                            {tr("Новое подключение")}
                        }
                    }
                }
                p { class: "api-subtitle",
                    if cli() { "Claude Code откроет проект в терминале. Модели в меню чата не добавляются." }
                    else if codex { "Войдите через ChatGPT, чтобы выбрать модели Codex в чате." }
                    else { {tr("Модели подключённого провайдера появятся в разделе «Модели» и в меню чата.")} }
                }
            }

            if let Some(connections) = connections.filter(|connections| !connections.is_empty()) {
                div { class: "api-card",
                    div { class: "api-section-label", {tr("Подключённые провайдеры")} }
                    div { class: "api-connected-grid",
                        for provider in connections.iter().cloned() {
                            {
                                let host = reqwest::Url::parse(&provider.url)
                                    .ok()
                                    .and_then(|u| u.host_str().map(str::to_owned))
                                    .unwrap_or_else(|| provider.url.clone());
                                let active = Some(&provider.id) == selected_id.as_ref() || (codex && api_chat::codex_auth::is_codex_url(&provider.url));
                                rsx! {
                                    button { key: "{provider.id}",
                                        class: if active { "api-conn-card active" } else { "api-conn-card" },
                                        "aria-pressed": active,
                                        r#type: "button", disabled: locked,
                                        title: "{provider.url}",
                                        onclick: {
                                            let provider = provider.clone();
                                            move |_| choose(provider.url.clone(), Some(provider.clone()))
                                        },
                                        span { class: "api-conn-dot", "aria-hidden": "true" }
                                        span { class: "api-conn-meta",
                                            strong { "{crate::settings::models::main::account_label(&provider.url,&provider.account)}" }
                                            small { "{host}" }
                                        }
                                        span { class: "api-conn-count", "{provider.model_count}" }
                                    }
                                }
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
                div { class: "api-presets-grid api-presets-balanced",
                    for (label, kind, endpoint) in PROVIDERS.iter().copied() {
                        button {
                            class: if url.read().trim_end_matches('/') == endpoint { "api-preset-btn active" } else { "api-preset-btn" },
                            "aria-pressed": url.read().trim_end_matches('/') == endpoint,
                            r#type: "button", disabled: locked,
                            onclick: move |_| {
                                choose(endpoint.into(), None);
                                dirty.set(endpoint != api_chat::codex_auth::CODEX_BASE_URL);
                            },
                            strong { "{label}" }
                            small { "{kind}" }
                        }
                    }
                    if cfg!(target_os = "linux") {
                        button {
                            class: if cli() { "api-preset-btn active" } else { "api-preset-btn" },
                            "aria-pressed": cli(), r#type: "button", disabled: locked,
                            onclick: move |_| { choose(String::new(), None); cli.set(true); },
                            strong { "Claude Code" }
                            small { "Anthropic CLI" }
                        }
                    }
                }
            }

            if codex {
                CodexOAuthSection { on_change: move |_| providers.restart() }
            } else if cli() {
                {claude}
            } else {
            div { class: "api-card api-fields-card",
                div { class: "api-section-label", {tr("Параметры подключения")} }
                if selected.is_some() {
                    button { class:"api-reset-btn",r#type:"button",disabled:locked,
                        onclick:move |_|{let endpoint=url.peek().clone();choose(endpoint,None);},
                        icons::build_icon { name:"add" }
                        {tr("Добавить аккаунт")}
                    }
                }
                label { class:"field api-field",
                    span {class:"api-field-label",{tr("Название подключения")}}
                    input { id:"api-account-name",r#type:"text", maxlength:"48", disabled:locked, autocomplete:"off",
                        value:"{account}",placeholder:tr("Например, Личный или Рабочий"),
                        oninput:move |e|{account.set(e.value());dirty.set(true);status.set(String::new());}
                    }
                }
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

            if let Some(provider) = selected {
                div { class: "api-card api-fields-card",
                    div { class: "api-section-label", {tr("API-ключи провайдера")} }
                    div { class: "api-presets-grid api-modes",
                        button {
                            class: if provider.key_mode == api_chat::KeyRotationMode::Auto { "api-preset-btn active" } else { "api-preset-btn" },
                            "aria-pressed": provider.key_mode == api_chat::KeyRotationMode::Auto,
                            r#type: "button", disabled: locked,
                            onclick: {
                                let pid = provider.id.clone();
                                move |_| {
                                    let pid = pid.clone();
                                    spawn(async move {
                                        let result = async {
                                            let store = state::store(state)?;
                                            services::runtime::blocking(move || {
                                                api_chat::set_provider_key_mode(&store, &pid, api_chat::KeyRotationMode::Auto)
                                            }).await?;
                                            providers.restart();
                                            Ok::<_, anyhow::Error>(())
                                        }.await;
                                        state::report(state, result);
                                    });
                                }
                            },
                            strong { {tr("Автопереключение")} }
                            small { {tr("Пробует доступные ключи по очереди и запоминает рабочий")} }
                        }
                        button {
                            class: if provider.key_mode == api_chat::KeyRotationMode::Manual { "api-preset-btn active" } else { "api-preset-btn" },
                            "aria-pressed": provider.key_mode == api_chat::KeyRotationMode::Manual,
                            r#type: "button", disabled: locked,
                            onclick: {
                                let pid = provider.id.clone();
                                move |_| {
                                    let pid = pid.clone();
                                    spawn(async move {
                                        let result = async {
                                            let store = state::store(state)?;
                                            services::runtime::blocking(move || {
                                                api_chat::set_provider_key_mode(&store, &pid, api_chat::KeyRotationMode::Manual)
                                            }).await?;
                                            providers.restart();
                                            Ok::<_, anyhow::Error>(())
                                        }.await;
                                        state::report(state, result);
                                    });
                                }
                            },
                            strong { {tr("Вручную")} }
                            small { {tr("Используется только выбранный ключ")} }
                        }
                    }
                    if !provider.keys.is_empty() {
                        div { class: "api-key-list",
                            for entry in provider.keys.iter().cloned() {
                                div {
                                    key: "{entry.id}",
                                    class: if entry.active { "api-preset-btn active" } else { "api-preset-btn" },
                                    strong { "{entry.label}" }
                                    small {
                                        "{entry.preview}"
                                        if provider.key_mode == api_chat::KeyRotationMode::Auto && provider.keys.len() > 1 && entry.retry_at > 0 {
                                            KeyPause {key: "{entry.retry_at}", until: entry.retry_at}
                                        }
                                    }
                                    if entry.active {
                                        small { {tr("Активный")} }
                                    } else {
                                        button {
                                            class: "button", r#type: "button", disabled: locked,
                                            onclick: {
                                                let pid = provider.id.clone();
                                                let kid = entry.id.clone();
                                                move |_| {
                                                    let pid = pid.clone();
                                                    let kid = kid.clone();
                                                    spawn(async move {
                                                        let result = async {
                                                            let store = state::store(state)?;
                                                            let refresh_store = store.clone();
                                                            services::runtime::blocking(move || {
                                                                api_chat::select_provider_key(&store, &pid, &kid)
                                                            }).await?;
                                                            providers.restart();
                                                            state::refresh_active_model(state, refresh_store).await
                                                        }.await;
                                                        state::report(state, result);
                                                    });
                                                }
                                            },
                                            {tr("Сделать активным")}
                                        }
                                    }
                                    if provider.keys.len() > 1 {
                                        button {
                                            class: "button", r#type: "button", disabled: locked,
                                            onclick: {
                                                let pid = provider.id.clone();
                                                let kid = entry.id.clone();
                                                move |_| {
                                                    let pid = pid.clone();
                                                    let kid = kid.clone();
                                                    spawn(async move {
                                                        let result = async {
                                                            let store = state::store(state)?;
                                                            let refresh_store = store.clone();
                                                            services::runtime::blocking(move || {
                                                                api_chat::remove_provider_key(&store, &pid, &kid)
                                                            }).await?;
                                                            providers.restart();
                                                            state::refresh_active_model(state, refresh_store).await
                                                        }.await;
                                                        state::report(state, result);
                                                    });
                                                }
                                            },
                                            {tr("Удалить")}
                                        }
                                    }
                                }
                            }
                        }
                    }
                    label { class: "field api-field",
                        span { class: "api-field-label", {tr("Название дополнительного ключа")} }
                        input {
                            r#type: "text", maxlength: "48", disabled: locked, autocomplete: "off",
                            value: "{new_key_label}",
                            placeholder: tr("Например, Аккаунт 2 или Запасной"),
                            oninput: move |e| new_key_label.set(e.value()),
                        }
                    }
                    label { class: "field api-field",
                        span { class: "api-field-label", {tr("Дополнительный API-ключ")} }
                        input {
                            r#type: "password", disabled: locked, autocomplete: "off",
                            value: "{new_key_value}",
                            placeholder: tr("Вставьте секретный ключ"),
                            oninput: move |e| new_key_value.set(e.value()),
                        }
                    }
                    button {
                        class: "button", r#type: "button",
                        disabled: locked || new_key_value.read().trim().is_empty(),
                        onclick: {
                            let pid = provider.id.clone();
                            move |_| {
                                let pid = pid.clone();
                                let label = new_key_label.peek().clone();
                                let val = new_key_value.peek().clone();
                                spawn(async move {
                                    let result = async {
                                        let store = state::store(state)?;
                                        services::runtime::blocking(move || {
                                            api_chat::add_provider_key(&store, &pid, label, val)
                                        }).await?;
                                        new_key_label.set(String::new());
                                        new_key_value.set(String::new());
                                        providers.restart();
                                        status.set(tr("Ключ добавлен к провайдеру.").into());
                                        Ok::<_, anyhow::Error>(())
                                    }.await;
                                    state::report(state, result);
                                });
                            }
                        },
                        {tr("Добавить ключ")}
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
                    else if selected.is_some_and(|p|p.account!=*account.read() || !key.read().is_empty()) { {tr("Сохранить изменения")} }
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
}

async fn sync_codex_provider(
    store: services::db::Store,
) -> anyhow::Result<api_chat::ConnectResult> {
    let lookup = store.clone();
    let existing_id =
        services::runtime::blocking(move || {
            let list = api_chat::providers(&lookup)?;
            Ok::<_, anyhow::Error>(
                list.into_iter()
                    .find(|p| {
                        api_chat::codex_auth::is_codex_url(
                            &p.url,
                        )
                    })
                    .map(|p| p.id),
            )
        })
        .await?;
    let cfg = api_chat::ApiConfig {
        url: api_chat::codex_auth::CODEX_BASE_URL.into(),
        model: String::new(),
        key: api_chat::codex_auth::KEY_SENTINEL.into(),
        http_private: false,
    };
    let scoped = store.clone();
    services::runtime::background(
        api_chat::REQUEST_STORE.scope(
            scoped,
            api_chat::connect_provider(
                store,
                existing_id,
                "OpenAI Codex (ChatGPT)".into(),
                cfg,
            ),
        ),
    )
    .await
}

fn format_reset_duration(secs: u64) -> String {
    if secs == 0 {
        return "скоро".into();
    }
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let mins = (secs % 3_600) / 60;
    if days > 0 {
        format!("{days} д {hours} ч")
    } else if hours > 0 {
        format!("{hours} ч {mins} мин")
    } else {
        format!("{} мин", mins.max(1))
    }
}

fn window_label(secs: u64) -> &'static str {
    if secs >= 600_000 {
        "Неделя"
    } else if (17_000..=19_000).contains(&secs) {
        "5 часов"
    } else if secs >= 3_600 {
        "Окно"
    } else {
        "Лимит"
    }
}

#[component]
fn CodexOAuthSection(
    on_change: EventHandler<()>,
) -> Element {
    let state = use_context::<Signal<AppState>>();
    let mut status_res = use_resource(move || async move {
        let store = state::store(state)?;
        let db = store.clone();
        let (st, has_provider) =
            services::runtime::blocking(move || {
                let st = api_chat::codex_auth::status(&db)?;
                let has_provider = api_chat::providers(
                    &db,
                )?
                .into_iter()
                .any(|p| {
                    api_chat::codex_auth::is_codex_url(
                        &p.url,
                    ) && p.model_count > 0
                });
                Ok::<_, anyhow::Error>((st, has_provider))
            })
            .await?;
        if st.connected && !has_provider {
            let _ =
                sync_codex_provider(store.clone()).await?;
            let _ =
                state::refresh_active_model(state, store)
                    .await;
            on_change.call(());
        }
        Ok::<_, anyhow::Error>(st)
    });
    let mut busy = use_signal(|| false);
    let mut info = use_signal(String::new);
    let mut err = use_signal(String::new);
    let mut manual_url = use_signal(String::new);
    let mut pending =
        use_signal(|| None::<(String, String, String)>);
    // (verifier, state, auth_url)

    let current = status_res
        .read()
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .cloned()
        .unwrap_or_default();

    let mut usage_res = use_resource(move || async move {
        let store = state::store(state)?;
        let db = store.clone();
        let connected =
            services::runtime::blocking(move || {
                Ok::<_, anyhow::Error>(
                    api_chat::codex_auth::status(&db)?
                        .connected,
                )
            })
            .await?;
        if !connected {
            return Ok::<_, anyhow::Error>(None);
        }
        let usage = services::runtime::background(
            api_chat::codex_auth::fetch_usage(store),
        )
        .await?;
        Ok(Some(usage))
    });

    let mut cancel_token = use_signal(|| {
        None::<tokio_util::sync::CancellationToken>
    });

    use_drop(move || {
        if let Some(token) = cancel_token.peek().as_ref() {
            token.cancel();
        }
    });

    let start_login = move |_| {
        if busy() {
            return;
        }
        let pkce = api_chat::codex_auth::begin_pkce();
        let verifier = pkce.verifier.to_string();
        let expected_state = pkce.state.clone();
        let auth_url = pkce.auth_url.clone();
        pending.set(Some((
            verifier.clone(),
            expected_state.clone(),
            auth_url.clone(),
        )));
        err.set(String::new());
        info.set(
            "Откройте страницу входа в браузере и завершите авторизацию…".into(),
        );
        busy.set(true);

        if let Err(open_err) =
            api_chat::codex_auth::open_browser(&auth_url)
        {
            info.set(format!("{open_err:#}"));
        }

        let token =
            tokio_util::sync::CancellationToken::new();
        cancel_token.set(Some(token.clone()));
        spawn(async move {
            let result = async {
                let code =
                    api_chat::codex_auth::wait_for_callback(
                        expected_state.clone(),
                        token,
                        std::time::Duration::from_secs(180),
                    )
                    .await?;
                let store = state::store(state)?;
                let session =
                    api_chat::codex_auth::PkceSession {
                        verifier: zeroize::Zeroizing::new(
                            verifier,
                        ),
                        state: expected_state,
                        auth_url: String::new(),
                    };
                services::runtime::background(
                    api_chat::codex_auth::exchange_code(
                        store.clone(),
                        session,
                        code,
                    ),
                )
                .await?;
                sync_codex_provider(store.clone()).await?;
                let _ = state::refresh_active_model(
                    state, store,
                )
                .await;
                Ok::<_, anyhow::Error>(())
            }
            .await;

            busy.set(false);
            cancel_token.set(None);
            match result {
                Ok(()) => {
                    pending.set(None);
                    manual_url.set(String::new());
                    info.set("Codex подключён — модели добавлены в каталог.".into());
                    status_res.restart();
                    on_change.call(());
                }
                Err(error) => {
                    err.set(format!("{error:#}"));
                }
            }
        });
    };

    let finish_manual = move |_| {
        let Some((verifier, expected_state, _)) =
            pending.peek().clone()
        else {
            return;
        };
        let raw = manual_url.peek().trim().to_owned();
        if raw.is_empty() {
            err.set(
                "Вставьте полный URL перенаправления"
                    .into(),
            );
            return;
        }
        if let Some(tok) = cancel_token.peek().as_ref() {
            tok.cancel();
        }
        err.set(String::new());
        busy.set(true);
        spawn(async move {
            let result = async {
                let code =
                    api_chat::codex_auth::parse_callback_url(
                        &raw,
                        &expected_state,
                    )?;
                let store = state::store(state)?;
                let session = api_chat::codex_auth::PkceSession {
                    verifier: zeroize::Zeroizing::new(verifier),
                    state: expected_state,
                    auth_url: String::new(),
                };
                services::runtime::background(
                    api_chat::codex_auth::exchange_code(
                        store.clone(),
                        session,
                        code,
                    ),
                )
                .await?;
                sync_codex_provider(store.clone()).await?;
                let _ = state::refresh_active_model(state, store).await;
                Ok::<_, anyhow::Error>(())
            }
            .await;

            busy.set(false);
            match result {
                Ok(()) => {
                    pending.set(None);
                    manual_url.set(String::new());
                    info.set("Codex подключён — модели добавлены в каталог.".into());
                    status_res.restart();
                    on_change.call(());
                }
                Err(error) => {
                    err.set(format!("{error:#}"));
                }
            }
        });
    };

    let resync = move |_| {
        if busy() {
            return;
        }
        busy.set(true);
        err.set(String::new());
        spawn(async move {
            let result = async {
                let store = state::store(state)?;
                let connected = sync_codex_provider(store.clone()).await?;
                let _ = state::refresh_active_model(state, store).await;
                match connected {
                    api_chat::ConnectResult::Connected {
                        model_count, ..
                    } => Ok::<_, anyhow::Error>(model_count),
                    api_chat::ConnectResult::Unsupported(reason) => {
                        anyhow::bail!("{reason}")
                    }
                }
            }
            .await;
            busy.set(false);
            match result {
                Ok(count) => {
                    info.set(format!(
                        "Модели Codex обновлены: {count}."
                    ));
                    status_res.restart();
                    usage_res.restart();
                    on_change.call(());
                }
                Err(error) => err.set(format!("{error:#}")),
            }
        });
    };

    let disconnect = move |_| {
        if busy() {
            return;
        }
        busy.set(true);
        err.set(String::new());
        spawn(async move {
            let result = async {
                let store = state::store(state)?;
                let db = store.clone();
                services::runtime::blocking(move || {
                    api_chat::codex_auth::disconnect(&db)?;
                    if let Ok(list) = api_chat::providers(&db) {
                        for p in list {
                            if api_chat::codex_auth::is_codex_url(&p.url) {
                                let _ = api_chat::disconnect_provider(&db, &p.id);
                            }
                        }
                    }
                    Ok::<_, anyhow::Error>(())
                })
                .await?;
                let _ = state::refresh_active_model(state, store).await;
                Ok::<_, anyhow::Error>(())
            }
            .await;
            busy.set(false);
            match result {
                Ok(()) => {
                    info.set(
                        "Codex отключён, токены удалены."
                            .into(),
                    );
                    status_res.restart();
                    on_change.call(());
                }
                Err(error) => err.set(format!("{error:#}")),
            }
        });
    };

    rsx! {
        div { class: "api-card api-codex-card",
            div { class: "api-codex-head",
                div {
                    h3 { style: "margin: 0; font-size: 14.5px; font-weight: 600;",
                        {tr("OpenAI Codex")}
                    }
                    p { style: "margin: 3px 0 0; font-size: 12px; color: var(--muted);",
                        {tr("Подписка ChatGPT Plus/Pro · OAuth 2.0 + PKCE")}
                    }
                }
                if current.connected {
                    span { class: "api-codex-badge",
                        span { class: "api-conn-dot", "aria-hidden": "true" }
                        if !current.account_hint.is_empty() {
                            "{current.account_hint}"
                        } else {
                            {tr("Подключено")}
                        }
                    }
                }
            }
            if current.connected {
                {
                    let usage_state = usage_res.read();
                    match usage_state.as_ref() {
                        Some(Ok(Some(usage))) => rsx! {
                            div {
                                style: "margin: 10px 0; padding: 10px 12px; border-radius: 10px; border: 1px solid var(--border); background: var(--surface-2, rgba(255,255,255,0.03));",
                                div {
                                    style: "display: flex; align-items: center; justify-content: space-between; gap: 8px; margin-bottom: 8px;",
                                    span { style: "font-weight: 600; font-size: 0.92em;",
                                        "Лимиты аккаунта"
                                        if !usage.plan_type.is_empty() {
                                            " · {usage.plan_type}"
                                        }
                                    }
                                    button {
                                        class: "button",
                                        r#type: "button",
                                        style: "padding: 3px 8px; font-size: 0.8em;",
                                        onclick: move |_| usage_res.restart(),
                                        {tr("Обновить")}
                                    }
                                }
                                if !usage.allowed || usage.limit_reached {
                                    p { class: "api-banner error", style: "margin: 6px 0;",
                                        "Лимит исчерпан — запросы временно ограничены."
                                    }
                                }
                                for win in [usage.primary.as_ref(), usage.secondary.as_ref()].into_iter().flatten() {
                                    div { style: "margin-top: 6px;",
                                        div {
                                            style: "display: flex; justify-content: space-between; font-size: 0.85em; opacity: 0.9; margin-bottom: 3px;",
                                            span {
                                                "{window_label(win.limit_window_seconds)}: {win.used_percent.round() as u32}% занято"
                                            }
                                            span {
                                                "сброс через {format_reset_duration(win.reset_after_seconds)}"
                                            }
                                        }
                                        div {
                                            style: "height: 6px; border-radius: 999px; background: rgba(255,255,255,0.12); overflow: hidden;",
                                            div {
                                                style: format!(
                                                    "height: 100%; width: {:.1}%; background: {};",
                                                    win.used_percent.clamp(0.0, 100.0),
                                                    if win.used_percent >= 90.0 {
                                                        "#ef4444"
                                                    } else if win.used_percent >= 70.0 {
                                                        "#f59e0b"
                                                    } else {
                                                        "#22c55e"
                                                    }
                                                ),
                                            }
                                        }
                                    }
                                }
                                if let Some(credits) = usage.reset_credits {
                                    p { style: "margin: 8px 0 0; font-size: 0.82em; opacity: 0.8;",
                                        "Доступные сбросы лимита: {credits}"
                                    }
                                }
                            }
                        },
                        Some(Err(usage_err)) => rsx! {
                            div { style: "display: flex; align-items: center; justify-content: space-between; gap: 8px; margin: 8px 0;",
                                span { style: "font-size: 0.84em; opacity: 0.8;",
                                    "Лимиты недоступны: {usage_err:#}"
                                }
                                button {
                                    class: "button",
                                    r#type: "button",
                                    style: "padding: 3px 8px; font-size: 0.8em;",
                                    onclick: move |_| usage_res.restart(),
                                    {tr("Повторить")}
                                }
                            }
                        },
                        None => rsx! {
                            p { style: "margin: 6px 0; font-size: 0.84em; opacity: 0.75;",
                                "Загрузка лимитов…"
                            }
                        },
                        Some(Ok(None)) => rsx! {},
                    }
                }
                div { class: "api-actions", style: "display: flex; flex-wrap: wrap; gap: 8px;",
                    button { class: "button primary", style: "flex: 1 1 140px; min-width: 0;", r#type: "button", disabled: busy(), onclick: resync,
                        {tr("Обновить модели")}
                    }
                    button { class: "button", style: "flex: 1 1 140px; min-width: 0;", r#type: "button", disabled: busy(), onclick: move |_| state::navigate(state, Screen::Model),
                        {tr("Открыть модели")}
                    }
                    button { class: "button danger", style: "flex: 0 0 auto;", r#type: "button", disabled: busy(), onclick: disconnect,
                        {tr("Отключить")}
                    }
                }
            } else {
                div { class: "api-actions",
                    button { class: "button primary", r#type: "button", disabled: busy(), onclick: start_login,
                        if busy() { {tr("Ожидание входа…")} } else { {tr("Войти через ChatGPT")} }
                    }
                    if busy() {
                        button { class: "button", r#type: "button",
                            onclick: move |_| {
                                if let Some(tok) = cancel_token.peek().as_ref() {
                                    tok.cancel();
                                }
                                busy.set(false);
                            },
                            {tr("Отмена")}
                        }
                    }
                }
                if pending.read().is_some() {
                    label { class: "field api-field", style: "margin-top: 10px;",
                        span { class: "api-field-label", {tr("Если браузер не перенаправил автоматически — вставьте URL сюда")} }
                        input {
                            r#type: "text",
                            autocomplete: "off",
                            placeholder: "http://localhost:1455/auth/callback?code=…&state=…",
                            value: "{manual_url}",
                            oninput: move |e| manual_url.set(e.value()),
                        }
                    }
                    button { class: "button", r#type: "button", onclick: finish_manual,
                        {tr("Завершить вход вручную")}
                    }
                }
            }
            if !info.read().is_empty() {
                p { class: "api-banner info", role: "status", "{info}" }
            }
            if !err.read().is_empty() {
                p { class: "api-banner error", role: "alert", "{err}" }
            }
        }
    }
}

#[component]
fn KeyPause(until: u64) -> Element {
    let remaining = move || {
        until.saturating_sub(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        )
    };
    let mut seconds = use_signal(remaining);
    use_future(move || async move {
        while *seconds.peek() > 0 {
            let delay = if *seconds.peek() > 60 {
                (*seconds.peek() - 1) % 60 + 1
            } else {
                1
            };
            services::runtime::background(async move {
                tokio::time::sleep(
                    std::time::Duration::from_secs(delay),
                )
                .await;
            })
            .await;
            seconds.set(remaining());
        }
    });
    let left = seconds();
    rsx! {
        if left > 0 {
            span { class:"api-key-pause",
                " · " {tr("Пауза")}
                if left>60 {" {left.div_ceil(60)} " {tr("мин")}} else {" {left} " {tr("с")}}
            }
        }
    }
}
