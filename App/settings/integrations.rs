use crate::app::i18n::tr;
use crate::{
    app::{
        shared::icons,
        state::{self, AppState, Screen},
    },
    services::{self, api_chat::onefast, db::Store},
};
use anyhow::Result;
use dioxus::prelude::*;

use crate::services::onefast_mcp as mcp;
const OFFERS_KEY: &str = "integration_offers_hidden_v1";

#[derive(Clone, Copy, PartialEq)]
enum IntegrationId {
    OneFast,
}

impl IntegrationId {
    fn models(
        self,
        store: &Store,
    ) -> Result<Option<Vec<String>>> {
        match self {
            Self::OneFast => {
                Ok(onefast::connection(store)?
                    .map(|connection| connection.models))
            }
        }
    }

    async fn refresh(
        self,
        store: Store,
    ) -> Result<Option<Vec<String>>> {
        match self {
            Self::OneFast => onefast::refresh(store).await,
        }
    }

    async fn balance(
        self,
        store: Store,
    ) -> Result<Option<onefast::Balance>> {
        match self {
            Self::OneFast => onefast::balance(store).await,
        }
    }

    fn disconnect(self, store: &Store) -> Result<()> {
        match self {
            Self::OneFast => onefast::disconnect(store),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Integration {
    id: IntegrationId,
    name: &'static str,
    endpoint: &'static str,
    summary: &'static str,
    families: &'static [&'static str],
    benefits: &'static [&'static str],
    register: &'static str,
    console: &'static str,
    prices: &'static str,
}

const INTEGRATIONS: &[Integration] = &[Integration {
    id: IntegrationId::OneFast,
    name: "OneFast",
    endpoint: onefast::ENDPOINT,
    summary: "Подключите облачные модели OneFast одним API-ключом.",
    families: &[
        "GPT", "Claude", "Gemini", "DeepSeek", "Qwen",
    ],
    benefits: &[
        "Чаты, агент и специалисты",
        "Загрузка моделей по вашему ключу",
    ],
    register: onefast::REGISTER,
    console: onefast::CONSOLE,
    prices: onefast::PRICES,
}];

#[component]
pub(super) fn Integrations() -> Element {
    let app = use_context::<Signal<AppState>>();
    let mut hidden = use_resource(move || async move {
        let store = state::store(app)?;
        services::runtime::blocking(move || {
            store.read::<bool>(OFFERS_KEY)
        })
        .await
    });
    let hide_offers = hidden
        .read()
        .as_ref()
        .and_then(|value| value.as_ref().ok())
        .copied();
    rsx! {
        style { {include_str!("integrations.css")} }
        div { class: "integrations-list",
            if let Some(hide) = hide_offers {
                WebTools {}
                for partner in INTEGRATIONS.iter().copied() {
                    PartnerCard { key: "{partner.name}", partner, hide_offer: hide }
                }
                button {
                    class: "settings-navigation-row preference-switch-row integration-offers",
                    r#type: "button", role: "switch",
                    "aria-label": "Показывать предложения интеграций",
                    "aria-checked": (!hide).to_string(),
                    onclick: move |_| {
                        let result = state::store(app).and_then(|store| store.write(OFFERS_KEY, &!hide));
                        if result.is_ok() { hidden.restart(); }
                        state::report(app, result);
                    },
                    span { class: "settings-row-copy", strong { "Показывать предложения интеграций" } }
                    span { class: "preference-switch-track", "aria-hidden": "true" }
                }
            } else if hidden.finished() {
                p { class: "notice", role: "alert", "Не удалось открыть настройки интеграций." }
                button { class: "button", onclick: move |_| hidden.restart(), {tr("Повторить")} }
            } else {
                p { class: "notice", role: "status", "Загружаем интеграции…" }
            }
        }
    }
}

#[component]
fn PartnerCard(
    partner: Integration,
    hide_offer: bool,
) -> Element {
    let mut app = use_context::<Signal<AppState>>();
    let mut connection = use_resource(move || async move {
        let store = state::store(app)?;
        services::runtime::blocking(move || {
            partner.id.models(&store)
        })
        .await
    });
    let mut configure = move || {
        {
            let mut state = app.write();
            state.api_provider_target =
                Some(partner.endpoint);
            state.api_connection_target = None;
        }
        state::navigate(app, Screen::Api);
    };
    match connection.read().as_ref() {
        Some(Ok(Some(models))) => rsx! {
            ConnectedPartner {
                partner, models: models.clone(),
                on_configure: move |_| configure(),
                on_change: move |_| connection.restart(),
            }
        },
        Some(Ok(None)) if hide_offer => rsx! {
            section { class: "integration-card integration-compact",
                div {
                    h2 { "{partner.name}" }
                    small { "Не подключён" }
                }
                button { class: "button", onclick: move |_| configure(), "Настроить" }
            }
        },
        Some(Ok(None)) => rsx! {
            section { class: "integration-card integration-offer", "aria-label": "{partner.name}",
                div { class: "integration-heading",
                    div { class: "settings-panel-icon integration-icon", icons::build_icon { name: "hub_outlined" } }
                    h2 { "Xopilot × {partner.name}" }
                }
                p { "{partner.summary}" }
                ul { class: "integration-families", "aria-label": "Семейства в каталоге",
                    for family in partner.families {
                        li { "{family}" }
                    }
                }
                ul { class: "integration-benefits",
                    for benefit in partner.benefits {
                        li {
                            icons::build_icon { name: "check" }
                            "{benefit}"
                        }
                    }
                }
                div { class: "integration-actions",
                    button { class: "button primary", onclick: move |_| configure(), "Подключить {partner.name}" }
                    button { class: "button", onclick: move |_| state::report(app, services::platform_links::open(partner.register)),
                        "Создать аккаунт"
                        icons::build_icon { name: "open_in_new" }
                    }
                }
            }
        },
        Some(Err(_)) => rsx! {
            section { class: "integration-card integration-compact",
                p { role: "alert", "Не удалось открыть подключение {partner.name}" }
                button { class: "button", onclick: move |_| connection.restart(), {tr("Повторить")} }
            }
        },
        None => {
            rsx! { p { class: "notice", role: "status", "Загружаем интеграции…" } }
        }
    }
}

#[component]
fn ConnectedPartner(
    partner: Integration,
    models: Vec<String>,
    on_configure: EventHandler<()>,
    on_change: EventHandler<()>,
) -> Element {
    let mut app = use_context::<Signal<AppState>>();
    let mut refreshing = use_signal(|| false);
    let mut confirm = use_signal(|| false);
    let mut balance = use_resource(move || async move {
        let store = state::store(app)?;
        services::runtime::background(
            partner.id.balance(store),
        )
        .await
    });
    let locked = refreshing()
        || app.read().any_busy()
        || app.read().live_active;
    rsx! {
        section { class: "integration-card integration-connected", "aria-label": "{partner.name}",
            div { class: "integration-heading",
                div { class: "settings-panel-icon integration-icon", icons::build_icon { name: "hub_outlined" } }
                h2 { "{partner.name}" }
                span { class: "integration-status", role: "status", "Подключён" }
            }
            match balance.read().as_ref() {
                Some(Ok(Some(info))) => rsx! {
                    p { class: "integration-balance",
                        small { if info.account_wide {"Доступно на аккаунте"}else{"Доступно по ключу"} }
                        strong { "{info.available_usd:.4} USD" }
                        if let Some(used)=info.used_usd { small {"Использовано по данным OneFast · {used:.4} USD"} }
                        if let Some(frozen) = info.frozen_usd.filter(|amount| *amount > 0.0) {
                            small { "Зарезервировано {frozen:.2} USD" }
                        }
                    }
                },
                Some(_) => rsx! { small { class: "notice", "Баланс сейчас недоступен" } },
                None => rsx! { small { class: "notice", "Запрашиваем баланс…" } },
            }
            if models.is_empty() {
                p { class: "notice", "Обновите список доступных моделей." }
            } else {
                details { class: "themed-disclosure integration-models",
                    summary { "Доступные модели · {models.len()}" }
                    ul { for model in models { li { key: "{model}", "{model}" } } }
                }
            }
            div { class: "integration-actions",
                button { class: "button primary", disabled: locked, onclick: move |_| on_configure.call(()), "Настройки подключения" }
                button { class: "button", disabled: refreshing(), onclick: move |_| {
                    if refreshing() { return; }
                    refreshing.set(true);
                    spawn(async move {
                        let result = async {
                            let store = state::store(app)?;
                            services::runtime::background(partner.id.refresh(store)).await?;
                            Ok(())
                        }.await;
                        if result.is_ok() {
                            on_change.call(());
                            balance.restart();
                        }
                        refreshing.set(false);
                        state::report(app, result);
                    });
                }, if refreshing() { "Обновляем…" } else { "Обновить" } }
                button { class: "button", onclick: move |_| state::report(app, services::platform_links::open(partner.console)),
                    "Личный кабинет"
                    icons::build_icon { name: "open_in_new" }
                }
                button { class: "button", onclick: move |_| state::report(app, services::platform_links::open(partner.prices)),
                    "Цены моделей"
                    icons::build_icon { name: "open_in_new" }
                }
                if !confirm() {
                    button { class: "button", disabled: locked, onclick: move |_| confirm.set(true), "Отключить" }
                }
            }
            if confirm() {
                div { class: "integration-confirm",
                    p { "Ключ {partner.name} будет удалён. Модели станут недоступны, история чатов сохранится." }
                    div { class: "integration-actions",
                        button { class: "button", onclick: move |_| confirm.set(false), {tr("Отмена")} }
                        button { class: "button danger", disabled: locked,
                            onclick: move |_| {
                                if app.peek().any_busy() || app.peek().live_active { return; }
                                let result = state::store(app).and_then(|store| {
                                    partner.id.disconnect(&store)?;
                                    let (model, local) = services::generation::label(&store)?;
                                    let mut app = app.write();
                                    app.model = model;
                                    app.model_local = local;
                                    app.model_connection_changed();
                                    Ok(())
                                });
                                if result.is_ok() { on_change.call(()); }
                                state::report(app, result);
                            },
                            "Отключить {partner.name}"
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn WebTools() -> Element {
    let app = use_context::<Signal<AppState>>();
    let mut draft = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let mut balance = use_signal(String::new);
    let mut confirm = use_signal(|| false);
    let mut data = use_resource(move || async move {
        let store = state::store(app)?;
        services::runtime::blocking(move || {
            mcp::settings(&store)
        })
        .await
    });
    let Some(view) = data
        .read()
        .as_ref()
        .and_then(|v| v.as_ref().ok())
        .cloned()
    else {
        return rsx! {if data.finished(){button{class:"button",onclick:move |_|data.restart(),"Повторить загрузку настроек сети"}}};
    };
    let connected = !view.id.is_empty();
    let searchable = view
        .tools
        .get("web_search")
        .is_some_and(|t| t.enabled);
    let locked = busy()
        || app.read().any_busy()
        || app.read().live_active;
    let mut edit = move |change: Change| {
        let result = state::store(app).and_then(|store| {
            let read = data.read();
            let id = read
                .as_ref()
                .and_then(|v| v.as_ref().ok())
                .map(|v| v.id.as_str())
                .ok_or_else(|| {
                    anyhow::anyhow!("Обновите настройки")
                })?;
            if matches!(change, Change::Disconnect) {
                return mcp::disconnect(&store, id);
            }
            mcp::update(&store, id, |v| match change {
                Change::Provider(flag) => v.onefast = flag,
                Change::AutoWeb(flag) => {
                    v.confirm_web = !flag
                }
                Change::AutoMcp(flag) => v.auto_mcp = flag,
                Change::Toggle(name) => {
                    if let Some(t) = v.tools.get_mut(&name)
                    {
                        t.enabled = !t.enabled;
                    }
                }
                Change::Limit(name, n) => {
                    if let Some(t) = v.tools.get_mut(&name)
                    {
                        t.limit = n;
                    }
                }
                Change::Disconnect => {}
            })
        });
        if result.is_ok() {
            data.restart();
        }
        state::report(app, result);
    };
    rsx! {
        section {class:"integration-card web-tools",
            h2 {"Веб-поиск и инструменты"}
            label {class:"web-provider", "Поисковый сервис"
                select {disabled:locked, value:if view.onefast{"onefast"}else{"duck"},
                    onchange:move |e|edit(Change::Provider(e.value()=="onefast")),
                    option {value:"duck","DuckDuckGo"}
                    option {value:"onefast",disabled:!searchable,"OneFast MCP"}
                }
            }
            label {class:"web-choice",
                input {r#type:"checkbox",checked:!view.confirm_web,disabled:locked,onchange:move|e|edit(Change::AutoWeb(e.checked()))}
                "Автоматический веб-поиск и чтение сайтов"
            }
            if !searchable {small {"Для поиска через OneFast подключите MCP и включите web_search."}}
        }
        section {class:"integration-card web-tools",
            h2 {"OneFast MCP"}
            if !connected {
                small {"Отдельное подключение для поиска и сбора открытых данных. Работает с локальными и облачными моделями. Вызовы могут быть платными."}
                input {r#type:"password", autocomplete:"off", maxlength:"512", placeholder:"API-ключ OneFast", "aria-label":"Ключ OneFast MCP", value:"{draft}", disabled:locked,oninput:move|e|draft.set(e.value())}
                button {class:"button primary",disabled:locked||draft.read().trim().is_empty(),onclick:move |_|{
                    if busy(){return;}
                    let key=draft.take();
                    busy.set(true);
                    spawn(async move{
                        let res=async{
                            let store=state::store(app)?;
                            services::runtime::background(mcp::connect(store,key)).await
                        }.await;
                        busy.set(false);
                        state::report(app,res);
                        data.restart();
                    });
                },if busy(){"Получаю каталог…"}else{"Подключить MCP"}}
            }else{
                small {role:"status", if view.failed {"Последний вызов завершился ошибкой"}else{"Подключено · инструментов {view.tools.len()}"}}
                label {class:"web-choice",
                    input {r#type:"checkbox",checked:view.auto_mcp,disabled:locked,onchange:move|e|edit(Change::AutoMcp(e.checked()))}
                    "Разрешить агентам платные вызовы MCP без запроса в автоматическом режиме"
                }
                details {
                    summary {"Инструменты и статистика"}
                    small {"Число результатов за вызов можно ограничить, если инструмент поддерживает лимит. Счётчики ведутся на этом устройстве."}
                    for (name,tool) in view.tools {
                        div {class:"web-tool",key:"{name}",
                            label {class:"web-choice",
                                input {r#type:"checkbox",checked:tool.enabled,disabled:locked,
                                    onchange:{let name=name.clone();move |_|edit(Change::Toggle(name.clone()))}}
                                "{name}"
                            }
                            small {"Вызовы · {tool.calls}   Ошибки · {tool.errors}"}
                            if tool.count_field().is_some(){
                                label {class:"web-provider","Результатов"
                                    select {disabled:locked||!tool.enabled,value:"{tool.limit}", onchange:{let name=name.clone();move|e:FormEvent|if let Ok(n)=e.value().parse(){edit(Change::Limit(name.clone(),n))}},
                                        for n in [1,3,5,10] {option {value:"{n}","{n}"}}
                                    }
                                }
                            }
                        }
                    }
                }
                if !balance.read().is_empty(){small {role:"status","{balance}"}}
                div {class:"integration-actions",
                    button {class:"button",disabled:locked,onclick:move |_|{
                        busy.set(true);balance.set(String::new());
                        spawn(async move{
                            let result=async{
                                let store=state::store(app)?;
                                let amount=services::runtime::background(mcp::balance(store)).await?;
                                balance.set(amount.map(|v|format!("Доступно · {:.4} USD{}",v.available_usd,v.used_usd.map(|used|format!(" · использовано по данным OneFast {used:.4} USD")).unwrap_or_default())).unwrap_or_else(||"Баланс не передан".into()));
                                Ok(())
                            }.await;
                            busy.set(false);state::report(app,result);data.restart();
                        });
                    },"Проверить баланс"}
                    button {class:"button",disabled:locked,onclick:move |_|{
                        if confirm(){edit(Change::Disconnect);balance.set(String::new());confirm.set(false);}else{confirm.set(true);}
                    },if confirm(){"Удалить привязку и статистику"}else{"Отключить MCP"}}
                    if confirm(){button{class:"button",onclick:move |_|confirm.set(false),"Отмена"}}
                }
            }
            div {class:"integration-actions",
                button {class:"button",onclick:move |_|state::report(app,services::platform_links::open("https://platform.onefast.ai/console/token")),"Ключи OneFast ↗"}
                button {class:"button",onclick:move |_|state::report(app,services::platform_links::open("https://platform.onefast.ai/console/personal?tab=api")),"Console API ↗"}
            }
        }
    }
}
enum Change {
    Provider(bool),
    AutoWeb(bool),
    AutoMcp(bool),
    Toggle(String),
    Limit(String, u8),
    Disconnect,
}
