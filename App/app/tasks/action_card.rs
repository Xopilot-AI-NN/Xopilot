// Описание: Единая карточка хода работы и мышления в ленте чата (в стиле Claude).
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
    [
        "path", "entry", "command", "query", "title",
        "language", "id",
    ]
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

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum WorkGroup {
    Commands,
    Files,
    Search,
    Other,
    Artifacts,
}

impl WorkGroup {
    fn label(self) -> &'static str {
        match self {
            Self::Commands => "Команды и запуски",
            Self::Files => "Операции с файлами",
            Self::Search => "Поиск и чтение источников",
            Self::Other => "Другие действия",
            Self::Artifacts => "Файлы и результаты",
        }
    }
}

fn work_group(action: &Action) -> WorkGroup {
    match action.tool.as_str() {
        "write_project_file"
        | "create_canvas"
        | "update_canvas"
        | "read_execution_output"
            if action.state == "completed" =>
        {
            WorkGroup::Artifacts
        }
        "run_project_command"
        | "create_execution"
        | "get_execution_status"
        | "read_execution_output"
        | "write_execution_input"
        | "stop_execution"
        | "list_executions"
        | "run_code" => WorkGroup::Commands,
        "read_project_file" | "write_project_file"
        | "list_project_files" | "read_canvas"
        | "create_canvas" | "update_canvas"
        | "list_canvases" => WorkGroup::Files,
        "search_project" | "search_web"
        | "search_chats" | "search_memory"
        | "read_website" => WorkGroup::Search,
        _ => WorkGroup::Other,
    }
}

enum ServiceTimelineEntry<'a> {
    Single(&'a Action),
    ModelSummaryGroup { count: usize, seconds: f64 },
}

fn group_service_steps<'a>(
    service_steps: Vec<&'a Action>,
) -> Vec<ServiceTimelineEntry<'a>> {
    let completed_model_count = service_steps
        .iter()
        .filter(|action| {
            action.tool == task_history::MODEL_STEP
                && action.state == "completed"
        })
        .count();
    if completed_model_count <= 1 {
        return service_steps
            .into_iter()
            .map(ServiceTimelineEntry::Single)
            .collect();
    }
    let completed_model_seconds: f64 = service_steps
        .iter()
        .filter(|action| {
            action.tool == task_history::MODEL_STEP
                && action.state == "completed"
        })
        .map(|action| action.seconds.max(0.0))
        .sum();
    let mut entries =
        Vec::with_capacity(service_steps.len());
    let mut inserted_group = false;
    for action in service_steps {
        if action.tool == task_history::MODEL_STEP
            && action.state == "completed"
        {
            if !inserted_group {
                entries.push(ServiceTimelineEntry::ModelSummaryGroup {
                    count: completed_model_count,
                    seconds: completed_model_seconds,
                });
                inserted_group = true;
            }
        } else {
            entries
                .push(ServiceTimelineEntry::Single(action));
        }
    }
    entries
}

fn format_step_noun(step_count: usize) -> &'static str {
    match step_count % 100 {
        11..=14 => "шагов",
        _ => match step_count % 10 {
            1 => "шаг",
            2..=4 => "шага",
            _ => "шагов",
        },
    }
}

#[component]
pub fn build_action_cards(
    request_id: i64,
    actions: Vec<Action>,
    active: bool,
) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let team = TeamState::from_actions(&actions);
    let mut groups = std::collections::BTreeMap::<
        WorkGroup,
        Vec<&Action>,
    >::new();
    let mut summaries = Vec::new();
    let mut service_steps = Vec::new();
    let mut reply_status = None;
    let mut total_seconds = 0.0_f64;

    for action in actions
        .iter()
        .filter(|action| action.is_work_log_entry())
    {
        total_seconds += action.seconds.max(0.0);
        match action.tool.as_str() {
            task_history::REPLY_ACTIVITY => {
                reply_status = Some(action)
            }
            task_history::TEAM_SUMMARY => {}
            _ if model_summary(action).is_some() => {
                summaries.push(action);
            }
            _ if action.is_service_step() => {
                service_steps.push(action)
            }
            _ => groups
                .entry(work_group(action))
                .or_default()
                .push(action),
        }
    }

    let summary_streaming = summaries
        .iter()
        .any(|action| action.state == "running");
    let summary_count = summaries.len();
    let tool_count: usize =
        groups.values().map(Vec::len).sum();
    let step_count =
        summary_count + tool_count + service_steps.len();
    let grouped_service_steps =
        group_service_steps(service_steps);

    let mut overview = Vec::new();
    if total_seconds > 0.05 {
        overview.push(format!("{total_seconds:.1} с"));
    }
    if step_count > 0 {
        overview.push(format!(
            "{step_count} {}",
            format_step_noun(step_count)
        ));
    }
    if let Some(team) = &team {
        overview.push(format!(
            "специалисты: {}",
            team.members.len()
        ));
    }
    let overview = overview.join(" · ");

    let status = if active {
        Some(("running", "Думает…"))
    } else {
        reply_status.and_then(|action| {
            match action.state.as_str() {
                "interrupted" => {
                    Some(("interrupted", "Остановлено"))
                }
                "failed" => Some(("failed", "Ошибка")),
                _ => None,
            }
        })
    };

    let pause_control = if active {
        let value = state.read();
        value
            .agent_control
            .clone()
            .filter(|_| value.agent.enabled)
    } else {
        None
    };

    let has_timeline = !summaries.is_empty()
        || !groups.is_empty()
        || !grouped_service_steps.is_empty();

    rsx! {
        div { class: "chat-work-activity",
            details {
                class: "chat-work-log work-disclosure",
                summary { class: "work-log-header",
                    span { class: "work-log-symbol",
                        "data-state": if active { "running" } else { "idle" },
                        icons::build_icon { name: "psychology_outlined" }
                    }
                    span { class: "work-log-heading",
                        strong { "Ход работы" }
                        if !overview.is_empty() {
                            span { class: "work-log-meta-pill", "{overview}" }
                        }
                    }
                    if let Some((phase, label)) = status {
                        span { class: "work-state work-log-state", "data-state": phase, "{label}" }
                    }
                    if let Some(control) = pause_control {
                        {
                            let paused = control.paused();
                            rsx! {
                                button {
                                    class: "work-pause-button",
                                    r#type: "button",
                                    title: if paused { "Продолжить задачу" } else { "Поставить на паузу" },
                                    onclick: move |event| {
                                        event.stop_propagation();
                                        event.prevent_default();
                                        let next = !control.paused();
                                        control.set_paused(next);
                                        state.write().agent_progress = if next {
                                            "На паузе".into()
                                        } else {
                                            "Продолжаю задачу".into()
                                        };
                                    },
                                    icons::build_icon {
                                        name: if paused { "play_arrow" } else { "pause" },
                                    }
                                    span { if paused { "Продолжить" } else { "Пауза" } }
                                }
                            }
                        }
                    }
                    if !active {
                        button {
                            class: "work-retry-button",
                            r#type: "button",
                            title: "Повторить запрос",
                            disabled: state.read().busy || state.read().changing_chat,
                            onclick: move |event| {
                                event.stop_propagation();
                                event.prevent_default();
                                state::retry(state, request_id);
                            },
                            icons::build_icon { name: "refresh" }
                            span { "Повторить" }
                        }
                    }
                    span { class: "work-caret", icons::build_icon { name: "expand_more" } }
                }
                div { class: "work-log-panel work-reveal",
                    if let Some(team) = team {
                        super::team_card::build_team_card { team }
                    }
                    if has_timeline {
                        div { class: "claude-work-flow",
                            for (index, action) in summaries.into_iter().enumerate() {
                                if let Some(text) = model_summary(action) {
                                    div {
                                        key: "summary-{index}-{action.id}",
                                        class: "claude-flow-item",
                                        "data-state": action.state.clone(),
                                        ReasoningCard {
                                            text: text.to_owned(),
                                            phase: action.state.clone(),
                                            seconds: action.seconds,
                                        }
                                    }
                                }
                            }
                            for (group, entries) in groups {
                                for (index, action) in entries.into_iter().enumerate() {
                                    div {
                                        key: "tool-{group.label()}-{index}-{action.id}",
                                        class: "claude-flow-item",
                                        "data-state": action.state.clone(),
                                        ToolCard {
                                            action: action.clone(),
                                            group_label: group.label(),
                                        }
                                    }
                                }
                            }
                            for (index, entry) in grouped_service_steps.into_iter().enumerate() {
                                match entry {
                                    ServiceTimelineEntry::Single(action) => rsx! {
                                        div {
                                            key: "service-{index}-{action.id}",
                                            class: "claude-flow-item claude-flow-service",
                                            "data-state": action.state.clone(),
                                            ServiceStep { action: action.clone() }
                                        }
                                    },
                                    ServiceTimelineEntry::ModelSummaryGroup { count, seconds } => rsx! {
                                        div {
                                            key: "service-model-group-{index}",
                                            class: "claude-flow-item claude-flow-service",
                                            "data-state": "completed",
                                            div {
                                                class: "work-service-step",
                                                "data-tool": task_history::MODEL_STEP,
                                                "data-state": "completed",
                                                span { class: "work-service-title", "Запросы к модели · {count} готово" }
                                                span { class: "work-service-meta",
                                                    if seconds > 0.05 {
                                                        small { "{seconds:.1} с" }
                                                    }
                                                    span { class: "work-timeline-status", "data-state": "completed", "Готово" }
                                                }
                                            }
                                        }
                                    },
                                }
                            }
                        }
                    }
                    if let Some(error) = reply_status.and_then(|action| action.output["result"].as_str()) {
                        div { class: "work-log-error-banner", role: "alert",
                            icons::build_icon { name: "info_outline" }
                            p { class: "work-log-error", "{error}" }
                        }
                    }
                }
            }
            if active {
                super::task_messages::build_task_messages { summary_streaming }
            }
        }
    }
}

#[component]
fn ReasoningCard(
    text: String,
    phase: String,
    seconds: f64,
) -> Element {
    let thought_label = if phase == "running" {
        if seconds > 0.05 {
            format!("Думает · {seconds:.1} с")
        } else {
            "Думает…".to_owned()
        }
    } else if seconds > 0.05 {
        format!("Думал {seconds:.1} с")
    } else {
        "Мышление".to_owned()
    };
    rsx! {
        div {
            class: "claude-thought-box",
            "data-state": phase.clone(),
            div { class: "claude-thought-meta",
                span { class: "claude-thought-dot", "data-state": phase }
                span { "{thought_label}" }
            }
            div {
                class: "work-reasoning-body markdown",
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
            span { class: "work-service-meta",
                if action.seconds > 0.0 {
                    small { "{action.seconds:.1} с" }
                }
                span { class: "work-timeline-status", "data-state": action.state.clone(), {action.status_label()} }
            }
            if let Some(text) = action.output["result"].as_str().filter(|text| !text.trim().is_empty()) {
                p { "{text}" }
            }
        }
    }
}

#[component]
fn ToolCard(
    action: Action,
    group_label: &'static str,
) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let subject = action_subject(&action);
    let file = (crate::services::platform_capabilities::capabilities().workspace_filesystem.is_supported()
        && action.state == "completed"
        && matches!(
            action.tool.as_str(),
            "read_project_file" | "write_project_file"
        ))
    .then(|| {
        action.arguments["path"].as_str().map(str::to_owned)
    })
    .flatten();
    let can_open = file.is_some()
        && state.read().workspace.as_ref().is_some_and(
            |w| {
                !w.folder.is_empty()
                    && action.arguments["_workspace"]
                        .as_str()
                        .is_none_or(|id| id == w.id)
            },
        );
    let icon = match action.tool.as_str() {
        "create_execution"
        | "run_project_command"
        | "read_execution_output"
        | "run_code" => "code",
        "read_project_file" | "read_canvas" => {
            "description"
        }
        "write_project_file" | "create_canvas"
        | "update_canvas" => "edit_note",
        "search_project" | "search_web"
        | "search_chats" | "search_memory" => "search",
        "save_memory" => "bookmark_add",
        _ => "construction",
    };
    let display_title = match action.tool.as_str() {
        "search_memory" => "Память извлечена",
        "save_memory" => "Память обновлена",
        "search_chats" => "Поиск по чатам",
        "list_recent_chats" => "Список прошлых чатов",
        _ => task_history::title(&action.tool),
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
                        strong { "{display_title}" }
                        if can_open && let Some(path) = file.clone() {
                            button { class: "work-tool-target work-file-link", r#type: "button", title: "Открыть {path} в редакторе проекта",
                                onclick: move |event| {
                                    event.prevent_default();
                                    event.stop_propagation();
                                    let mut app = state.write();
                                    if let Some(chat) = app.active {
                                        app.workspace_view = true;
                                        app.workspace_file = Some((chat, path.clone()));
                                    }
                                }, "{path}" }
                        } else if !subject.is_empty() {
                            small { class: "work-tool-target", title: "{subject}", "{subject}" }
                        } else {
                            small { "{group_label}" }
                        }
                        if let Some(agent) = action.arguments["_agent"].as_str() {
                            small { "{agent}" }
                        }
                    }
                    if action.state != "completed" {
                        span { class: "work-timeline-status", "data-state": action.state.clone(), {action.status_label()} }
                    }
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
