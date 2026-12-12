// Единый выбор режима: обычный чат или адаптивный агент с контролем разрешений.
use crate::{
    app::{
        shared::{icons, popover},
        state::{self, AppState},
    },
    services::{self, agent::Settings, agent_modes::Depth},
};
use dioxus::prelude::*;

/// Сохраняю настройки выбранного чата, текущая задача сохраняет прежние разрешения.
async fn save(
    mut state: Signal<AppState>,
    settings: Settings,
) -> anyhow::Result<()> {
    let store = state::store(state)?;
    let chat = state
        .read()
        .active
        .ok_or_else(|| anyhow::anyhow!("Чат не выбран"))?;
    let saved = settings.clone();
    let target = store.clone();
    services::runtime::blocking(move || {
        services::agent::save_settings(
            &target, chat, &saved,
        )
    })
    .await?;
    let mut value = state.write();
    if value.active != Some(chat)
        || !value.store.as_ref().is_some_and(|active| {
            active.same_database(&store)
        })
    {
        return Ok(());
    }
    value.agent = settings;
    if value.busy {
        value.notice = Some(
            "Режим изменён для следующей задачи".into(),
        );
    }
    Ok(())
}

/// Изменение настроек выполняется одним обработчиком для всех кнопок.
fn apply(state: Signal<AppState>, settings: Settings) {
    spawn(async move {
        let result = save(state, settings).await;
        state::report(state, result);
    });
}

fn select_mode(
    state: Signal<AppState>,
    mut open: Signal<bool>,
    enabled: bool,
) {
    let selected = Settings {
        enabled,
        ..state.read().agent.clone()
    };
    open.set(false);
    apply(state, selected);
}

#[component]
pub fn build_agent_controls() -> Element {
    let state = use_context::<Signal<AppState>>();
    let mut open = use_signal(|| false);
    let settings = state.read().agent.clone();
    let label = if !settings.enabled {
        "Чат"
    } else if settings.automatic {
        "Агент · авто"
    } else {
        "Агент"
    };
    rsx! {
        button {
            id: "agent-mode-trigger",
            class: "confirmation-button",
            title: "Режим агента",
            "aria-label": "Режим агента",
            "aria-expanded": *open.read(),
            onclick: move |_| {
                let next = !*open.peek();
                open.set(next);
            },
            icons::build_icon { name: "fact_check_outlined" }
            span { class: "agent-mode-label", "{label}" }
        }
        if *open.read() {
            popover::build_popover {
                id: "agent-mode-menu",
                anchor: "agent-mode-trigger",
                onclose: move |_| open.set(false),
                div { class: "agent-mode-options",
                    div {
                        class: "agent-mode-group",
                        role: "group",
                        "aria-label": "Режим работы",
                        span { class: "chat-menu-heading", "Режим работы" }
                        for &(option_label, description, enabled) in &[
                            (
                                "Обычный чат",
                                "Ответы без инструментов и команды агентов",
                                false,
                            ),
                            (
                                "Адаптивный агент",
                                "Координатор сам решает, нужны ли инструменты и специалисты",
                                true,
                            ),
                        ] {
                            button {
                                class: "popup-item agent-mode-option",
                                "aria-pressed": settings.enabled == enabled,
                                onclick: move |_| select_mode(state, open, enabled),
                                span { class: "agent-mode-copy",
                                    span { "{option_label}" }
                                    small { "{description}" }
                                }
                                if settings.enabled == enabled {
                                    icons::build_icon { name: "check" }
                                }
                            }
                        }
                    }
                    if settings.enabled {
                        div { class: "agent-mode-permissions",
                            button { class: "popup-item", role: "switch", "aria-checked": settings.automatic,
                                "aria-label": "Автоматический режим разрешений",
                                onclick: move |_| {
                                    let mut selected = state.peek().agent.clone();
                                    selected.automatic = !selected.automatic;
                                    apply(state, selected);
                                },
                                if settings.automatic { "Автоматическое выполнение: вкл" } else { "Автоматическое выполнение: выкл" }
                            }
                            small { "Отдельные действия, например запуск кода и сохранение памяти, всё равно требуют подтверждения." }
                        }
                    }
                }
            }
        }
    }
}

const VERIFICATION_LEVELS: [(Depth, &str); 4] = [
    (Depth::Light, "1 проход"),
    (Depth::Medium, "2 прохода"),
    (Depth::High, "3 прохода"),
    (Depth::Maximum, "4 прохода"),
];

#[component]
pub(super) fn VerificationControls() -> Element {
    let state = use_context::<Signal<AppState>>();
    let mut open = use_signal(|| false);
    let (chat, enabled, verification) = {
        let value = state.read();
        (
            value.active,
            value.agent.enabled,
            value.agent.verification,
        )
    };
    use_effect(use_reactive((&chat,), move |_| {
        open.set(false)
    }));
    let default_label = if enabled {
        "Автоматически"
    } else {
        "Без проверок"
    };
    let level = VERIFICATION_LEVELS.iter().find_map(
        |&(depth, label)| {
            (verification == Some(depth)).then_some(label)
        },
    );
    let title = level.unwrap_or(default_label);
    let mut select = move |verification| {
        let mut settings = state.peek().agent.clone();
        settings.verification = verification;
        open.set(false);
        apply(state, settings);
    };
    rsx! {
        button {
            id: "verification-trigger",
            class: "confirmation-button verification-control",
            title: "Проверки ответа: {title}",
            "aria-label": "Проверки ответа",
            "aria-description": title,
            "aria-expanded": *open.read(),
            "aria-controls": open.read().then_some("verification-menu"),
            "data-manual": verification.is_some(),
            disabled: chat.is_none(),
            onclick: move |_| {
                let next = !*open.peek();
                open.set(next);
            },
            icons::build_icon { name: "fact_check_outlined" }
            span { class: "verification-label", {level.unwrap_or("Проверки")} }
        }
        if *open.read() && chat.is_some() {
            popover::build_popover {
                id: "verification-menu",
                anchor: "verification-trigger",
                onclose: move |_| open.set(false),
                button {
                    class: "popup-item agent-mode-option",
                    "aria-pressed": verification.is_none(),
                    onclick: move |_| select(None),
                    "{default_label}"
                    if verification.is_none() { icons::build_icon { name: "check" } }
                }
                for (depth, label) in VERIFICATION_LEVELS {
                    button {
                        class: "popup-item agent-mode-option",
                        "aria-pressed": verification == Some(depth),
                        onclick: move |_| select(Some(depth)),
                        "{label}"
                        if verification == Some(depth) { icons::build_icon { name: "check" } }
                    }
                }
                p { class: "notice popover-description", "Дополнительные запросы перед ответом, которые не меняют глубину мышления модели. Публичные сводки приходят отдельно от провайдера." }
            }
        }
    }
}
