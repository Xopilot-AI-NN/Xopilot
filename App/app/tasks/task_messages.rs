use crate::app::i18n::tr;
// Статус активного запроса отображается под карточкой хода работы.
use crate::app::state::AppState;
use dioxus::prelude::*;

#[component]
pub fn build_task_messages(
    summary_streaming: bool,
) -> Element {
    let state = use_context::<Signal<AppState>>();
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
    if !show_status {
        return rsx! {};
    }
    let status = if stopping {
        "Останавливаю…"
    } else if paused {
        "На паузе"
    } else if awaiting_approval {
        "Жду подтверждения"
    } else if value.agent_progress.is_empty()
        || (!value.agent.enabled
            && value
                .agent_progress
                .ends_with("запрос к модели"))
    {
        if value.streaming.is_empty() {
            "Подключение · жду ответ модели…"
        } else {
            "Получаю ответ…"
        }
    } else {
        value.agent_progress.as_str()
    };
    rsx! {
        span {
            class: "agent-inline",
            if !paused && !stopping && !awaiting_approval && value.streaming.is_empty() {
                span { class:"reply-wait", "aria-hidden":"true", i {} i {} i {} }
            }
            span {
                class: "agent-inline-label",
                role: "status",
                "data-working": !paused,
                {tr(status)}
            }
            if let Some(started) = value.request_started {
                crate::app::shared::components::reply_activity::ReplyClock { started }
            }
        }
    }
}
