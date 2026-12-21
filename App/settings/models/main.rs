// Описание: Единый каталог сохранённых API и моделей LiteRT-LM.
use crate::app::i18n::tr;
use crate::{
    app::{
        models::model_download::{
            MODEL_FILES_CHANGED, build_model_row,
        },
        shared::{
            icons, select::build_select,
            virtual_models::VirtualModels,
        },
        state::{self, AppState, Screen},
    },
    services::{
        self,
        api_chat::{
            self, ApiConfig, CatalogModel, ConnectResult,
            SavedApiModel,
            image_generation::{
                self, ImageInput, ImageReturn,
            },
        },
        model_installer::{self, MODELS, Model, Progress},
    },
};
use dioxus::prelude::*;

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
                    account_label(
                        &model.url,
                        &model.account
                    )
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

pub(crate) fn account_label(
    url: &str,
    account: &str,
) -> String {
    let name = api_provider(url);
    if account.is_empty() {
        name
    } else {
        format!("{name} · {account}")
    }
}

pub(crate) fn api_provider(url: &str) -> String {
    if let Some((name, _, _)) =
        crate::app::settings::api_settings::PROVIDERS
            .iter()
            .find(|(_, _, endpoint)| {
                *endpoint == url.trim_end_matches('/')
            })
    {
        return (*name).into();
    }
    let host = reqwest::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned));
    match host.as_deref() {
        Some("generativelanguage.googleapis.com") => {
            "Google AI Studio".into()
        }
        Some("openrouter.ai") => "OpenRouter".into(),
        Some("api.onefast.ai") => "OneFast".into(),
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
    let state = use_context::<Signal<AppState>>();
    state::use_migrated_model_discovery();
    let mut query = use_signal(String::new);
    let mut filter = use_signal(|| Filter::All);
    let mut provider_filter = use_signal(String::new);
    let mut show_hidden = use_signal(|| false);
    let mut sorting = use_signal(|| "ready".to_owned());
    let mut expanded_folders = use_signal(
        std::collections::HashSet::<String>::new,
    );
    let mut statuses = use_signal(|| {
        MODELS
            .iter()
            .map(|spec| model_installer::progress(spec.id))
            .collect::<Vec<_>>()
    });
    let mut changing_api = use_signal(|| false);
    let model_revision = use_memo(move || {
        state.read().model_metadata_revision
    });
    let mut api = use_resource(move || {
        let _revision = model_revision();
        async move {
            let store = state::store(state)?;
            services::runtime::blocking(move || {
                Ok::<_, anyhow::Error>((
                    api_chat::providers(&store)?,
                    api_chat::catalog_models(&store, true)?,
                ))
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
    let active_provider = provider_filter();
    let include_hidden = show_hidden();
    let mut managed = Vec::new();
    let mut manual_state = std::collections::HashMap::new();
    let mut provider_options =
        vec![(String::new(), "Все провайдеры".into())];
    if let Some(Ok((providers, models))) = remote.as_ref() {
        provider_options.extend(providers.iter().map(
            |provider| {
                (
                    provider.id.clone(),
                    account_label(
                        &provider.url,
                        &provider.account,
                    ),
                )
            },
        ));
        let managed_ids = providers
            .iter()
            .filter(|provider| {
                provider.catalog == Some(true)
            })
            .map(|provider| provider.id.as_str())
            .collect::<std::collections::HashSet<_>>();
        for model in models.iter().filter(|model| {
            selected_filter != Filter::Local
                && (active_provider.is_empty()
                    || model.provider_id == active_provider)
                && (include_hidden || !model.hidden)
        }) {
            if managed_ids
                .contains(model.provider_id.as_str())
                || !model.manual
            {
                let search = format!(
                    "{} {} {}",
                    model.name,
                    model.saved.model,
                    account_label(
                        &model.saved.url,
                        &model.saved.account
                    )
                )
                .to_lowercase();
                if terms
                    .iter()
                    .all(|term| search.contains(term))
                {
                    managed.push(model.clone());
                }
            } else {
                manual_state.insert(
                    model.saved.id.clone(),
                    model.hidden,
                );
                entries
                    .push(Entry::Api(model.saved.clone()));
            }
        }
    }
    if !active_provider.is_empty()
        && selected_filter != Filter::Local
    {
        entries
            .retain(|entry| matches!(entry, Entry::Api(_)));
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
    let mut grouped = std::collections::BTreeMap::<
        String,
        (String, Vec<CatalogModel>),
    >::new();
    for model in managed {
        let label = account_label(
            &model.saved.url,
            &model.saved.account,
        );
        let key = format!(
            "{}\0{}",
            label.to_lowercase(),
            model.provider_id
        );
        grouped
            .entry(key)
            .or_insert_with(|| (label, Vec::new()))
            .1
            .push(model);
    }
    let managed_count: usize = grouped
        .values()
        .map(|(_, items)| items.len())
        .sum();
    let filtering_active =
        !terms.is_empty() || !active_provider.is_empty();
    let expanded_set = expanded_folders.read();
    let mut tree_rows = Vec::new();
    for (folder_key, (label, mut items)) in grouped {
        items.sort_by_cached_key(|model| {
            (
                model.name.to_lowercase(),
                model.saved.model.to_lowercase(),
            )
        });
        let folder_count = items.len();
        let has_selected =
            items.iter().any(|model| model.saved.selected);
        let expanded = filtering_active
            || expanded_set.contains(&folder_key);
        tree_rows.push(TreeRow::Folder {
            key: folder_key.clone(),
            label,
            count: folder_count,
            has_selected,
            expanded,
        });
        if expanded {
            for (idx, model) in
                items.into_iter().enumerate()
            {
                tree_rows.push(TreeRow::Model {
                    entry: model,
                    is_last: idx + 1 == folder_count,
                });
            }
        }
    }
    drop(expanded_set);
    let tree_len = tree_rows.len();
    let count = entries.len() + managed_count;
    let selected_model =
        EventHandler::new(move |id: String| {
            if *changing_api.peek()
                || state.peek().any_busy()
                || state.peek().live_active
            {
                return;
            }
            changing_api.set(true);
            spawn(async move {
                let result = async {
                    let store = state::store(state)?;
                    let db = store.clone();
                    services::runtime::blocking(
                        move || {
                            api_chat::select_saved_model(
                                &db, &id,
                            )
                        },
                    )
                    .await?;
                    state::refresh_active_model(
                        state, store,
                    )
                    .await
                }
                .await;
                changing_api.set(false);
                state::report(state, result);
            });
        });
    let hide_model = EventHandler::new(
        move |(id, hidden): (String, bool)| {
            if *changing_api.peek()
                || state.peek().any_busy()
                || state.peek().live_active
            {
                return;
            }
            changing_api.set(true);
            spawn(async move {
                let result = async {
                    let store = state::store(state)?;
                    let db = store.clone();
                    services::runtime::blocking(
                        move || {
                            api_chat::set_model_hidden(
                                &db, &id, hidden,
                            )
                        },
                    )
                    .await?;
                    state::refresh_active_model(
                        state, store,
                    )
                    .await
                }
                .await;
                changing_api.set(false);
                state::report(state, result);
            });
        },
    );
    let refresh_catalogs = move |_| {
        if *changing_api.peek()
            || state.peek().any_busy()
            || state.peek().live_active
        {
            return;
        }
        let selected = provider_filter.peek().clone();
        changing_api.set(true);
        spawn(async move {
            let result = async {
                let store = state::store(state)?;
                let read = store.clone();
                let failures = services::runtime::background(async move {
                    let db = read.clone();
                    let providers = services::runtime::blocking(move || api_chat::providers(&db)).await?;
                    let mut failures = Vec::new();
                    for provider in providers.into_iter().filter(|p| selected.is_empty() || p.id == selected) {
                        match api_chat::refresh_provider(read.clone(), provider.id).await {
                            Ok(ConnectResult::Connected { .. }) => {}
                            Ok(ConnectResult::Unsupported(reason)) => failures.push(format!("{} — {reason}", account_label(&provider.url,&provider.account))),
                            Err(error) => failures.push(format!("{} — {error:#}", account_label(&provider.url,&provider.account))),
                        }
                    }
                    Ok::<_, anyhow::Error>(failures)
                }).await?;
                state::refresh_active_model(state, store).await?;
                anyhow::ensure!(failures.is_empty(), "{}", failures.join("\n"));
                Ok(())
            }.await;
            changing_api.set(false);
            state::report(state, result);
        });
    };
    rsx! {
        style { {include_str!("catalog.css")} }
        div { class: "model-catalog model-library",
            div { class: "model-library-toolbar",
                div { class: "outlined-search model-library-search",
                    icons::build_icon { name: "search" }
                    input {
                        id: "model-search", "aria-label": tr("Поиск моделей"), placeholder: tr("Поиск моделей"),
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
                    id: "model-sort", label: tr("Сортировка моделей"), value: sorting.read().clone(),
                    options: vec![("ready".into(), tr("Готовые сначала").into()), ("name".into(), tr("По названию").into()), ("size".into(), tr("По размеру").into())],
                    onchange: move |value| sorting.set(value),
                }
            }
            div { class: "model-library-filters", role: "group", "aria-label": tr("Категории моделей"),
                for (choice, label) in [(Filter::All, "Все"), (Filter::Ready, "Готовые"), (Filter::Local, "Локальные"), (Filter::Api, "API")] {
                    button { class: "button model-filter", "aria-pressed": selected_filter == choice, onclick: move |_| filter.set(choice), {tr(label)} }
                }
            }
            div { class: "model-library-actions",
                super::import::build_model_import {}
                button { class: "button model-api-row", disabled: locked, onclick: move |_| state::navigate(state, Screen::Api),
                    CloudIcon {} {tr("Подключить API")}
                }
                if provider_options.len() > 1 && selected_filter != Filter::Local {
                    div { class:"model-provider-tools",
                        build_select {
                            id: "model-provider", label: tr("Провайдер модели"), value: active_provider.clone(),
                            options: provider_options,
                            onchange: move |value| provider_filter.set(value),
                        }
                        button { class: "button", disabled: locked, onclick: refresh_catalogs, title:tr("Обновить каталог"), "aria-label":tr("Обновить каталог"),
                            icons::build_icon { name: "refresh" }
                        }
                        button { class: "button model-filter", "aria-pressed": include_hidden,
                            title:tr("Показывать скрытые"), "aria-label":tr("Показывать скрытые"),
                            onclick: move |_| show_hidden.toggle(),
                            icons::build_icon { name: if include_hidden { "visibility" } else { "visibility_off" } }
                        }
                    }
                }
            }
            if matches!(remote.as_ref(), Some(Err(_))) {
                div { class: "model-library-empty", role: "status",
                    p { {tr("Не удалось загрузить сохранённые API-модели.")} }
                    button { class: "button", onclick: move |_| api.restart(), {tr("Повторить")} }
                }
            }
            div { class: "model-library-list", "aria-label": tr("Список моделей"),
                if count == 0 {
                    p { class: "model-library-empty", role: "status",
                        if remote.is_none() && selected_filter != Filter::Local { {tr("Загружаем каталог…")} }
                        else if !terms.is_empty() { {tr("Модели не найдены. Попробуйте другое название.")} }
                        else if selected_filter == Filter::Api { {tr("Нет сохранённых API-моделей.")} }
                        else { {tr("Здесь появятся готовые модели после импорта, загрузки или подключения API.")} }
                    }
                }
                if managed_count > 0 {
                    VirtualModels { key: "{q}:{active_provider}:{include_hidden}:{sort}:{selected_filter as usize}",
                        label: tr("Модели подключённых провайдеров"),
                        len: tree_len,
                        model_count: Some(managed_count),
                        row_px: 72,
                        height: 460,
                        row: move |index: usize| match &tree_rows[index] {
                            TreeRow::Folder { key, label, count, has_selected, expanded } => {
                                let toggle_key = key.clone();
                                rsx! {
                                    button {
                                        key: "folder-{key}",
                                        class: "model-folder-row",
                                        r#type: "button",
                                        "aria-expanded": *expanded,
                                        onclick: move |_| {
                                            let mut set = expanded_folders.write();
                                            if !set.remove(&toggle_key) {
                                                set.insert(toggle_key.clone());
                                            }
                                        },
                                        span { class: "model-folder-chevron",
                                            icons::build_icon { name: if *expanded { "expand_more" } else { "chevron_right" } }
                                        }
                                        span { class: "model-folder-icon",
                                            icons::build_icon { name: "folder_open" }
                                        }
                                        strong { class: "model-folder-title", title: "{label}", "{label}" }
                                        if *has_selected {
                                            span { class: "model-folder-active", {tr("Активна")} }
                                        }
                                        span { class: "model-folder-count", "{count}" }
                                    }
                                }
                            }
                            TreeRow::Model { entry, is_last } => rsx! {
                                div {
                                    class: if *is_last { "model-tree-leaf is-last" } else { "model-tree-leaf" },
                                    CatalogModelRow {
                                        key: "{entry.saved.id}", entry: entry.clone(), locked,
                                        on_select: selected_model, on_hide: hide_model,
                                    }
                                }
                            },
                        },
                    }
                }
                for entry in entries {
                    match entry {
                        Entry::Local { spec, progress, .. } => rsx! {
                            build_model_row { key: "local-{spec.id}", id: spec.id.to_string(), progress, selection_locked: locked }
                        },
                        Entry::Api(model) => rsx! {
                            SavedModelRow { key: "api-{model.id}", hidden: manual_state.get(&model.id).copied().unwrap_or(false),
                                model, locked, changing_api,
                                on_updated: move |_| api.restart(),
                                on_select: selected_model,
                                on_hide: hide_model,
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
                p { class: "notice", "Текстовые модели и модели генерации изображений (gpt-image, imagen, flux, dall-e и др.) подключаются в общем разделе «Подключение API» и определяются автоматически." }
                p { class: "notice", {tr("Загрузка моделей продолжается после закрытия окна.")} }
                button { class: "text-button", disabled: locked,
                    onclick: move |_| {
                        spawn(async move { state::report(state, services::runtime::blocking(services::litert::unload).await); });
                    },
                    {tr("Освободить память")}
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

#[derive(Clone)]
enum TreeRow {
    Folder {
        key: String,
        label: String,
        count: usize,
        has_selected: bool,
        expanded: bool,
    },
    Model {
        entry: CatalogModel,
        is_last: bool,
    },
}

#[component]
fn CatalogModelRow(
    entry: CatalogModel,
    locked: bool,
    on_select: EventHandler<String>,
    on_hide: EventHandler<(String, bool)>,
) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let model = entry.saved;
    let needs_trust = !model.http_private
        && api_chat::private_http_hint(&model.url);
    let selection_id = model.id.clone();
    let hidden = entry.hidden;
    rsx! {
        section { class: "model-card model-api-card model-managed-row", "data-model-kind": "api",
            div { class: "model-card-main",
                span { class: "model-icon tone-create", CloudIcon {} }
                span { class: "catalog-copy",
                    strong { title: "{entry.name}", "{entry.name}" }
                    small { title: "{model.model}",
                        if !model.account.is_empty() { "{model.account} · " }
                        "{model.model}"
                        if hidden { " · скрыта" }
                        else if needs_trust { " · требуется доверие к HTTP" }
                    }
                }
                div { class: "model-card-actions",
                    button { class: "button primary", disabled: locked || hidden || model.selected,
                        onclick: move |_| {
                            if needs_trust {
                                {
                                    let mut app = state.write();
                                    app.api_provider_target = None;
                                    app.api_connection_target = Some(entry.provider_id.clone());
                                }
                                state::navigate(state, Screen::Api);
                            } else {
                                on_select.call(selection_id.clone());
                            }
                        },
                        if model.selected { {tr("Выбрана")} } else if needs_trust { {tr("Настроить")} } else { {tr("Выбрать")} }
                    }
                    button { class: "plain-icon model-remove-api", disabled: locked,
                        title: if hidden { tr("Показать модель") } else { tr("Скрыть модель") },
                        "aria-label": if hidden { tr("Показать модель") } else { tr("Скрыть модель") },
                        onclick: move |_| on_hide.call((model.id.clone(), !hidden)),
                        icons::build_icon { name: if hidden { "visibility" } else { "visibility_off" } }
                    }
                }
            }
        }
    }
}

#[component]
fn SavedModelRow(
    model: SavedApiModel,
    hidden: bool,
    locked: bool,
    mut changing_api: Signal<bool>,
    on_updated: EventHandler<()>,
    on_select: EventHandler<String>,
    on_hide: EventHandler<(String, bool)>,
    on_remove: EventHandler<String>,
) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut edit = use_signal(|| None::<ApiConfig>);
    let mut error = use_signal(String::new);
    let mut deleting = use_signal(|| false);
    let id = model.id.clone();
    let edit_id = id.clone();
    let hide_id = id.clone();
    let provider =
        account_label(&model.url, &model.account);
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
                    if needs_trust { small { {tr("Требуется доверие к HTTP")} } }
                    small { "{input}" }
                    small { "{output}" }
                }
                div { class: "model-card-actions",
                    button { class: "button primary", disabled: locked || hidden || (model.selected && !needs_trust),
                        onclick: {
                            let config = editable.clone();
                            move |_| {
                                if needs_trust { open_edit(config.clone()); }
                                else { on_select.call(id.clone()); }
                            }
                        },
                        if needs_trust { "Настроить доверие" } else if model.selected { {tr("Выбрана")} } else { {tr("Выбрать")} }
                    }
                    button {
                        class: "plain-icon model-remove-api", disabled: locked,
                        title: if hidden { tr("Показать модель") } else { tr("Скрыть модель") },
                        "aria-label": if hidden { tr("Показать модель") } else { tr("Скрыть модель") },
                        onclick: move |_| on_hide.call((hide_id.clone(), !hidden)),
                        icons::build_icon { name: if hidden { "visibility" } else { "visibility_off" } }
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
                            {tr("Доверять HTTP в частной сети")}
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
                        button { class: "button", r#type: "button", disabled: locked, onclick: move |_| edit.set(None), {tr("Отмена")} }
                    }
                }
            }
            if *deleting.read() {
                div { class: "model-library-confirm", role: "alert",
                    p { "Удалить API-подключение и его сохранённый ключ? Чаты сохранятся." }
                    div { class: "row",
                        button { class: "button", onclick: move |_| deleting.set(false), {tr("Отмена")} }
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
