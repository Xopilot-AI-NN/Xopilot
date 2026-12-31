use crate::app::i18n::tr;
use crate::{
    app::{
        shared::{
            icons, popover::build_popover,
            virtual_models::VirtualModels,
        },
        state::{self, AppState, Screen},
    },
    services::{
        self,
        api_chat::{self, reasoning},
        model_installer,
    },
    settings::models::main::{CloudIcon, account_label},
};
use dioxus::prelude::*;

const TRIGGER: &str = "composer-model-trigger";
const MENU: &str = "composer-model-menu";
const TRUST_MENU: &str = "composer-http-trust-menu";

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
    let mut confirmation =
        use_signal(|| None::<(String, String)>);
    let chat_visible = use_memo(move || {
        let app = state.read();
        app.screen == Screen::Chat
            || (app.panel_docked
                && matches!(
                    app.screen,
                    Screen::Canvas | Screen::Workspaces
                ))
    });
    use_effect(move || {
        if !chat_visible() {
            open.set(false);
            confirmation.set(None);
        }
    });
    let app = state.read();
    let model = app.model.clone();
    let remote = !model.is_empty() && !app.model_local;
    let model_label = model
        .strip_prefix("models/")
        .filter(|short| !short.is_empty())
        .unwrap_or(&model);
    let locked =
        app.busy || app.live_active || app.uploading;
    drop(app);
    let mut close = move || {
        open.set(false);
        confirmation.set(None);
    };
    let mut select =
        move |source,
              id: String,
              trusted_url: Option<String>| {
            let app = state.peek();
            if *saving.peek()
                || app.busy
                || app.live_active
                || app.uploading
            {
                return;
            }
            drop(app);
            saving.set(true);
            spawn(async move {
                let result = async {
                let store = state::store(state)?;
                let name = services::runtime::blocking(move || match (source, trusted_url) {
                    (Source::Local, _) => model_installer::select(&store, &id),
                    (Source::Api, None) => api_chat::select_saved_model(&store, &id),
                    (Source::Api, Some(url)) => api_chat::trust_and_select_saved_model(&store, &id, &url),
                }).await?;
                let mut app = state.write();
                app.model = name;
                app.model_local = matches!(source, Source::Local);
                app.model_connection_changed();
                app.error = None;
                Ok(())
            }.await;
                saving.set(false);
                if *open.peek() {
                    focus_trigger();
                    close();
                }
                state::report(state, result);
            });
        };
    rsx! {
        button {
            id: TRIGGER, class: "model-button tone-ai",
            title: if model.is_empty() { tr("Выбор модели").to_owned() } else { format!("{} · {model}", tr("Выбор модели")) },
            "aria-label": tr("Выбор модели"),
            "aria-description": if model.is_empty() { tr("Модель не выбрана").to_owned() } else { format!("{}: {model}", tr("Активная модель")) },
            "aria-haspopup": "dialog", "aria-expanded": *open.read(),
            "aria-controls": open.read().then_some(if confirmation.read().is_some() { TRUST_MENU } else { MENU }),
            onclick: move |_| { if *open.peek() { close(); } else { open.set(true); } },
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
                    span { class: "desktop-model-label", {tr("Выбрать модель")} }
                    span { class: "mobile-model-label", {tr("Модель")} }
                } else { "{model_label}" }
            }
            icons::build_icon { name: if *open.read() { "expand_less" } else { "expand_more" } }
        }
        if *open.read() && chat_visible() {
            if let Some((id, url)) = confirmation.read().clone() {
                build_popover {
                    id: TRUST_MENU, anchor: TRIGGER, role: "dialog", label: tr("Доверие к локальному HTTP"),
                    onclose: move |_| close(),
                    div { class: "quick-model-trust",
                        strong { {tr("Доверять этому HTTP-адресу?")} }
                        code { "{url}" }
                        p { class: "notice", {tr("Сообщения и API-ключ, если он задан, передаются без шифрования. Подтверждайте только для своего сервера в доверенной сети.")} }
                        div { class: "row",
                            button { class: "button", disabled: *saving.read(), onclick: move |_| confirmation.set(None), {tr("Назад")} }
                            button { class: "button primary", disabled: locked || *saving.read(),
                                onclick: move |_| select(Source::Api, id.clone(), Some(url.clone())),
                                {tr("Доверять и выбрать")}
                            }
                        }
                    }
                }
            } else {
                QuickModelMenu {
                    saving: *saving.read(),
                    on_close: move |_| close(),
                    on_select: move |(source, id, untrusted_url): (Source, String, Option<String>)| {
                        if let Some(url) = untrusted_url {
                            confirmation.set(Some((id, url)));
                        } else {
                            select(source, id, None);
                        }
                    },
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Local,
    Api,
}

#[derive(Clone)]
struct Choice {
    id: String,
    name: String,
    details: String,
    search: String,
    source: Source,
    selected: bool,
    untrusted_url: Option<String>,
}

#[derive(Clone, PartialEq)]
struct ReasoningTarget {
    endpoint: String,
    model: String,
    control: reasoning::Control,
    saved: Option<reasoning::Effort>,
}

#[component]
fn QuickModelMenu(
    saving: bool,
    on_close: EventHandler<()>,
    on_select: EventHandler<(
        Source,
        String,
        Option<String>,
    )>,
) -> Element {
    let state = use_context::<Signal<AppState>>();
    let mut query = use_signal(String::new);
    let mut provider_filter = use_signal(String::new);
    let mut provider_menu_open = use_signal(|| false);
    state::use_migrated_model_discovery();
    let revision = use_memo(move || {
        state.read().model_metadata_revision
    });
    let mut remote = use_resource(move || {
        let _revision = revision();
        async move {
            let store = state::store(state)?;
            services::runtime::blocking(move || {
                api_chat::catalog_models(&store, false)
            })
            .await
        }
    });
    let model_key = use_memo(move || {
        let value = state.read();
        (
            value.session_revision,
            value.model_metadata_revision,
            value.model.clone(),
            value.model_local,
        )
    });
    let reasoning_info = use_resource(move || {
        let key = model_key();
        let store = state.peek().store.clone();
        async move {
            if key.2.is_empty() || key.3 {
                return (key, None::<ReasoningTarget>);
            }
            let Some(store) = store else {
                return (key, None);
            };
            let expected = key.2.clone();
            let loaded =
                services::runtime::blocking(move || {
                    let config =
                        api_chat::selected_configuration(
                            &store,
                        )?;
                    if config.model != expected {
                        return Ok(None);
                    }
                    let Some(control) =
                        api_chat::reasoning_control(
                            &config,
                        )
                    else {
                        return Ok(None);
                    };
                    let endpoint =
                        api_chat::endpoint(&config);
                    let saved = reasoning::load_for_api(
                        &store,
                        &endpoint,
                        &config.model,
                    )?;
                    Ok::<_, anyhow::Error>(Some(
                        ReasoningTarget {
                            endpoint,
                            model: config.model,
                            control,
                            saved,
                        },
                    ))
                })
                .await
                .ok()
                .flatten();
            (key, loaded)
        }
    });
    let mut draft_effort =
        use_signal(|| None::<(String, reasoning::Effort)>);

    let app = state.read();
    let locked =
        app.busy || app.live_active || app.uploading;
    let local_name =
        app.model_local.then(|| app.model.clone());
    drop(app);
    let key = model_key();
    let active_reasoning = reasoning_info
        .read()
        .as_ref()
        .filter(|(k, _)| *k == key)
        .and_then(|(_, target)| target.clone());

    let remote_value = remote.read();
    let filter = provider_filter();
    let provider_choices = remote_value
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .into_iter()
        .flatten()
        .map(|entry| {
            (
                entry.provider_id.as_str(),
                account_label(
                    &entry.saved.url,
                    &entry.saved.account,
                ),
            )
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut choices = model_installer::MODELS
        .iter()
        .copied()
        .filter(|spec| {
            (filter.is_empty() || filter == "local")
                && model_installer::installed_path(*spec)
                    .is_ok()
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
            untrusted_url: None,
        })
        .collect::<Vec<_>>();
    if let Some(Ok(models)) = remote_value.as_ref() {
        choices.extend(models.iter().filter(|entry| filter.is_empty() || entry.provider_id == filter).map(|entry| {
            let model = &entry.saved;
            let provider = account_label(&model.url,&model.account);
            let has_reasoning =
                reqwest::Url::parse(&model.url)
                    .ok()
                    .is_some_and(|u| {
                        reasoning::Control::for_chat(
                            &u,
                            &model.model,
                        )
                        .is_some()
                    });
            Choice {
                id: model.id.clone(),
                name: entry.name.clone(),
                details: if has_reasoning {
                    format!("{provider} · API · мышление")
                } else {
                    format!("{provider} · API")
                },
                search: format!(
                    "{} {} {} {} api облако",
                    entry.name, model.model, model.url, provider
                )
                .to_lowercase(),
                source: Source::Api,
                selected: model.selected,
                untrusted_url: (!model.http_private
                    && api_chat::private_http_hint(
                        &model.url,
                    ))
                .then(|| model.url.clone()),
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

    let persist_effort =
        move |target: ReasoningTarget,
              effort: reasoning::Effort| {
            let mut draft = draft_effort;
            draft.set(Some((target.model.clone(), effort)));
            let store = state.peek().store.clone();
            if let Some(store) = store {
                spawn(async move {
                    let result =
                        services::runtime::blocking(
                            move || {
                                reasoning::save_for_api(
                                    &store,
                                    &target.endpoint,
                                    &target.model,
                                    Some(effort),
                                )
                            },
                        )
                        .await;
                    state::report(state, result);
                });
            }
        };

    let visible_count = choices.len();
    rsx! {
        build_popover { id: MENU, anchor: TRIGGER, role: "dialog", label: tr("Готовые модели"), searchable: true, onclose: on_close,
            div { class: "outlined-search quick-model-search",
                icons::build_icon { name: "search" }
                input {
                    id: "quick-model-search", "data-popover-search": "", r#type: "search",
                    "aria-label": tr("Поиск готовых моделей"), placeholder: tr("Поиск моделей"), autocomplete: "off",
                    value: "{query}", oninput: move |event| query.set(event.value()),
                }
            }
            if !provider_choices.is_empty() {
                {
                    let menu_open = *provider_menu_open.read();
                    let active_label = match filter.as_str() {
                        "" => tr("Все провайдеры").to_owned(),
                        "local" => tr("Локальные модели").to_owned(),
                        id => provider_choices
                            .get(id)
                            .cloned()
                            .unwrap_or_else(|| tr("Все провайдеры").to_owned()),
                    };
                    let options = std::iter::once((
                        String::new(),
                        tr("Все провайдеры").to_owned(),
                    ))
                    .chain(std::iter::once((
                        "local".to_owned(),
                        tr("Локальные модели").to_owned(),
                    )))
                    .chain(
                        provider_choices
                            .iter()
                            .map(|(id, name)| ((*id).to_owned(), name.clone())),
                    )
                    .collect::<Vec<_>>();
                    rsx! {
                        div { class: "quick-model-provider-wrap",
                            button {
                                r#type: "button",
                                class: "quick-model-provider",
                                "aria-label": tr("Провайдер модели"),
                                "aria-haspopup": "listbox",
                                "aria-expanded": menu_open,
                                onclick: move |_| provider_menu_open.set(!menu_open),
                                span { class: "quick-model-provider-label", "{active_label}" }
                                icons::build_icon { name: if menu_open { "expand_less" } else { "expand_more" } }
                            }
                            if menu_open {
                                div {
                                    class: "quick-model-provider-menu",
                                    role: "listbox",
                                    "aria-label": tr("Провайдер модели"),
                                    for (id, name) in options {
                                        {
                                            let selected = filter == id;
                                            let next = id.clone();
                                            rsx! {
                                                button {
                                                    key: "{id}",
                                                    r#type: "button",
                                                    role: "option",
                                                    class: "popup-item quick-model-provider-option",
                                                    "aria-selected": selected,
                                                    onclick: move |_| {
                                                        provider_filter.set(next.clone());
                                                        provider_menu_open.set(false);
                                                    },
                                                    span { class: "quick-model-provider-option-label", "{name}" }
                                                    if selected {
                                                        icons::build_icon { name: "check" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if locked {
                p { class: "quick-model-notice", {tr("Сменить модель можно после завершения текущего действия.")} }
            }
            if matches!(remote_value.as_ref(), Some(Err(_))) {
                p { class: "quick-model-notice", role: "status", {tr("Не удалось загрузить сохранённые API-модели.")} }
                button { class: "popup-item", onclick: move |_| remote.restart(), {tr("Повторить загрузку")} }
            }
            if choices.is_empty() {
                p { class: "quick-model-notice", role: "status",
                    if remote_value.is_none() { {tr("Загружаем модели…")} }
                    else if total == 0 { {tr("Готовых моделей пока нет. Скачайте модель или подключите API в каталоге.")} }
                    else { {tr("Модели не найдены")} }
                }
            }
            if visible_count > 0 {
                VirtualModels { key: "{search}:{filter}", label: tr("Доступные модели"), len: visible_count, height: 310, row_px: 62,
                    row: move |index: usize| {
                        let choice = choices[index].clone();
                        rsx! {
                            button {
                                key: "{choice.id}", class: "popup-item quick-model-option", "aria-pressed": choice.selected,
                                disabled: locked || saving,
                                onclick: {
                                    let choice = choice.clone();
                                    move |_| {
                                        if choice.selected && choice.untrusted_url.is_none() { focus_trigger(); on_close.call(()); }
                                        else { on_select.call((choice.source, choice.id.clone(), choice.untrusted_url.clone())); }
                                    }
                                },
                                span { class: "quick-model-icon",
                                    match choice.source {
                                        Source::Local => rsx! { icons::build_icon { name: "storage" } },
                                        Source::Api => rsx! { CloudIcon {} },
                                    }
                                }
                                span { class: "quick-model-copy",
                                    strong { "{choice.name}" }
                                    small { "{choice.details}" }
                                    if choice.untrusted_url.is_some() { small { {tr("Требуется доверие к HTTP")} } }
                                }
                                if choice.selected { icons::build_icon { name: "check" } }
                            }
                        }
                    }
                }
            }
            if let Some(target) = active_reasoning {
                {
                    let levels = target.control.levels();
                    let default_effort = levels
                        .iter()
                        .copied()
                        .find(|e| *e == reasoning::Effort::Medium)
                        .or_else(|| levels.first().copied())
                        .unwrap_or(reasoning::Effort::Medium);
                    let current = draft_effort
                        .read()
                        .as_ref()
                        .filter(|(m, e)| *m == target.model && levels.contains(e))
                        .map(|(_, e)| *e)
                        .or_else(|| target.saved.filter(|e| levels.contains(e)))
                        .unwrap_or(default_effort);
                    let max_idx = levels.len().saturating_sub(1);
                    let idx = levels.iter().position(|e| *e == current).unwrap_or(0);
                    let pct = if max_idx == 0 {
                        0.0
                    } else {
                        (idx as f64 / max_idx as f64) * 100.0
                    };
                    let target_input = target.clone();
                    let target_change = target.clone();
                    rsx! {
                        div {
                            id: "model-reasoning-slider",
                            class: "reasoning-slider-card",
                            div { class: "reasoning-slider-header",
                                span { class: "reasoning-slider-title", {tr("Уровень мышления")} }
                                strong { class: "reasoning-slider-value", "{current.label()}" }
                            }
                            div { class: "reasoning-slider-track-wrap",
                                div { class: "reasoning-slider-track",
                                    div {
                                        class: "reasoning-slider-fill",
                                        style: "width: {pct:.2}%;",
                                    }
                                    div { class: "reasoning-slider-dots",
                                        for (step_idx, _) in levels.iter().enumerate() {
                                            span {
                                                key: "{step_idx}",
                                                class: if step_idx <= idx { "reasoning-slider-dot active" } else { "reasoning-slider-dot" },
                                            }
                                        }
                                    }
                                    span {
                                        class: "reasoning-slider-thumb",
                                        style: "left: {pct:.2}%;",
                                    }
                                }
                                input {
                                    id: "reasoning-effort-range",
                                    class: "reasoning-slider-input",
                                    r#type: "range",
                                    min: "0",
                                    max: "{max_idx}",
                                    step: "1",
                                    value: "{idx}",
                                    "aria-label": tr("Уровень мышления"),
                                    "aria-valuetext": "{current.label()}",
                                    oninput: move |event| {
                                        if let Ok(next_idx) = event.value().parse::<usize>()
                                            && let Some(&next) = levels.get(next_idx)
                                        {
                                            draft_effort.set(Some((target_input.model.clone(), next)));
                                        }
                                    },
                                    onchange: move |event| {
                                        if let Ok(next_idx) = event.value().parse::<usize>()
                                            && let Some(&next) = levels.get(next_idx)
                                        {
                                            persist_effort(target_change.clone(), next);
                                        }
                                    },
                                }
                            }
                            div { class: "reasoning-slider-labels",
                                for (step_idx, &effort) in levels.iter().enumerate() {
                                    button {
                                        key: "{step_idx}",
                                        r#type: "button",
                                        class: if effort == current { "reasoning-slider-stop active" } else { "reasoning-slider-stop" },
                                        onclick: {
                                            let target_stop = target.clone();
                                            move |_| persist_effort(target_stop.clone(), effort)
                                        },
                                        "{effort.short_label()}"
                                    }
                                }
                            }
                        }
                    }
                }
            }
            button { class: "popup-item quick-model-catalog", disabled: saving,
                onclick: move |_| { on_close.call(()); state::navigate(state, Screen::Model); },
                icons::build_icon { name: "settings" } {tr("Каталог моделей")}
            }
        }
    }
}
