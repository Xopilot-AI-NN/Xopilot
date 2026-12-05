use crate::{
    app::{
        shared::{icons, popover::build_popover},
        state::{self, AppState, Screen},
    },
    services::{self, api_chat, model_installer},
    settings::models::main::{CloudIcon, api_provider},
};
use dioxus::prelude::*;

const TRIGGER: &str = "composer-model-trigger";
const MENU: &str = "composer-model-menu";

fn focus_trigger() {
    document::eval(
        "document.getElementById('composer-model-trigger')?.focus({preventScroll:true});",
    );
}

#[component]
pub(super) fn build_model_picker() -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut open = use_signal(|| false);
    let mut saving = use_signal(|| false);
    let screen = use_memo(move || state.read().screen);
    use_effect(move || {
        if screen() != Screen::Chat {
            open.set(false);
        }
    });
    let app = state.read();
    let model = app.model.clone();
    let remote = !model.is_empty() && !app.model_local;
    drop(app);
    rsx! {
        button {
            id: TRIGGER, class: "model-button tone-ai",
            title: if model.is_empty() { "Выбор модели".to_owned() } else { format!("Выбор модели · {model}") },
            "aria-label": "Выбор модели",
            "aria-description": if model.is_empty() { "Модель не выбрана".to_owned() } else { format!("Активная модель: {model}") },
            "aria-haspopup": "dialog", "aria-expanded": *open.read(),
            "aria-controls": open.read().then_some(MENU),
            onclick: move |_| { open.toggle(); },
            onkeydown: move |event| {
                if matches!(event.key(), Key::ArrowUp | Key::ArrowDown) && !*open.peek() {
                    event.prevent_default();
                    open.set(true);
                }
            },
            span { class: "model-robot",
                if remote { CloudIcon {} }
                else { icons::build_icon { name: if model.is_empty() { "auto_awesome" } else { "storage" } } }
            }
            span { class: "model-name",
                if model.is_empty() {
                    span { class: "desktop-model-label", "Модель не выбрана" }
                    span { class: "mobile-model-label", "Модель" }
                } else { "{model}" }
            }
            icons::build_icon { name: if *open.read() { "expand_less" } else { "expand_more" } }
        }
        if *open.read() && screen() == Screen::Chat {
            QuickModelMenu {
                saving: *saving.read(),
                on_close: move |_| open.set(false),
                on_select: move |(source, id): (Source, String)| {
                    if *saving.peek() || state.peek().busy || state.peek().live_active || state.peek().uploading { return; }
                    saving.set(true);
                    spawn(async move {
                        let result = async {
                            let store = state::store(state)?;
                            let name = services::runtime::blocking(move || match source {
                                Source::Local => model_installer::select(&store, &id),
                                Source::Api => api_chat::select_saved_model(&store, &id),
                            }).await?;
                            let mut app = state.write();
                            app.model = name;
                            app.model_local = matches!(source, Source::Local);
                            Ok(())
                        }.await;
                        saving.set(false);
                        if result.is_ok() && *open.peek() { focus_trigger(); open.set(false); }
                        state::report(state, result);
                    });
                },
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Local,
    Api,
}

struct Choice {
    id: String,
    name: String,
    details: String,
    search: String,
    source: Source,
    selected: bool,
}

#[component]
fn QuickModelMenu(
    saving: bool,
    on_close: EventHandler<()>,
    on_select: EventHandler<(Source, String)>,
) -> Element {
    let state = use_context::<Signal<AppState>>();
    let mut query = use_signal(String::new);
    let mut remote = use_resource(move || async move {
        let store = state::store(state)?;
        services::runtime::blocking(move || {
            api_chat::saved_models(&store)
        })
        .await
    });
    let app = state.read();
    let locked =
        app.busy || app.live_active || app.uploading;
    let local_name =
        app.model_local.then(|| app.model.clone());
    drop(app);
    let remote_value = remote.read();
    let mut choices = model_installer::MODELS
        .iter()
        .copied()
        .filter(|spec| {
            model_installer::installed_path(*spec).is_ok()
        })
        .map(|spec| Choice {
            id: spec.id.into(),
            name: spec.name.into(),
            details:
                if model_installer::is_imported(spec) {
                    "Локальная · импортирована"
                } else {
                    "Локальная · LiteRT-LM"
                }
                .into(),
            search: format!(
                "{} {} {} локальная",
                spec.name, spec.id, spec.filename
            )
            .to_lowercase(),
            source: Source::Local,
            selected: local_name.as_deref()
                == Some(spec.name),
        })
        .collect::<Vec<_>>();
    if let Some(Ok(models)) = remote_value.as_ref() {
        choices.extend(models.iter().map(|model| {
            let provider = api_provider(&model.url);
            Choice {
                id: model.id.clone(),
                name: model.model.clone(),
                details: format!("{provider} · API"),
                search: format!(
                    "{} {} {} api облако",
                    model.model, model.url, provider
                )
                .to_lowercase(),
                source: Source::Api,
                selected: model.selected,
            }
        }));
    }
    let search = query.read().to_lowercase();
    let total = choices.len();
    choices.retain(|model| {
        search
            .split_whitespace()
            .all(|word| model.search.contains(word))
    });
    choices.sort_by_cached_key(|model| {
        (!model.selected, model.name.to_lowercase())
    });
    rsx! {
        build_popover { id: MENU, anchor: TRIGGER, role: "dialog", label: "Готовые модели", searchable: true, onclose: on_close,
            div { class: "outlined-search quick-model-search",
                icons::build_icon { name: "search" }
                input {
                    id: "quick-model-search", "data-popover-search": "", r#type: "search",
                    "aria-label": "Поиск готовых моделей", placeholder: "Поиск моделей", autocomplete: "off",
                    value: "{query}", oninput: move |event| query.set(event.value()),
                }
            }
            if locked {
                p { class: "quick-model-notice", "Сменить модель можно после завершения текущего действия." }
            }
            if matches!(remote_value.as_ref(), Some(Err(_))) {
                p { class: "quick-model-notice", role: "status", "Не удалось загрузить сохранённые API-модели." }
                button { class: "popup-item", onclick: move |_| remote.restart(), "Повторить загрузку" }
            }
            if choices.is_empty() {
                p { class: "quick-model-notice", role: "status",
                    if remote_value.is_none() { "Загружаем модели…" }
                    else if total == 0 { "Готовых моделей пока нет. Скачайте модель или подключите API в каталоге." }
                    else { "Модели не найдены" }
                }
            }
            for choice in choices {
                button {
                    key: "{choice.id}", class: "popup-item quick-model-option", "aria-pressed": choice.selected,
                    disabled: locked || saving,
                    onclick: move |_| {
                        if choice.selected { focus_trigger(); on_close.call(()); }
                        else { on_select.call((choice.source, choice.id.clone())); }
                    },
                    span { class: "quick-model-icon",
                        match choice.source {
                            Source::Local => rsx! { icons::build_icon { name: "storage" } },
                            Source::Api => rsx! { CloudIcon {} },
                        }
                    }
                    span { class: "quick-model-copy", strong { "{choice.name}" } small { "{choice.details}" } }
                    if choice.selected { icons::build_icon { name: "check" } }
                }
            }
            button { class: "popup-item quick-model-catalog", disabled: saving,
                onclick: move |_| { on_close.call(()); state::navigate(state, Screen::Model); },
                icons::build_icon { name: "settings" } "Каталог моделей"
            }
        }
    }
}
