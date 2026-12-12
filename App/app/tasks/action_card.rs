// Описание: Раскрываемые карточки действий прямо между запросом и ответом в ленте.
use crate::{
    app::{
        shared::icons,
        state::{self, AppState, Screen, TeamState},
    },
    services::task_history::{self, Action},
};
use dioxus::prelude::*;

fn action_subject(action: &Action) -> String {
    let args = &action.arguments;
    if let Some(argv) = args["argv"].as_array() {
        return argv
            .iter()
            .filter_map(|item| item.as_str())
            .map(|arg| {
                if arg.is_empty()
                    || arg.chars().any(|c| {
                        c.is_whitespace()
                            || c.is_control()
                            || matches!(c, '"' | '\\')
                    })
                {
                    format!("{arg:?}")
                } else {
                    arg.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
    }
    ["path", "entry", "command", "query", "title", "id"]
        .iter()
        .find_map(|key| args[*key].as_str())
        .unwrap_or_default()
        .to_owned()
}

#[component]
/// Показывает ход, результат и подробности каждого реального вызова инструмента.
pub fn build_action_cards(
    actions: Vec<Action>,
    active: bool,
) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let team = TeamState::from_actions(&actions);
    let title = actions
        .iter()
        .rev()
        .find(|action| {
            action.tool == task_history::REPLY_ACTIVITY
        })
        .map_or("Ход работы", |action| match action
            .state
            .as_str()
        {
            "interrupted" => {
                "Ход работы · ответ остановлен"
            }
            "failed" => "Ход работы · ошибка ответа",
            _ => "Ход работы",
        });
    rsx! {
        details {
            class: "chat-work-log themed-disclosure",
            open: active,
            summary {
                icons::build_icon { name: "psychology" }
                "{title}"
            }
            if active {
                super::task_messages::build_task_messages {}
            }
            if let Some(team) = team {
                super::team_card::build_team_card { team }
            }
            div {
            class: "agent-actions",
            role: "log",
            "aria-live": "off",
            "aria-label": "Журнал ответа",
            for action in actions.into_iter().filter(|action| action.is_work_log_entry() && action.tool != task_history::TEAM_SUMMARY) {
                if action.tool == task_history::REPLY_ACTIVITY {
                    if let Some(result) = action.output["result"].as_str() {
                        p { key: "{action.id}", class: "notice",
                            "{result}"
                        }
                    }
                } else if action.tool == "thinking" || (action.tool == task_history::MODEL_STEP
                    && action.output["result"].as_str().is_some_and(|text| !text.trim().is_empty())) {
                    details {
                        key: "{action.id}",
                        class: "reasoning-trace themed-disclosure",
                        "data-state": action.state.clone(),
                        open: active,
                        summary {
                            icons::build_icon {name: "psychology"}
                            strong { {action.arguments["title"].as_str().unwrap_or("Сводка мышления")} }
                            span { class: "notice reasoning-state", {action.status_label()} }
                        }
                        if !action.output["result"].as_str().unwrap_or_default().trim().is_empty() {
                            p {
                                {action.output["result"].as_str().unwrap_or_default()}
                            }
                        }
                    }
                } else {
                    div {
                        key: "{action.id}",
                        class: "agent-action-row",
                        details {
                            class: "agent-action",
                            "data-tool": action.tool.clone(),
                            "data-state": action.state.clone(),
                            summary {
                                icons::build_icon {
                                    name: if matches!(action.state.as_str(), "running" | "approval") { "hourglass_empty" } else if action.state == "completed" { "check" } else { "info_outline" },
                                }
                                span {
                                    class: "action-heading",
                                    strong {
                                        {task_history::title(&action.tool)}
                                    }
                                    if let Some(agent)=action.arguments["_agent"].as_str() {
                                        small {"{agent}"}
                                    }
                                    if action.tool != task_history::MODEL_STEP {
                                        small { {action_subject(&action)} }
                                    }
                                }
                                span {
                                    class: "action-state",
                                    {action.status_label()}
                                }
                                icons::build_icon {
                                    name: "expand_more",
                                }
                            }
                            div {
                                class: "action-details",
                                if let Some(error) = action.output["error"].as_str() {
                                    p {
                                        class: "error-text",
                                        "{error}"
                                    }
                                    if error.contains("Подключите папку") {
                                        button {
                                            class: "button",
                                            onclick: move |_| state::navigate(state, Screen::Workspaces),
                                            "Подключить папку проекта"
                                        }
                                    }
                                }
                                if action.tool != task_history::MODEL_STEP && (!action.arguments.is_null() || !action.output.is_null()) {
                                    details {
                                        class: "themed-disclosure action-technical",
                                        summary { "Технические детали" }
                                        if !action.arguments.is_null() {
                                            pre { {serde_json::to_string_pretty(&action.arguments).unwrap_or_default()} }
                                        }
                                        if let Some(result) = action.output.get("result") {
                                            pre {
                                                {result.as_str().map(str::to_owned).unwrap_or_else(|| {
                                                    serde_json::to_string_pretty(result).unwrap_or_default()
                                                })}
                                            }
                                        }
                                    }
                                }
                                if action.seconds > 0.0 {
                                    small {
                                        class: "notice",
                                        "{action.seconds:.1} с"
                                    }
                                }
                            }
                        }
                        if action.state == "completed"
                            && matches!(action.tool.as_str(), "create_canvas" | "update_canvas")
                            && let Some(id) = action.output["result"]["id"].as_str().map(str::to_owned)
                        {
                            button {
                                class: "button action-canvas-link",
                                onclick: move |_| {
                                    state::navigate(state, Screen::Canvas);
                                    let mut value = state.write();
                                    if value.screen == Screen::Canvas {
                                        value.canvas_target = Some(id.clone());
                                    }
                                },
                                icons::build_icon { name: "draw" }
                                "Открыть Canvas"
                            }
                        }
                    }
                }
            }
            }
        }
    }
}
