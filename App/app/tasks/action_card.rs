// Описание: Единая карточка хода работы и мышления в ленте чата (в стиле Claude).
use crate::app::i18n::tr;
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
        "path", "entry", "command", "query", "url",
        "title", "language", "id",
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

fn summary_preview(
    text: &str,
    max_chars: usize,
) -> Option<String> {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?
        .trim_start_matches(['#', '*', '-', ' ', '>'])
        .trim_end_matches('*')
        .trim();
    if line.is_empty() {
        return None;
    }
    // В русском интерфейсе не выносим чисто английскую сводку провайдера в свёрнутый заголовок.
    let ru_ui = tr("Мышление") == "Мышление";
    if ru_ui
        && !line
            .chars()
            .any(|c| ('\u{0400}'..='\u{04FF}').contains(&c))
    {
        return None;
    }
    if line.chars().count() > max_chars {
        let short: String =
            line.chars().take(max_chars - 1).collect();
        Some(format!("{short}…"))
    } else {
        Some(line.to_owned())
    }
}

fn action_display_title(action: &Action) -> &str {
    match action.tool.as_str() {
        "search_memory" => "Память извлечена",
        "read_user_memory" => "Чтение памяти",
        "save_memory" | "save_memory_batch" => {
            "Память обновлена"
        }
        "delete_memory" => "Запись удалена",
        "search_chats" => "Поиск по чатам",
        "list_recent_chats" => "Список прошлых чатов",
        _ => action.arguments["label"]
            .as_str()
            .or_else(|| action.arguments["title"].as_str())
            .unwrap_or_else(|| {
                task_history::title(&action.tool)
            }),
    }
}

fn step_dynamic_label(action: &Action) -> Option<String> {
    if let Some(text) = model_summary(action) {
        return summary_preview(text, 72);
    }
    if compact_step(action) {
        return action.arguments["label"]
            .as_str()
            .map(|label| tr(label).to_owned());
    }
    if action.is_service_step() {
        return Some(
            tr(action_display_title(action)).to_owned(),
        );
    }
    let title = tr(action_display_title(action));
    let subject = action_subject(action);
    if subject.is_empty() {
        Some(title.to_owned())
    } else {
        let short = summary_preview(&subject, 48)
            .unwrap_or(subject);
        Some(format!("{title} {short}"))
    }
}

fn group_summary_label(
    items: &[&Action],
    is_running: bool,
    group_seconds: f64,
) -> String {
    if is_running {
        if let Some(label) = items
            .iter()
            .rev()
            .filter(|a| a.state == "running")
            .find_map(|a| step_dynamic_label(a))
        {
            return label;
        }
        if let Some(label) = items
            .iter()
            .rev()
            .find_map(|a| step_dynamic_label(a))
        {
            return label;
        }
        return tr("Думает…").to_owned();
    }
    if let Some(label) = items
        .iter()
        .rev()
        .filter_map(|a| model_summary(a))
        .find_map(|text| summary_preview(text, 72))
    {
        return label;
    }
    if let Some(label) = items
        .iter()
        .rev()
        .find_map(|a| step_dynamic_label(a))
    {
        return label;
    }
    if group_seconds > 0.05 {
        format!(
            "{} {group_seconds:.1} {}",
            tr("Думал"),
            tr("с")
        )
    } else {
        tr("Мышление").to_owned()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum WorkGroup {
    Commands,
    Files,
    Search,
    Memory,
    Other,
    Artifacts,
}

impl WorkGroup {
    fn label(self) -> &'static str {
        match self {
            Self::Commands => "Команды и запуски",
            Self::Files => "Операции с файлами",
            Self::Search => "Поиск и чтение источников",
            Self::Memory => "Память и контекст",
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
        "search_project"
        | "search_web"
        | "search_web_advanced"
        | "search_chats"
        | "read_website" => WorkGroup::Search,
        "read_user_memory" | "search_memory"
        | "save_memory" | "save_memory_batch"
        | "delete_memory" | "list_recent_chats" => {
            WorkGroup::Memory
        }
        _ => WorkGroup::Other,
    }
}

fn compact_step(action: &Action) -> bool {
    action.tool == task_history::MODEL_STEP
        && action.state == "completed"
        && model_summary(action).is_none()
}

/// Время под сообщением не требует копии аргументов и результата действия.
#[derive(Clone, PartialEq)]
pub struct TimingStep {
    id: usize,
    label: String,
    seconds: f64,
}

pub(crate) fn timing_steps(
    actions: &[Action],
) -> Vec<TimingStep> {
    actions
        .iter()
        .filter(|a| compact_step(a))
        .map(|a| TimingStep {
            id: a.id,
            label: a.arguments["label"]
                .as_str()
                .unwrap_or("Запрос к модели")
                .to_owned(),
            seconds: a.seconds,
        })
        .collect()
}

#[component]
pub(crate) fn ResponseTiming(
    seconds: f64,
    steps: Vec<TimingStep>,
) -> Element {
    let label = format!(
        "{} · {seconds:.1} {}",
        tr("Время ответа"),
        tr("с")
    );
    if steps.is_empty() {
        return rsx! { span { class: "message-duration", "{label}" } };
    }
    rsx! {
        details { class: "chat-work-log work-disclosure reply-timing",
            summary { class: "message-duration",
                "{label}"
                span { class: "work-caret", icons::build_icon { name: "expand_more" } }
            }
            details { class: "work-disclosure work-services",
                summary { class: "claude-inline-summary",
                    {tr("Запрос к модели")}
                    span { class: "work-caret", icons::build_icon { name: "expand_more" } }
                }
                for step in steps {
                    div {
                        key: "{step.id}",
                        class: "work-service-step",
                        "data-tool": task_history::MODEL_STEP,
                        "data-state": "completed",
                        span { {tr(&step.label)} }
                        small { "{step.seconds:.1} " {tr("с")} }
                    }
                }
            }
        }
    }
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
    let mut timeline = Vec::new();
    let mut reply_status = None;
    let mut total_seconds = 0.0_f64;
    for action in
        actions.iter().filter(|a| a.is_work_log_entry())
    {
        total_seconds += action.seconds.max(0.0);
        match action.tool.as_str() {
            task_history::REPLY_ACTIVITY => {
                reply_status = Some(action)
            }
            task_history::TEAM_SUMMARY => {}
            _ => timeline.push(action),
        }
    }
    let summary_streaming = timeline.iter().any(|action| {
        action.state == "running"
            && model_summary(action).is_some()
    });
    let step_count = timeline.len();
    let plain = active && team.is_none() && {
        let value = state.read();
        !value.agent.enabled
            && value.approval.is_none()
            && value.question.is_none()
            && value.canvas_preview.is_none()
            && timeline
                .iter()
                .all(|a| a.tool == task_history::MODEL_STEP)
    };
    if plain
        && timeline
            .iter()
            .all(|a| model_summary(a).is_none())
    {
        return rsx! {
            div { class: "chat-work-activity",
                if timeline.is_empty() {
                    super::task_messages::build_task_messages { summary_streaming: false }
                } else {
                    details { class: "work-disclosure reply-progress",
                        summary {
                            super::task_messages::build_task_messages { summary_streaming: false }
                            span { class: "work-caret", icons::build_icon { name: "expand_more" } }
                        }
                        for step in timeline {
                            div {
                                key: "{step.id}",
                                class: "work-service-step",
                                "data-tool": step.tool.clone(),
                                "data-state": step.state.clone(),
                                span { {tr(step.arguments["label"].as_str().unwrap_or("Запрос к модели"))} }
                                small { {tr(step.status_label())} }
                            }
                        }
                    }
                }
            }
        };
    }
    enum FlowSegment<'a> {
        Note(&'a str),
        Work(Vec<&'a Action>),
    }
    let mut segments: Vec<FlowSegment<'_>> = Vec::new();
    for action in &timeline {
        if action.tool == task_history::ASSISTANT_NOTE {
            if let Some(text) = action.output["result"]
                .as_str()
                .filter(|t| !t.trim().is_empty())
            {
                segments.push(FlowSegment::Note(text));
            }
            continue;
        }
        // Пустые завершённые шаги модели не засоряют свёрнутую группу.
        if compact_step(action) && !active {
            continue;
        }
        if let Some(FlowSegment::Work(items)) =
            segments.last_mut()
        {
            items.push(action);
        } else {
            segments.push(FlowSegment::Work(vec![action]));
        }
    }

    let mut overview = Vec::new();
    if total_seconds > 0.05 {
        overview.push(format!(
            "{total_seconds:.1} {}",
            tr("с")
        ));
    }
    if step_count > 0 {
        overview.push(format!(
            "{step_count} {}",
            tr(format_step_noun(step_count))
        ));
    }
    if let Some(team) = &team {
        overview.push(format!(
            "{}: {}",
            tr("специалисты"),
            team.members.len()
        ));
    }
    let overview = overview.join(" · ");

    let status = if active && !plain {
        let value = state.read();
        if value
            .cancelled
            .as_ref()
            .is_some_and(|token| token.is_cancelled())
        {
            Some(("interrupted", "Остановка"))
        } else if value
            .agent_control
            .as_ref()
            .is_some_and(|control| control.paused())
        {
            Some(("paused", "Пауза"))
        } else if value.approval.is_some() {
            Some(("approval", "Подтверждение"))
        } else if !value.streaming.is_empty() {
            Some(("running", "Пишет ответ"))
        } else if let Some(step) =
            timeline.iter().rev().find(|step| {
                step.state == "running"
                    && !compact_step(step)
            })
        {
            Some((
                "running",
                task_history::title(&step.tool),
            ))
        } else if summary_streaming {
            Some(("running", "Думает…"))
        } else {
            Some(("running", "В работе"))
        }
    } else {
        None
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

    rsx! {
        div {
            class: "chat-work-activity claude-stream",
            "data-request": request_id.to_string(),
            if let Some(team) = team {
                super::team_card::build_team_card { team }
            }
            if step_count > 0 {
                div { class: "claude-work-flow",
                    for (seg_idx, segment) in segments.into_iter().enumerate() {
                        match segment {
                            FlowSegment::Note(text) => rsx! {
                                div {
                                    key: "note-{seg_idx}",
                                    class: "claude-assistant-note markdown",
                                    dangerous_inner_html: markdown_html(text),
                                }
                            },
                            FlowSegment::Work(items) => {
                                let is_running = items.iter().any(|a| a.state == "running");
                                let group_seconds: f64 = items.iter().map(|a| a.seconds.max(0.0)).sum();
                                let visible_count = items.len();
                                let first_id = items[0].id;
                                if visible_count == 1 {
                                    let action = items[0];
                                    rsx! {
                                        div {
                                            key: "single-{seg_idx}-{first_id}",
                                            class: "claude-flow-item",
                                            "data-state": action.state.clone(),
                                            if compact_step(action) {
                                                span { class: "work-service-title claude-muted-step",
                                                    {tr(action.arguments["label"].as_str().unwrap_or("Анализирую запрос"))}
                                                }
                                            } else if let Some(text) = model_summary(action) {
                                                ReasoningCard { text: text.to_owned(), phase: action.state.clone(), seconds: action.seconds }
                                            } else if action.is_service_step() {
                                                ServiceStep { action: action.clone() }
                                            } else {
                                                ToolCard { action: action.clone(), group_label: work_group(action).label() }
                                            }
                                        }
                                    }
                                } else {
                                    let group_title = group_summary_label(&items, is_running, group_seconds);
                                    let group_fade = group_title.chars().count() > 48;
                                    let groups = items.chunk_by(|a, b| {
                                        compact_step(a) && compact_step(b)
                                            || matches!(
                                                a.tool.as_str(),
                                                "save_memory" | "save_memory_batch"
                                            ) && b.tool == a.tool
                                    });
                                    rsx! {
                                        details {
                                            key: "group-{seg_idx}-{first_id}",
                                            class: "claude-inline-disclosure claude-thought-group work-disclosure",
                                            "data-state": if is_running { "running" } else { "completed" },
                                            summary { class: "claude-inline-summary",
                                                span {
                                                    class: "claude-inline-title",
                                                    "data-fade": group_fade,
                                                    "{group_title}"
                                                }
                                                span { class: "work-caret claude-caret", icons::build_icon { name: "expand_more" } }
                                            }
                                            div { class: "claude-group-body work-reveal",
                                                for (index, group) in groups.enumerate() {
                                                    {
                                                        let action = group[0];
                                                        rsx! {
                                                            div {
                                                                key: "step-{seg_idx}-{index}-{action.id}",
                                                                class: "claude-flow-item",
                                                                "data-state": action.state.clone(),
                                                                if compact_step(action) {
                                                                    span { class: "work-service-title claude-muted-step",
                                                                        if group.len() == 1 { {tr(action.arguments["label"].as_str().unwrap_or("Анализирую запрос"))} }
                                                                        else { {tr("Анализирую запрос")} " · {group.len()}" }
                                                                    }
                                                                } else if matches!(action.tool.as_str(), "save_memory" | "save_memory_batch") && group.len() > 1 {
                                                                    details { class: "claude-inline-disclosure work-disclosure",
                                                                        summary { class: "claude-inline-summary",
                                                                            span { class: "claude-inline-title", {tr("Обновления памяти")} " · {group.len()}" }
                                                                            span { class: "work-caret claude-caret", icons::build_icon { name: "expand_more" } }
                                                                        }
                                                                        div { class: "claude-group-body work-reveal",
                                                                            for step in group.iter().copied() {
                                                                                ToolCard { key: "{step.id}", action: step.clone(), group_label: work_group(step).label() }
                                                                            }
                                                                        }
                                                                    }
                                                                } else if let Some(text) = model_summary(action) {
                                                                    ReasoningCard { text: text.to_owned(), phase: action.state.clone(), seconds: action.seconds }
                                                                } else if action.is_service_step() {
                                                                    ServiceStep { action: action.clone() }
                                                                } else {
                                                                    ToolCard { action: action.clone(), group_label: work_group(action).label() }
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
                        }
                    }
                }
            }
            if let Some((phase, label)) = status {
                div { class: "work-active-bar",
                    span { class: "work-state work-log-state", "data-state": phase, {tr(label)} }
                    if !overview.is_empty() {
                        span { class: "work-log-meta-pill", "{overview}" }
                    }
                    if let Some(control) = pause_control {
                        {
                            let paused = control.paused();
                            rsx! {
                                button {
                                    class: "work-pause-button",
                                    r#type: "button",
                                    title: if paused { tr("Продолжить задачу") } else { tr("Поставить на паузу") },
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
                                    span { if paused { {tr("Продолжить")} } else { {tr("Пауза")} } }
                                }
                            }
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
            if active && state.read().canvas_preview.as_ref().is_some_and(|(key,_)| *key==request_id) {
                button { class:"button action-canvas-link",
                    onclick: move |_| {
                        state::navigate(state, Screen::Canvas);
                        let mut app = state.write();
                        if app.screen == Screen::Canvas && !app.unsaved {
                            app.panel_docked = true;
                            app.watching_canvas = Some(request_id);
                        }
                    },
                    icons::build_icon { name:"edit_note" }
                    {tr("Пишу в Canvas")} " · " {tr("Открыть Canvas")}
                }
            }
            for action in actions.iter() {
            if action.state == "completed"
                && matches!(action.tool.as_str(), "create_canvas" | "update_canvas")
                && let Some(id) = action.output["result"]["id"].as_str().map(str::to_owned)
            {
                button {
                    class: "button action-canvas-link",
                    onclick: move |_| {
                        state.write().panel_docked = true;
                        state::navigate(state, Screen::Canvas);
                        let mut value = state.write();
                        if value.screen == Screen::Canvas {
                            value.watching_canvas = None; value.canvas_target = Some(id.clone());
                        }
                    },
                    icons::build_icon { name: "draw" }
                    {tr("Открыть Canvas")} " · " {action.output["result"]["title"].as_str().unwrap_or("Canvas")}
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
    let duration_label = if phase == "running" {
        if seconds > 0.05 {
            format!(
                "{} · {seconds:.1} {}",
                tr("Думает"),
                tr("с")
            )
        } else {
            tr("Думает…").to_owned()
        }
    } else if seconds > 0.05 {
        format!("{} {seconds:.1} {}", tr("Думал"), tr("с"))
    } else {
        tr("Мышление").to_owned()
    };
    rsx! {
        details {
            class: "reasoning-trace work-disclosure claude-thought-box",
            "data-state": phase.clone(),
            summary { class: "claude-thought-meta",
                span { class: "claude-inline-title", "{duration_label}" }
                span { class: "work-caret claude-caret", icons::build_icon { name: "expand_more" } }
            }
            div {
                class: "claude-expanded-body work-reasoning-body markdown work-reveal",
                div { dangerous_inner_html: markdown_html(&text) }
            }
        }
    }
}

#[component]
fn ServiceStep(action: Action) -> Element {
    let title = action.arguments["title"]
        .as_str()
        .or_else(|| action.arguments["label"].as_str())
        .unwrap_or_else(|| {
            task_history::title(&action.tool)
        });
    let detail = action.output["result"]
        .as_str()
        .filter(|text| !text.trim().is_empty());
    rsx! {
        details {
            class: "claude-inline-disclosure work-disclosure",
            "data-tool": action.tool.clone(),
            "data-state": action.state.clone(),
            summary { class: "claude-inline-summary",
                span { class: "claude-inline-title", {tr(title)} }
                if action.state != "completed" {
                    span { class: "work-timeline-status", "data-state": action.state.clone(), {tr(action.status_label())} }
                }
                if detail.is_some() || action.seconds > 0.0 {
                    span { class: "work-caret claude-caret", icons::build_icon { name: "expand_more" } }
                }
            }
            if detail.is_some() || action.seconds > 0.0 {
                div { class: "claude-expanded-body work-reveal",
                    if action.seconds > 0.0 {
                        small { class: "claude-duration", "{action.seconds:.1} " {tr("с")} }
                    }
                    if let Some(text) = detail {
                        p { "{text}" }
                    }
                }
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
    let display_title = match action.tool.as_str() {
        "search_memory" => "Память извлечена",
        "read_user_memory" => "Чтение памяти",
        "save_memory" | "save_memory_batch" => {
            "Память обновлена"
        }
        "delete_memory" => "Запись удалена",
        "search_chats" => "Поиск по чатам",
        "list_recent_chats" => "Список прошлых чатов",
        _ => action.arguments["label"]
            .as_str()
            .unwrap_or_else(|| {
                task_history::title(&action.tool)
            }),
    };
    rsx! {
        div { class: "agent-action-row",
            details {
                class: "agent-action claude-inline-disclosure work-disclosure",
                "data-tool": action.tool.clone(),
                "data-state": action.state.clone(),
                summary { class: "claude-inline-summary",
                    span { class: "claude-inline-title", {tr(display_title)} }
                    if can_open && let Some(path) = file.clone() {
                        button { class: "claude-inline-target work-file-link", r#type: "button", title: "Открыть {path} в редакторе проекта",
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
                        span {
                            class: "claude-inline-target",
                            "data-fade": subject.chars().count() > 42,
                            "{subject}"
                        }
                    } else {
                        span { class: "claude-inline-target", "{group_label}" }
                    }
                    if let Some(agent) = action.arguments["_agent"].as_str() {
                        span { class: "claude-inline-target", "{agent}" }
                    }
                    if action.state != "completed" {
                        span { class: "work-timeline-status", "data-state": action.state.clone(), {tr(action.status_label())} }
                    }
                    span { class: "work-caret claude-caret", icons::build_icon { name: "expand_more" } }
                }
                div { class: "action-details claude-expanded-body work-reveal",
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
                        div { class: "work-tool-result claude-tool-result",
                            pre { {result.as_str().map(str::to_owned).unwrap_or_else(|| serde_json::to_string_pretty(result).unwrap_or_default())} }
                        }
                    }
                    if !action.arguments.is_null() {
                        details { class: "themed-disclosure action-technical",
                            summary { {tr("Аргументы")} }
                            pre { {serde_json::to_string_pretty(&action.arguments).unwrap_or_default()} }
                        }
                    }
                    if action.seconds > 0.0 {
                        small { class: "work-tool-time", "{action.seconds:.1} " {tr("с")} }
                    }
                }
            }

        }
    }
}
