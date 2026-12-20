// Единый выбор режима: обычный чат или адаптивный агент с трёхуровневыми разрешениями.
use crate::app::i18n::tr;
use crate::{
    app::{
        shared::{icons, popover},
        state::{self, AppState},
    },
    services::{
        self,
        agent::{ApprovalMode, Settings},
    },
};
use dioxus::prelude::*;

/// Сохраняет настройки выбранного чата; смена режима не одобряет уже ожидающие подтверждения.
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
    // Сохраняем выбранный ранее режим разрешений при временном переходе в обычный чат.
    let selected = Settings {
        enabled,
        ..state.read().agent.clone()
    };
    open.set(false);
    apply(state, selected);
}

fn select_approval(
    state: Signal<AppState>,
    mut open: Signal<bool>,
    approval_mode: ApprovalMode,
) {
    let selected = Settings {
        approval_mode,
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
    let mode = settings.effective_approval_mode();
    let label = if !settings.enabled {
        tr("Чат")
    } else {
        match mode {
            ApprovalMode::Manual => tr("Агент · ручной"),
            ApprovalMode::Safe => tr("Агент · безопасный"),
            ApprovalMode::Autonomous => tr("Агент · авто"),
        }
    };
    let title = if !settings.enabled {
        tr("Режим работы: Обычный чат").to_owned()
    } else {
        format!(
            "Режим работы: Адаптивный агент ({})",
            mode.label()
        )
    };
    rsx! {
        button {
            id: "agent-mode-trigger",
            class: "confirmation-button verification-control",
            title: "{title}",
            "aria-label": tr("Агентность"),
            "aria-expanded": *open.read(),
            "data-manual": settings.enabled,
            disabled: saving,
            onclick: move |_| {
                let next = !*open.peek();
                open.set(next);
            },
            icons::build_icon { name: "fact_check_outlined" }
            span { class: "agent-mode-label", "{label}" }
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
                        "aria-label": tr("Режим работы"),
                        span { class: "chat-menu-heading", {tr("Режим работы")} }
                        for &(option_label, description, enabled) in &[
                            (
                                "Обычный чат",
                                "Модель сама использует инструменты и редактирует Canvas",
                                false,
                            ),
                            (
                                "Адаптивный агент",
                                "Координатор сам подбирает инструменты, специалистов и проверки",
                                true,
                            ),
                        ] {
                            button {
                                class: "popup-item agent-mode-option",
                                "aria-pressed": settings.enabled == enabled,
                                onclick: move |_| select_mode(state, open, enabled),
                                span { class: "agent-mode-copy",
                                    span { {tr(option_label)} }
                                    small { {tr(description)} }
                                }
                                if settings.enabled == enabled {
                                    icons::build_icon { name: "check" }
                                }
                            }
                        }
                    }
                    if settings.enabled {
                        div {
                            class: "agent-mode-group",
                            role: "group",
                            "aria-label": tr("Разрешения"),
                            span { class: "chat-menu-heading", {tr("Разрешения")} }
                            for candidate in ApprovalMode::ALL {
                                button {
                                    class: "popup-item agent-mode-option",
                                    "aria-pressed": mode == candidate,
                                    onclick: move |_| select_approval(state, open, candidate),
                                    span { class: "agent-mode-copy",
                                        span { {tr(candidate.label())} }
                                        small { {tr(candidate.description())} }
                                    }
                                    if mode == candidate {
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
