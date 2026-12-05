// Добавил новые агентности. Режим команды и разрешение менять файлы выбираются отдельно.
use crate::{
    app::{
        shared::{icons, popover},
        state::{self, AppState},
    },
    services::{
        self,
        agent::Settings,
        agent_modes::{Depth, Mode},
    },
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
    services::runtime::blocking(move || {
        services::agent::save_settings(&store, chat, &saved)
    })
    .await?;
    state.write().agent = settings;
    if state.read().busy {
        state.write().notice = Some(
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
/// Выбор команды не сбрасывает глубину размышления.
fn select_mode(
    state: Signal<AppState>,
    mut open: Signal<bool>,
    enabled: bool,
    automatic: bool,
    mode: Mode,
) {
    let selected = Settings {
        enabled,
        automatic,
        mode,
        ..state.read().agent.clone()
    };
    open.set(false);
    apply(state, selected);
}
/// Автоматическое разрешение отделено от количества исследователей.
fn toggle_automatic(state: Signal<AppState>) {
    let mut selected = state.read().agent.clone();
    selected.automatic = !selected.automatic;
    apply(state, selected);
}
fn disable_reasoning(state: Signal<AppState>) {
    let mut selected = state.read().agent.clone();
    if selected.reasoning {
        selected.reasoning = false;
        apply(state, selected);
    }
}
/// Изменение уровня применяется к следующей задаче.
fn select_depth(
    state: Signal<AppState>,
    mut open: Signal<bool>,
    depth: Depth,
) {
    let mut selected = state.read().agent.clone();
    selected.depth = depth;
    selected.reasoning = true;
    open.set(false);
    apply(state, selected);
}

/// Показываю все агентности в прежнем тематическом списке.
#[component]
pub fn build_agent_controls() -> Element {
    let state = use_context::<Signal<AppState>>();
    let mut open = use_signal(|| false);
    let settings = state.read().agent.clone();
    let label = if !settings.enabled {
        "Чат"
    } else if settings.mode != Mode::Standard {
        settings.mode.label()
    } else if settings.automatic {
        "Авто"
    } else {
        "Вручную"
    };
    rsx! {
        button {
            id: "agent-mode-trigger",
            class: "confirmation-button",
            title: "Режим агента",
            "aria-label": "Режим агента",
            "aria-expanded": *open.read(),
            onclick: move |_| { let next=!*open.peek(); open.set(next); },
            icons::build_icon { name: "fact_check_outlined" }
            span { class: "agent-mode-label", "{label}" }
        }
        if *open.read() {
            popover::build_popover {
                id: "agent-mode-menu",
                anchor: "agent-mode-trigger",
                onclose: move |_|open.set(false),
                div { class: "agent-mode-options",
                    for (group, options) in [
                        ("Инструменты", &[
                            ("Чат без инструментов", "Только ответы в чате", false, false, Mode::Standard),
                            ("Агент · подтверждать действия", "Изменения после подтверждения", true, false, Mode::Standard),
                            ("Агент · автоматически", "Запись и команды в папке проекта", true, true, Mode::Standard),
                        ][..]),
                        ("Сложные задачи", &[
                            ("Точный агент", "С дополнительной проверкой ответа", true, settings.automatic, Mode::Precise),
                            ("Мульти Агенты", "Пять помощников изучают задачу", true, settings.automatic, Mode::Multi),
                            ("Мульти Агенты с подкреплением", "Координатор ставит задачи помощникам", true, settings.automatic, Mode::Reinforced),
                        ][..]),
                    ] {
                        div { class: "agent-mode-group", role: "group", "aria-label": group,
                            span { class: "chat-menu-heading", "{group}" }
                            for &(label, description, enabled, automatic, mode) in options {
                                button {
                                    class: "popup-item agent-mode-option",
                                    "aria-pressed": settings.enabled == enabled && settings.automatic == automatic && settings.mode == mode,
                                    onclick: move |_| select_mode(state, open, enabled, automatic, mode),
                                    span { class: "agent-mode-copy",
                                        span { "{label}" }
                                        small { "{description}" }
                                    }
                                    if settings.enabled == enabled && settings.automatic == automatic && settings.mode == mode {
                                        icons::build_icon { name: "check" }
                                    }
                                }
                            }
                        }
                    }
                    if settings.mode != Mode::Standard {
                        div { class: "agent-mode-permissions",
                            button {
                                class: "popup-item",
                                onclick: move |_| toggle_automatic(state),
                                if settings.automatic { "Переключить на подтверждение действий" } else { "Разрешить действия автоматически" }
                            }
                            small { "Сохранение памяти всегда требует подтверждения." }
                        }
                    }
                }
            }
        }
        build_reasoning_controls {}
    }
}

/// Вынес глубину в отдельную кнопку, уровни соответствуют одному–четырём проходам.
#[component]
fn build_reasoning_controls() -> Element {
    let state = use_context::<Signal<AppState>>();
    let mut open = use_signal(|| false);
    let settings = state.read().agent.clone();
    let forced = matches!(
        settings.mode,
        Mode::Precise | Mode::Reinforced
    ) && settings.enabled;
    let enabled = settings.reasoning || forced;
    let label = if enabled {
        settings.depth.label()
    } else {
        "Выкл"
    };
    rsx! {
        button {
            id: "reasoning-trigger",
            class: "confirmation-button reasoning-control",
            title: "Размышление",
            "aria-label": "Размышление",
            "aria-expanded": *open.read(),
            onclick: move |_| {let next=!*open.peek();open.set(next);},
            icons::build_icon {name:"psychology"}
            span {class:"reasoning-depth-label", "{label}"}
        }
        if *open.read() {
            popover::build_popover {
                id: "reasoning-menu",
                anchor: "reasoning-trigger",
                onclose: move |_| open.set(false),
                button {
                    class:"popup-item",
                    disabled:forced,
                    "aria-pressed": !enabled,
                    onclick: move |_| {
                        open.set(false);
                        disable_reasoning(state);
                    },
                    "Выключить размышление"
                }
                for depth in [Depth::Light,Depth::Medium,Depth::High,Depth::Maximum] {
                    button {
                        class: "popup-item",
                        "aria-pressed": settings.depth==depth && enabled,
                        onclick: move |_| select_depth(state,open,depth),
                        {depth.label()}
                    }
                }
                p {class:"notice popover-description", "Выберите глубину, чтобы включить размышление. Дополнительные проходы увеличивают время ответа. Точный режим и координатор используют их обязательно."}
            }
        }
    }
}
