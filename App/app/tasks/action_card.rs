// Описание: Раскрываемые карточки действий прямо между запросом и ответом в ленте.
use crate::{
    app::{
        chat::messages::message::markdown_html,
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

fn model_summary(action: &Action) -> Option<&str> {
    (action.tool == task_history::MODEL_STEP)
        .then(|| action.output["result"].as_str())
        .flatten()
        .filter(|text| !text.trim().is_empty())
}

#[component]
pub fn build_action_cards(
    actions: Vec<Action>,
    active: bool,
) -> Element {
    let team = TeamState::from_actions(&actions);
    let mut timeline = Vec::new();
    let mut service_steps = Vec::new();
    let mut reply_status = None;
    let mut summary_count = 0;
    let mut summary_streaming = false;
    for action in actions
        .iter()
        .filter(|action| action.is_work_log_entry())
    {
        match action.tool.as_str() {
            task_history::REPLY_ACTIVITY => {
                reply_status = Some(action)
            }
            task_history::TEAM_SUMMARY => {}
            _ if model_summary(action).is_some() => {
                summary_count += 1;
                summary_streaming |=
                    action.state == "running";
                timeline.push(action);
            }
            _ if action.is_service_step() => {
                service_steps.push(action)
            }
            _ => timeline.push(action),
        }
    }
    let tool_count = timeline.len() - summary_count;
    let status = if active {
        Some(("running", "В работе"))
    } else {
        reply_status.and_then(|action| {
            match action.state.as_str() {
                "interrupted" => Some((
                    "interrupted",
                    "Ответ остановлен",
                )),
                "failed" => {
                    Some(("failed", "Ошибка ответа"))
                }
                _ => None,
            }
        })
    };

    rsx! {
        details {
            class: "chat-work-log work-disclosure",
            open: active,
            summary { class: "work-log-header",
                span { class: "work-log-symbol", icons::build_icon { name: "history" } }
                span { class: "work-log-heading",
                    strong { "Ход работы" }
                    if summary_count > 0 || tool_count > 0 {
                        span { class: "work-log-meta",
                            if summary_count > 0 { span { "Сводки: {summary_count}" } }
                            if tool_count > 0 { span { "Действия: {tool_count}" } }
                        }
                    }
                }
                if let Some((phase, label)) = status {
                    span { class: "work-state work-log-state", "data-state": phase, "{label}" }
                }
                span { class: "work-caret", icons::build_icon { name: "expand_more" } }
            }
            div { class: "work-log-panel work-reveal",
                if active {
                    super::task_messages::build_task_messages { summary_streaming }
                }
                if let Some(error) = reply_status.and_then(|action| action.output["result"].as_str()) {
                    p { class: "work-log-error", "{error}" }
                }
                if let Some(team) = team {
                    super::team_card::build_team_card { team }
                }
                if !timeline.is_empty() {
                    ol { class: "agent-actions", "aria-label": "Сводки и действия",
                        for action in timeline {
                            li { key: "{action.id}",
                                if let Some(text) = model_summary(action) {
                                    ReasoningCard {
                                        text: text.to_owned(),
                                        phase: action.state.clone(),
                                        label: if action.state == "running" { "Поступает" } else { action.status_label() },
                                        active,
                                    }
                                } else {
                                    ToolCard { action: action.clone() }
                                }
                            }
                        }
                    }
                }
                if !service_steps.is_empty() {
                    details { class: "work-services work-disclosure",
                        summary {
                            icons::build_icon { name: "info_outline" }
                            span { "Служебные шаги" }
                            small { "{service_steps.len()}" }
                            span { class: "work-caret", icons::build_icon { name: "expand_more" } }
                        }
                        div { class: "work-service-list work-reveal",
                            for action in service_steps {
                                ServiceStep { key: "{action.id}", action: action.clone() }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn ReasoningCard(
    text: String,
    phase: String,
    label: &'static str,
    active: bool,
) -> Element {
    rsx! {
        details {
            class: "reasoning-trace work-disclosure",
            "data-state": phase.clone(),
            open: active,
            summary { class: "work-entry-header",
                span { class: "work-entry-icon", icons::build_icon { name: "psychology_outlined" } }
                strong { "Сводка мышления" }
                span { class: "work-state", "data-state": phase, "{label}" }
                span { class: "work-caret", icons::build_icon { name: "expand_more" } }
            }
            div {
                class: "work-reasoning-body markdown work-reveal",
                dangerous_inner_html: markdown_html(&text),
            }
        }
    }
}

#[component]
fn ServiceStep(action: Action) -> Element {
    let title =
        action.arguments["title"].as_str().unwrap_or_else(
            || task_history::title(&action.tool),
        );
    rsx! {
        div {
            class: "work-service-step",
            "data-tool": action.tool.clone(),
            "data-state": action.state.clone(),
            span { class: "work-service-title", "{title}" }
            span { class: "work-state", "data-state": action.state.clone(), {action.status_label()} }
            if action.seconds > 0.0 {
                small { "{action.seconds:.1} с" }
            }
            if let Some(text) = action.output["result"].as_str().filter(|text| !text.trim().is_empty()) {
                p { "{text}" }
            }
        }
    }
}

#[component]
fn ToolCard(action: Action) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let subject = action_subject(&action);
    let icon = match action.tool.as_str() {
        "create_execution"
        | "run_project_command"
        | "read_execution_output" => "code",
        "read_project_file" | "read_canvas" => {
            "description"
        }
        "write_project_file" | "create_canvas"
        | "update_canvas" => "edit_note",
        "search_project" | "search_web"
        | "search_chats" | "search_memory" => "search",
        _ => "construction",
    };
    rsx! {
        div { class: "agent-action-row",
            details {
                class: "agent-action work-disclosure",
                "data-tool": action.tool.clone(),
                "data-state": action.state.clone(),
                summary { class: "work-entry-header",
                    span { class: "work-entry-icon", icons::build_icon { name: icon } }
                    span { class: "action-heading",
                        strong { {task_history::title(&action.tool)} }
                        if !subject.is_empty() {
                            small { class: "work-tool-target", title: "{subject}", "{subject}" }
                        }
                        if let Some(agent) = action.arguments["_agent"].as_str() {
                            small { "{agent}" }
                        }
                    }
                    span { class: "work-state", "data-state": action.state.clone(), {action.status_label()} }
                    span { class: "work-caret", icons::build_icon { name: "expand_more" } }
                }
                div { class: "action-details work-reveal",
                    if let Some(error) = action.output["error"].as_str() {
                        p { class: "work-log-error", "{error}" }
                        if error.contains("Подключите папку") {
                            button {
                                class: "button",
                                onclick: move |_| state::navigate(state, Screen::Workspaces),
                                "Подключить папку проекта"
                            }
                        }
                    }
                    if let Some(result) = action.output.get("result") {
                        div { class: "work-tool-result",
                            strong { "Результат" }
                            pre { {result.as_str().map(str::to_owned).unwrap_or_else(|| serde_json::to_string_pretty(result).unwrap_or_default())} }
                        }
                    }
                    if !action.arguments.is_null() {
                        details { class: "themed-disclosure action-technical",
                            summary { "Аргументы" }
                            pre { {serde_json::to_string_pretty(&action.arguments).unwrap_or_default()} }
                        }
                    }
                    if action.seconds > 0.0 {
                        small { class: "work-tool-time", "{action.seconds:.1} с" }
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
