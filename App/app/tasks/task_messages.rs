// Статус и пауза относятся к текущему запросу и остаются рядом с ответом.
use crate::app::state::AppState;
use dioxus::prelude::*;

#[component]
pub fn build_task_messages(
    summary_streaming: bool,
) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let value = state.read();
    let control = value
        .agent_control
        .clone()
        .filter(|_| value.agent.enabled);
    let paused = control
        .as_ref()
        .is_some_and(|control| control.paused());
    let stopping = value
        .cancelled
        .as_ref()
        .is_some_and(|token| token.is_cancelled());
    let awaiting_approval = value.approval.is_some();
    let show_status = !summary_streaming
        || stopping
        || paused
        || awaiting_approval;
    if !show_status && control.is_none() {
        return rsx! {};
    }
    let status = if stopping {
        "Останавливаю…"
    } else if paused {
        "На паузе"
    } else if awaiting_approval {
        "Жду подтверждения"
    } else if value.agent_progress.is_empty() {
        if value.streaming.is_empty() {
            "Жду ответ модели…"
        } else {
            "Получаю ответ…"
        }
    } else {
        value.agent_progress.as_str()
    };
    rsx! {
        div {
            class: "agent-inline",
            if show_status {
                span {
                    class: "agent-inline-label",
                    role: "status",
                    "data-working": !paused,
                    "{status}"
                }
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
                    if paused {
                        "Продолжить"
                    } else {
                        "Пауза"
                    }
                }
            }
        }
    }
}
