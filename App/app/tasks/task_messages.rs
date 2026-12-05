// Статус и пауза относятся к текущему запросу и остаются рядом с ответом.
use crate::app::{shared::icons, state::AppState};
use dioxus::prelude::*;

#[component]
pub fn build_task_messages(waiting: bool) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let value = state.read();
    let control = value
        .agent_control
        .clone()
        .filter(|_| value.agent.enabled);
    let status = if control
        .as_ref()
        .is_some_and(|control| control.paused())
    {
        "На паузе"
    } else if value.approval.is_some() {
        "Жду подтверждения"
    } else if !waiting {
        "Пишу ответ…"
    } else if value.agent_progress.is_empty() {
        "Готовлю ответ…"
    } else {
        value.agent_progress.as_str()
    };
    if !waiting && control.is_none() {
        return rsx! {};
    }
    rsx! {
        div {
            class: "agent-inline",
            span {
                class: "agent-inline-label",
                role: "status",
                icons::build_icon { name: "auto_awesome" }
                "{status}"
            }
            if let Some(control) = control {
                button {
                    class: "agent-inline-control",
                    onclick: move |_| {
                        let paused = !control.paused();
                        control.set_paused(paused);
                        state.write().agent_progress = if paused {
                            "На паузе".into()
                        } else {
                            "Продолжаю задачу".into()
                        };
                    },
                    if value.agent_control.as_ref().is_some_and(|control| control.paused()) {
                        "Продолжить"
                    } else {
                        "Пауза"
                    }
                }
            }
        }
    }
}
