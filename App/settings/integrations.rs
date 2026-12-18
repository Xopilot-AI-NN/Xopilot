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
    ) -> Result<Option<(f64, Option<f64>)>> {
        match self {
            Self::OneFast => Ok(onefast::balance(store)
                .await?
                .map(|balance| {
                    (
                        balance.available_usd,
                        balance.frozen_usd,
                    )
                })),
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
                Some(Ok(Some((available, frozen)))) => rsx! {
                    p { class: "integration-balance",
                        small { "Доступно по ключу" }
                        strong { "{available:.2} USD" }
                        if let Some(frozen) = frozen.filter(|amount| *amount > 0.0) {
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
