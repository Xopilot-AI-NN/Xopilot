use crate::{
    app::state::{self, AppState},
    services::api_chat::image_generation::compatible::{
        self, CompatibleConfig,
    },
};
use dioxus::prelude::*;

#[component]
pub(super) fn ImageApiSettings(locked: bool) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut target = use_signal(|| {
        state
            .peek()
            .store
            .as_ref()
            .map(compatible::active)
            .transpose()
            .map(|config| {
                config.flatten().map(|config| {
                    (
                        config.url.clone(),
                        config.model.clone(),
                        config.endpoint(),
                    )
                })
            })
            .map_err(|_| ())
    });
    let mut url = use_signal(|| {
        target
            .peek()
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
            .map(|config| config.0.clone())
            .unwrap_or_default()
    });
    let mut model = use_signal(|| {
        target
            .peek()
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
            .map(|config| config.1.clone())
            .unwrap_or_default()
    });
    let mut key = use_signal(String::new);
    let editable = !locked && state.read().store.is_some();
    rsx! {
        details { class: "model-images-api themed-disclosure",
            summary {
                span { class: "model-images-title", "Генерация изображений" }
                small {
                    class: "model-images-status",
                    "data-active": matches!(&*target.read(), Ok(Some(_))),
                    match &*target.read() {
                        Ok(Some(_)) => "Включена",
                        Ok(None) => "Выключена",
                        Err(()) => "Ошибка настроек",
                    }
                }
            }
            p { class: "notice", "Для генерации Xopilot отправляет описание и отдельный ключ на указанный HTTPS-адрес. Модель чата остаётся выбранной." }
            form {
                class: "model-images-form",
                onsubmit: move |event| {
                    event.prevent_default();
                    if !editable || state.peek().busy || state.peek().live_active || state.peek().uploading { return; }
                    let result = (|| {
                        let config = CompatibleConfig { url: url.peek().clone(), model: model.peek().clone(), key: key.peek().clone() }.checked()?;
                        compatible::activate(&state::store(state)?, config.clone())?;
                        target.set(Ok(Some((config.url.clone(), config.model.clone(), config.endpoint()))));
                        key.set(String::new());
                        let mut app = state.write();
                        app.model_connection_changed();
                        app.notice = Some("Режим совместимого Images API включён".into());
                        Ok(())
                    })();
                    state::report(state, result);
                },
                label { class: "field model-images-url",
                    "Базовый HTTPS-адрес"
                    input { r#type: "url", placeholder: "https://images.example.com/v1", maxlength: 1024, required: true,
                        value: "{url}", disabled: !editable, oninput: move |event| url.set(event.value()) }
                }
                label { class: "field",
                    "Идентификатор модели"
                    input { placeholder: "Например, image-1", maxlength: 200, required: true,
                        value: "{model}", disabled: !editable, oninput: move |event| model.set(event.value()) }
                }
                label { class: "field",
                    "Ключ Images API"
                    input { r#type: "password", autocomplete: "off", maxlength: 4096, required: true,
                        value: "{key}", disabled: !editable, oninput: move |event| key.set(event.value()) }
                }
                div { class: "row model-images-actions",
                    button { class: "button primary", r#type: "submit", disabled: !editable, "Сохранить и включить" }
                    if !matches!(&*target.read(), Ok(None)) {
                        button { class: "button", r#type: "button", disabled: !editable,
                            onclick: move |_| {
                                if state.peek().busy || state.peek().live_active || state.peek().uploading { return; }
                                let result = (|| {
                                    compatible::disable(&state::store(state)?)?;
                                    target.set(Ok(None));
                                    key.set(String::new());
                                    let mut app = state.write();
                                    app.model_connection_changed();
                                    app.notice = Some("Режим совместимого Images API выключен".into());
                                    Ok(())
                                })();
                                state::report(state, result);
                            },
                            "Выключить и удалить ключ"
                        }
                    }
                }
            }
            p { class: "notice model-images-contract", "API должен возвращать PNG в data[0].b64_json для POST /images/generations." }
            match &*target.read() {
                Ok(Some((_, model, endpoint))) => rsx! {
                    p { class: "notice", role: "status", "Включено: {endpoint} · модель {model}" }
                },
                Ok(None) => rsx! {},
                Err(()) => rsx! { p { class: "notice", role: "status", "Настройки не прочитаны. Сохраните заново или выключите режим." } },
            }
        }
    }
}
