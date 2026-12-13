// Единый выбор режима: обычный чат или адаптивный агент с контролем разрешений и проверок.
use crate::{
    app::{
        shared::{icons, popover},
        state::{self, AppState},
    },
    services::{self, agent::Settings, agent_modes::Depth},
};
use dioxus::prelude::*;

const VERIFICATION_LEVELS: [(Depth, &str); 4] = [
    (Depth::Light, "1 проход"),
    (Depth::Medium, "2 прохода"),
    (Depth::High, "3 прохода"),
    (Depth::Maximum, "4 прохода"),
];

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
fn apply(mut state: Signal<AppState>, settings: Settings) {
    if state.peek().saving_agent_preferences {
        return;
    }
    state.write().saving_agent_preferences = true;
    spawn(async move {
        let result = save(state, settings).await;
        state.write().saving_agent_preferences = false;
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
    let app = state.read();
    let settings = app.agent.clone();
    let saving = app.saving_agent_preferences;
    let verification_default = if settings.enabled {
        "Автоматически"
    } else {
        "Без проверок"
    };
    let verification_label = VERIFICATION_LEVELS
        .iter()
        .find_map(|&(depth, text)| {
            (settings.verification == Some(depth))
                .then_some(text)
        });
    let label = if !settings.enabled {
        "Чат"
    } else if settings.automatic {
        "Агентность · авто"
    } else {
        "Агентность"
    };
    let mut select_verification = move |verification| {
        let mut next = state.peek().agent.clone();
        next.verification = verification;
        open.set(false);
        apply(state, next);
    };
    rsx! {
        button {
            id: "agent-mode-trigger",
            class: "confirmation-button verification-control",
            title: "Агентность и проверки: {verification_label.unwrap_or(verification_default)}",
            "aria-label": "Агентность",
            "aria-expanded": *open.read(),
            "data-manual": settings.verification.is_some(),
            disabled: saving,
            onclick: move |_| {
                let next = !*open.peek();
                open.set(next);
            },
            icons::build_icon { name: "fact_check_outlined" }
            span { class: "agent-mode-label", "{label}" }
            if let Some(level) = verification_label {
                span { class: "agent-mode-badge", "{level}" }
            }
            icons::build_icon { name: "expand_more" }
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
                    div {
                        class: "agent-mode-group",
                        role: "group",
                        "aria-label": "Проверки ответа",
                        span { class: "chat-menu-heading", "Проверки ответа" }
                        button {
                            class: "popup-item agent-mode-option",
                            "aria-pressed": settings.verification.is_none(),
                            onclick: move |_| select_verification(None),
                            "{verification_default}"
                            if settings.verification.is_none() {
                                icons::build_icon { name: "check" }
                            }
                        }
                        for (depth, text) in VERIFICATION_LEVELS {
                            button {
                                class: "popup-item agent-mode-option",
                                "aria-pressed": settings.verification == Some(depth),
                                onclick: move |_| select_verification(Some(depth)),
                                "{text}"
                                if settings.verification == Some(depth) {
                                    icons::build_icon { name: "check" }
                                }
                            }
                        }
                        p { class: "notice popover-description", "Дополнительные проходы перед ответом: уточняют план и что нужно проверить." }
                    }
                }
            }
        }
    }
}

#[component]
pub(super) fn ReasoningControls() -> Element {
    use services::api_chat::{self, reasoning::Effort};

    let state = use_context::<Signal<AppState>>();
    let mut open = use_signal(|| false);
    let model_key = use_memo(move || {
        let value = state.read();
        (
            value.session_revision,
            value.model_metadata_revision,
            value.model.clone(),
            value.model_local,
        )
    });
    let capability = use_resource(move || {
        let key = model_key();
        let store = state.peek().store.clone();
        async move {
            let control = if !key.2.is_empty()
                && !key.3
                && let Some(store) = store
            {
                let expected = key.2.clone();
                services::runtime::blocking(move || {
                    let config =
                        api_chat::selected_configuration(
                            &store,
                        )?;
                    Ok((config.model == expected)
                        .then(|| {
                            api_chat::reasoning_control(
                                &config,
                            )
                        })
                        .flatten())
                })
                .await
                .ok()
                .flatten()
            } else {
                None
            };
            (key, control)
        }
    });
    let app = state.read();
    let chat = app.active;
    let saving = app.saving_agent_preferences;
    let key = model_key();
    let support = capability.read();
    let current = support
        .as_ref()
        .filter(|(result, _)| *result == key);
    let levels = current
        .and_then(|(_, control)| *control)
        .map_or(&[] as &[Effort], |control| {
            control.levels()
        });
    let selected = app
        .agent
        .reasoning_effort
        .filter(|effort| levels.contains(effort));
    let title = if current.is_none() {
        "Уточняем поддержку"
    } else if levels.is_empty() {
        "Ручной режим недоступен"
    } else {
        selected
            .map_or("По умолчанию модели", Effort::label)
    };
    use_effect(use_reactive((&chat, &key), move |_| {
        open.set(false)
    }));
    let mut select = move |effort| {
        let mut settings = state.peek().agent.clone();
        settings.reasoning_effort = effort;
        open.set(false);
        apply(state, settings);
    };
    rsx! {
        button {
            id: "reasoning-trigger",
            class: "confirmation-button verification-control",
            title: "Мышление: {title}",
            "aria-label": "Мышление",
            "aria-description": title,
            "aria-expanded": *open.read(),
            "aria-controls": open.read().then_some("reasoning-menu"),
            "data-manual": selected.is_some(),
            disabled: chat.is_none() || saving,
            onclick: move |_| open.toggle(),
            icons::build_icon { name: "psychology_outlined" }
            span { class: "verification-label", {selected.map_or("Мышление", Effort::label)} }
        }
        if *open.read() && chat.is_some() {
            popover::build_popover {
                id: "reasoning-menu",
                anchor: "reasoning-trigger",
                onclose: move |_| open.set(false),
                span { class: "chat-menu-heading", "Мышление модели" }
                if levels.is_empty() {
                    p { class: "notice popover-description",
                        if current.is_none() {
                            "Проверяем возможности выбранной модели…"
                        } else {
                            "Для этой модели и подключения ручной режим недоступен. Используется настройка провайдера."
                        }
                    }
                } else {
                    button {
                        class: "popup-item agent-mode-option",
                        "aria-pressed": selected.is_none(),
                        onclick: move |_| select(None),
                        "По умолчанию модели"
                        if selected.is_none() { icons::build_icon { name: "check" } }
                    }
                    for &effort in levels {
                        button {
                            class: "popup-item agent-mode-option",
                            "aria-pressed": selected == Some(effort),
                            onclick: move |_| select(Some(effort)),
                            {effort.label()}
                            if selected == Some(effort) { icons::build_icon { name: "check" } }
                        }
                    }
                    p { class: "notice popover-description", "Уровень передаётся провайдеру в основном ответе и шагах агента. Он не меняет число проверок и может влиять на время и расход токенов." }
                }
            }
        }
    }
}
