// Файл: App/app/settings/api_settings.rs
// Описание: Gemini, OpenRouter и любой совместимый сервер, в том числе локальный.
use crate::{
    app::state::{self, AppState},
    services::{
        self,
        api_chat::{self, ApiConfig},
    },
};
use dioxus::prelude::*;

/// Редактирует провайдера API, адрес, модель и защищённый ключ.
#[component]
pub fn build_api_settings() -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut url = use_signal(String::new);
    let mut model = use_signal(String::new);
    let mut key = use_signal(String::new);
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
    rsx! {
        section {
            class: "section",
            h2 {
                "Модель и API"
            }
            p {
                class: "notice",
                "Сохранённая модель появится в каталоге. У каждой модели свой ключ в зашифрованной базе; запросы идут напрямую выбранному провайдеру."
            }
            if !url.read().is_empty() || !model.read().is_empty() {
                button { class: "button", disabled: locked,
                    onclick: move |_| {
                        url.set(String::new()); model.set(String::new()); key.set(String::new()); trust.set(false); probe.set(None);
                        status.set(String::new()); dirty.set(true);
                    },
                    "Новое подключение"
                }
            }
            div {
                class: "row",
                for (label, endpoint) in [
                    ("Google AI Studio", "https://generativelanguage.googleapis.com/v1beta/openai"),
                    ("OpenRouter", "https://openrouter.ai/api/v1"),
                    ("llama-server", "http://127.0.0.1:8080/v1"),
                    ("Ollama", "http://127.0.0.1:11434/v1"),
                ]
                {
                    button {
                        class: "button",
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
                        "{label}"
                    }
                }
            }
            label {
                class: "field",
                "Адрес API"
                input {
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
                class: "field",
                "Идентификатор модели"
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
                class: "field",
                "API-ключ"
                input {
                    r#type: "password",
                    autocomplete: "off",
                    value: "{key}",
                    disabled: locked,
                    oninput: move |e| {
                        key.set(e.value());
                        dirty.set(true);
                    },
                }
            }
            if needs_trust {
                label {
                    class: "row",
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
                    "Доверять HTTP в частной сети"
                }
                p {
                    class: "notice",
                    role: "note",
                    "Адрес в частной сети (10.x, 172.16–31.x, 192.168.x). Запросы и API-ключ пойдут без шифрования: включайте только для собственных серверов. HTTPS надёжнее. Имена вроде server.local использовать нельзя — укажите IP."
                }
            }
            button {
                class: "button",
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
                if *checking.read() { "Проверяем…" } else { "Проверить подключение" }
            }
            match probe.read().as_ref() {
                Some(Ok(_models)) => rsx! {
                    p { class: "notice", role: "status",
                        "Подключение работает. Модели: {joined} (совместимость чата не проверялась)"
                    }
                },
                Some(Err(error)) => rsx! {
                    p { class: "danger", role: "alert", "{error}" }
                },
                None => rsx! {},
            }
            button {
                class: "button primary",
                disabled: locked,
                onclick: move |_| {
                    if *saving.peek() || state.peek().busy || state.peek().live_active || state.peek().uploading { return; }
                    let config = ApiConfig { url: url.peek().clone(), model: model.peek().clone(), key: key.peek().clone(), http_private: *trust.peek() };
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
                            url.set(saved.url); model.set(saved.model); key.set(saved.key);
                            dirty.set(false);
                            status.set("Настройки модели сохранены".into());
                            Ok(())
                        }.await;
                        saving.set(false);
                        state::report(state, result);
                    });
                },
                "Сохранить модель"
            }
            p {
                class: "notice",
                role: "status",
                "{status}"
            }
            p {
                class: "notice",
                "Для встроенной Gemma выберите локальную модель в каталоге. llama-server и Ollama запускаются отдельно."
            }
        }
    }
}
