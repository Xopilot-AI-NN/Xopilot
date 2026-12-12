// Описание: Единый каталог сохранённых API и моделей LiteRT-LM.
use crate::{
    app::{
        models::model_download::{
            MODEL_FILES_CHANGED, build_model_row,
        },
        shared::{icons, select::build_select},
        state::{self, AppState, Screen},
    },
    services::{
        self,
        api_chat::{
            self, ApiConfig, SavedApiModel,
            image_generation::{
                self, ImageInput, ImageReturn,
            },
        },
        model_installer::{self, MODELS, Model, Progress},
    },
};
use dioxus::prelude::*;

#[path = "image_api.rs"]
mod image_api;

#[derive(Clone, Copy, PartialEq)]
enum Filter {
    All,
    Ready,
    Local,
    Api,
}

enum Entry {
    Local {
        spec: Model,
        progress: Progress,
        installed: bool,
        imported: bool,
        selected: bool,
    },
    Api(SavedApiModel),
}

impl Entry {
    fn name(&self) -> &str {
        match self {
            Self::Local { spec, .. } => spec.name,
            Self::Api(model) => &model.model,
        }
    }

    fn priority(&self) -> u8 {
        match self {
            Self::Local { selected: true, .. }
            | Self::Api(SavedApiModel {
                selected: true,
                ..
            }) => 0,
            Self::Local {
                installed: true, ..
            }
            | Self::Api(_) => 1,
            Self::Local { progress, .. }
                if !progress.phase.is_empty() =>
            {
                2
            }
            _ => 3,
        }
    }

    fn size(&self) -> f64 {
        match self {
            Self::Local { spec, .. } => spec
                .size
                .strip_suffix(" GB")
                .and_then(|size| size.parse().ok())
                .unwrap_or(f64::INFINITY),
            Self::Api(_) => f64::INFINITY,
        }
    }

    fn matches(
        &self,
        filter: Filter,
        terms: &[&str],
    ) -> bool {
        let (visible, search) = match self {
            Self::Local {
                spec,
                installed,
                imported,
                ..
            } => (
                filter != Filter::Api
                    && (filter != Filter::Ready
                        || *installed),
                format!(
                    "{} {} {} {} локальная litert {}",
                    spec.name,
                    spec.id,
                    spec.filename,
                    spec.size,
                    if *imported {
                        "импортирована"
                    } else {
                        ""
                    }
                ),
            ),
            Self::Api(model) => (
                filter != Filter::Local,
                format!(
                    "{} {} {} облако api",
                    model.model,
                    model.url,
                    api_provider(&model.url)
                ),
            ),
        };
        let search = search.to_lowercase();
        visible
            && terms
                .iter()
                .all(|word| search.contains(word))
    }
}

pub(crate) fn api_provider(url: &str) -> String {
    let host = reqwest::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned));
    match host.as_deref() {
        Some("generativelanguage.googleapis.com") => {
            "Google AI Studio".into()
        }
        Some("openrouter.ai") => "OpenRouter".into(),
        Some(host) => reqwest::Url::parse(url)
            .ok()
            .and_then(|url| {
                url.port()
                    .map(|port| format!("{host}:{port}"))
            })
            .unwrap_or_else(|| host.into()),
        None => "Совместимый API".into(),
    }
}

#[component]
pub fn build_model_catalog() -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut query = use_signal(String::new);
    let mut filter = use_signal(|| Filter::All);
    let mut sorting = use_signal(|| "ready".to_owned());
    let mut statuses = use_signal(|| {
        MODELS
            .iter()
            .map(|spec| model_installer::progress(spec.id))
            .collect::<Vec<_>>()
    });
    let mut changing_api = use_signal(|| false);
    let provider_is_local =
        use_memo(move || state.read().model_local);
    let mut api = use_resource(move || {
        let _local = provider_is_local();
        async move {
            let store = state::store(state)?;
            services::runtime::blocking(move || {
                api_chat::saved_models(&store)
            })
            .await
        }
    });
    use_future(move || async move {
        loop {
            let next = MODELS
                .iter()
                .map(|spec| {
                    model_installer::progress(spec.id)
                })
                .collect::<Vec<_>>();
            if *statuses.peek() != next {
                statuses.set(next);
            }
            services::runtime::background(async {
                tokio::time::sleep(
                    std::time::Duration::from_millis(250),
                )
                .await
            })
            .await;
        }
    });
    let _files = *MODEL_FILES_CHANGED.read();
    let q = query.read().to_lowercase();
    let terms = q.split_whitespace().collect::<Vec<_>>();
    let selected_filter = *filter.read();
    let app = state.read();
    let locked = app.busy
        || app.live_active
        || app.uploading
        || *changing_api.read();
    let mut entries = MODELS
        .iter()
        .copied()
        .enumerate()
        .map(|(index, spec)| {
            let installed =
                model_installer::installed_path(spec)
                    .is_ok();
            Entry::Local {
                spec,
                progress: statuses
                    .read()
                    .get(index)
                    .cloned()
                    .unwrap_or_default(),
                installed,
                imported: installed
                    && model_installer::is_imported(spec),
                selected: installed
                    && app.model_local
                    && app.model == spec.name,
            }
        })
        .collect::<Vec<_>>();
    drop(app);
    let remote = api.read();
    if let Some(Ok(models)) = remote.as_ref() {
        entries
            .extend(models.iter().cloned().map(Entry::Api));
    }
    entries.retain(|entry| {
        entry.matches(selected_filter, &terms)
    });
    let sort = sorting.read();
    entries.sort_by(|a, b| {
        let name = || {
            a.name()
                .to_lowercase()
                .cmp(&b.name().to_lowercase())
        };
        match sort.as_str() {
            "name" => name(),
            "size" => a
                .size()
                .total_cmp(&b.size())
                .then_with(name),
            _ => a
                .priority()
                .cmp(&b.priority())
                .then_with(|| a.size().total_cmp(&b.size()))
                .then_with(name),
        }
    });
    let count = entries.len();
    rsx! {
        style { {include_str!("catalog.css")} }
        div { class: "model-catalog model-library",
            div { class: "model-library-toolbar",
                div { class: "outlined-search model-library-search",
                    icons::build_icon { name: "search" }
                    input {
                        id: "model-search", "aria-label": "Поиск моделей", placeholder: "Поиск моделей",
                        value: "{query}",
                        oninput: move |event| query.set(event.value()),
                        onkeydown: move |event| {
                            if event.key() == Key::Escape && !query.peek().is_empty() {
                                event.stop_propagation(); query.set(String::new());
                            }
                        },
                    }
                }
                build_select {
                    id: "model-sort", label: "Сортировка моделей", value: sorting.read().clone(),
                    options: vec![("ready".into(), "Готовые сначала".into()), ("name".into(), "По названию".into()), ("size".into(), "По размеру".into())],
                    onchange: move |value| sorting.set(value),
                }
            }
            div { class: "model-library-filters", role: "group", "aria-label": "Категории моделей",
                for (choice, label) in [(Filter::All, "Все"), (Filter::Ready, "Готовые"), (Filter::Local, "Локальные"), (Filter::Api, "API")] {
                    button { class: "button model-filter", "aria-pressed": selected_filter == choice, onclick: move |_| filter.set(choice), "{label}" }
                }
            }
            div { class: "model-library-actions",
                super::import::build_model_import {}
                button { class: "button model-api-row", disabled: locked, onclick: move |_| state::navigate(state, Screen::Api),
                    CloudIcon {} "Подключить API"
                }
            }
            image_api::ImageApiSettings { locked }
            if matches!(remote.as_ref(), Some(Err(_))) {
                div { class: "model-library-empty", role: "status",
                    p { "Не удалось загрузить сохранённые API-модели." }
                    button { class: "button", onclick: move |_| api.restart(), "Повторить" }
                }
            }
            div { class: "model-library-list", "aria-label": "Список моделей",
                if count == 0 {
                    p { class: "model-library-empty", role: "status",
                        if remote.is_none() && selected_filter != Filter::Local { "Загружаем каталог…" }
                        else if !terms.is_empty() { "Модели не найдены. Попробуйте другое название." }
                        else if selected_filter == Filter::Api { "Нет сохранённых API-моделей." }
                        else { "Здесь появятся готовые модели после импорта, загрузки или подключения API." }
                    }
                }
                for entry in entries {
                    match entry {
                        Entry::Local { spec, progress, .. } => rsx! {
                            build_model_row { key: "local-{spec.id}", id: spec.id.to_string(), progress, selection_locked: locked }
                        },
                        Entry::Api(model) => rsx! {
                            SavedModelRow { key: "api-{model.id}", model, locked, changing_api,
                                on_updated: move |_| api.restart(),
                                on_select: move |id: String| {
                                    if *changing_api.peek() || state.peek().busy || state.peek().live_active || state.peek().uploading { return; }
                                    changing_api.set(true);
                                    spawn(async move {
                                        let result = async {
                                            let store = state::store(state)?;
                                            let name = services::runtime::blocking(move || api_chat::select_saved_model(&store, &id)).await?;
                                            {
                                                let mut app = state.write();
                                                app.model = name;
                                                app.model_local = false;
                                                app.model_connection_changed();
                                            }
                                            api.restart();
                                            Ok(())
                                        }.await;
                                        changing_api.set(false);
                                        state::report(state, result);
                                    });
                                },
                                on_remove: move |id: String| {
                                    if *changing_api.peek() { return; }
                                    changing_api.set(true);
                                    spawn(async move {
                                        let result = async {
                                            let store = state::store(state)?;
                                            services::runtime::blocking(move || api_chat::remove_saved_model(&store, &id)).await?;
                                            api.restart();
                                            Ok(())
                                        }.await;
                                        changing_api.set(false);
                                        state::report(state, result);
                                    });
                                },
                            }
                        },
                    }
                }
            }
            div { class: "model-catalog-footer",
                p { class: "notice", "Генерация изображений: подключите https://api.openai.com/v1 с gpt-image-1, gpt-image-1-mini или gpt-image-1.5. Это отдельные модели, не текстовый чат." }
                p { class: "notice", "Загрузка моделей продолжается после закрытия окна." }
                button { class: "text-button", disabled: locked,
                    onclick: move |_| {
                        spawn(async move { state::report(state, services::runtime::blocking(services::litert::unload).await); });
                    },
                    "Освободить память"
                }
            }
            if !services::litert::available() {
                p { class: "notice", "Локальный запуск недоступен: в сборке нет LiteRT." }
            }
        }
    }
}

#[component]
pub(crate) fn CloudIcon() -> Element {
    rsx! {
        svg { xmlns: "http://www.w3.org/2000/svg", view_box: "0 0 24 24", width: "20", height: "20", fill: "none", "aria-hidden": "true",
            path { d: "M7.5 18h10a4 4 0 0 0 .4-7.98A6 6 0 0 0 6.4 9.3 4.4 4.4 0 0 0 7.5 18Z", stroke: "currentColor", stroke_width: "1.7", stroke_linejoin: "round" }
        }
    }
}

#[component]
fn SavedModelRow(
    model: SavedApiModel,
    locked: bool,
    mut changing_api: Signal<bool>,
    on_updated: EventHandler<()>,
    on_select: EventHandler<String>,
    on_remove: EventHandler<String>,
) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut edit = use_signal(|| None::<ApiConfig>);
    let mut error = use_signal(String::new);
    let mut deleting = use_signal(|| false);
    let id = model.id.clone();
    let edit_id = id.clone();
    let provider = api_provider(&model.url);
    let needs_trust = !model.http_private
        && api_chat::private_http_hint(&model.url);
    let editable = ApiConfig {
        url: model.url.clone(),
        model: model.model.clone(),
        key: String::new(),
        http_private: model.http_private,
    };
    let mut open_edit = move |config| {
        error.set(String::new());
        edit.set(Some(config));
    };
    let images = image_generation::capabilities(
        &model.url,
        &model.model,
    );
    let input = match images.input {
        ImageInput::ChatVision => {
            "Ввод изображений: анализ в чате"
        }
        ImageInput::ProviderDependent => {
            "Ввод изображений: зависит от модели и API"
        }
        ImageInput::NotSupportedByRoute => {
            "Ввод изображений: нет, только описание"
        }
    };
    let output = match images.returns {
        ImageReturn::PngBase64 => {
            "Возвращает PNG · генерация доступна"
        }
        ImageReturn::NotSupportedByApp => {
            "Вывод изображений и генерация не подключены"
        }
    };
    rsx! {
        section { class: "model-card model-api-card", "data-model-kind": "api",
            div { class: "model-card-main",
                span { class: "model-icon tone-create", CloudIcon {} }
                span { class: "catalog-copy",
                    strong { "{model.model}" }
                    small { "{provider} · API" }
                    if needs_trust { small { "Требуется доверие к HTTP" } }
                    small { "{input}" }
                    small { "{output}" }
                }
                div { class: "model-card-actions",
                    button { class: "button primary", disabled: locked || (model.selected && !needs_trust),
                        onclick: {
                            let config = editable.clone();
                            move |_| {
                                if needs_trust { open_edit(config.clone()); }
                                else { on_select.call(id.clone()); }
                            }
                        },
                        if needs_trust { "Настроить доверие" } else if model.selected { "Выбрана" } else { "Выбрать" }
                    }
                    button {
                        class: "plain-icon", "aria-label": "Редактировать API-модель",
                        disabled: locked || *deleting.read(),
                        onclick: move |_| open_edit(editable.clone()),
                        icons::build_icon { name: "edit" }
                    }
                    if !model.selected {
                        button { class: "plain-icon model-remove-api", title: "Удалить подключение", "aria-label": "Удалить подключение",
                            disabled: locked || edit.read().is_some(), onclick: move |_| deleting.set(true), icons::build_icon { name: "delete_outline" }
                        }
                    }
                }
            }
            if let Some(config) = edit.read().clone() {
                form {
                    class: "model-api-edit",
                    onsubmit: move |event| {
                        event.prevent_default();
                        let value = state.peek();
                        if *changing_api.peek() || value.busy || value.live_active || value.uploading { return; }
                        drop(value);
                        let Some(config) = edit.peek().clone() else { return; };
                        let id = edit_id.clone();
                        changing_api.set(true);
                        error.set(String::new());
                        spawn(async move {
                            let result = async {
                                let store = state::store(state)?;
                                services::runtime::blocking(move || api_chat::update_saved_model(&store, &id, &config)).await
                            }.await;
                            changing_api.set(false);
                            match result {
                                Ok(active) => {
                                    if let Some(name) = active {
                                        let mut app = state.write();
                                        app.model = name;
                                        app.model_connection_changed();
                                    }
                                    edit.set(None);
                                    on_updated.call(());
                                }
                                Err(cause) => error.set(cause.to_string()),
                            }
                        });
                    },
                    label { class: "field", "Адрес API",
                        input { r#type: "url", required: true, disabled: locked, value: "{config.url}",
                            onmounted: move |event| async move { let _ = event.data().set_focus(true).await; },
                            oninput: move |event| {
                                if let Some(config) = edit.write().as_mut() {
                                    let next = event.value();
                                    if next != config.url {
                                        config.http_private = false;
                                        config.url = next;
                                    }
                                }
                            }
                        }
                    }
                    if api_chat::private_http_hint(&config.url) {
                        label { class: "row",
                            input { r#type: "checkbox", checked: config.http_private, disabled: locked,
                                onchange: move |event| { if let Some(config) = edit.write().as_mut() { config.http_private = event.checked(); } }
                            }
                            "Доверять HTTP в частной сети"
                        }
                        p { class: "notice", "Сообщения и ключ передаются без шифрования. Включайте только для своего сервера в доверенной сети." }
                    }
                    label { class: "field", "Идентификатор модели",
                        input { required: true, disabled: locked, value: "{config.model}",
                            oninput: move |event| { if let Some(config) = edit.write().as_mut() { config.model = event.value(); } }
                        }
                    }
                    label { class: "field", "Новый ключ API",
                        input { r#type: "password", autocomplete: "new-password", disabled: locked, value: "{config.key}",
                            oninput: move |event| { if let Some(config) = edit.write().as_mut() { config.key = event.value(); } }
                        }
                        small { class: "notice", "Оставьте поле пустым, чтобы сохранить ключ для прежнего адреса." }
                    }
                    if !error.read().is_empty() {
                        p { class: "error-text", role: "alert", "{error}" }
                    }
                    div { class: "row",
                        button { class: "button primary", r#type: "submit", disabled: locked, "Сохранить изменения" }
                        button { class: "button", r#type: "button", disabled: locked, onclick: move |_| edit.set(None), "Отмена" }
                    }
                }
            }
            if *deleting.read() {
                div { class: "model-library-confirm", role: "alert",
                    p { "Удалить API-подключение и его сохранённый ключ? Чаты сохранятся." }
                    div { class: "row",
                        button { class: "button", onclick: move |_| deleting.set(false), "Отмена" }
                        button { class: "button danger", disabled: locked || model.selected,
                            onclick: move |_| { deleting.set(false); on_remove.call(model.id.clone()); },
                            "Удалить подключение"
                        }
                    }
                }
            }
        }
    }
}
