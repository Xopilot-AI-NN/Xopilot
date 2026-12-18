// Компактная карточка команды адаптивного агента в ленте переписки.
use crate::app::i18n::tr;
use crate::app::state::{
    AppState, TeamMemberState, TeamState,
};
use dioxus::prelude::*;

fn state_marker(state: &str) -> &'static str {
    match state {
        "completed" => "✓",
        "running" => "◉",
        "failed" | "interrupted" => "✕",
        _ => "◌",
    }
}

fn state_label(state: &str) -> &'static str {
    match state {
        "completed" => "Завершён",
        "running" => "Выполняет работу",
        "failed" => "Ошибка",
        "interrupted" => "Остановлен",
        "skipped" => "Пропущен",
        _ => "Ожидает",
    }
}

fn coordinator_subtitle(team: &TeamState) -> String {
    if team.done {
        team.summary.clone().unwrap_or_else(|| {
            "Координатор · завершено".into()
        })
    } else if team.active_count() > 0 {
        format!(
            "Координатор · в работе: {}",
            team.active_count()
        )
    } else if team.summary.is_some() {
        "Координатор · выполняет задачу".into()
    } else {
        "Координатор · ожидает специалистов".into()
    }
}

fn count_summary(team: &TeamState) -> String {
    let total = team.members.len();
    let active = team.active_count();
    let done = team
        .members
        .iter()
        .filter(|m| m.state == "completed")
        .count();
    if team.done {
        format!("Специалистов: {total} · готово: {done}")
    } else if active > 0 {
        format!(
            "Специалистов: {total} · работают: {active}"
        )
    } else {
        format!("Специалистов: {total}")
    }
}

fn member_status_text(member: &TeamMemberState) -> String {
    if !member.detail.trim().is_empty() {
        format!(
            "{} · {}",
            state_label(&member.state),
            member.detail.trim()
        )
    } else {
        state_label(&member.state).into()
    }
}

#[component]
pub fn build_team_card(team: TeamState) -> Element {
    let state = use_context::<Signal<AppState>>();
    let mut expanded = use_signal(|| false);
    if team.members.is_empty() {
        return rsx! {};
    }
    let busy = use_memo(move || state.read().busy);
    let active_run = !team.done && busy();
    let subtitle = coordinator_subtitle(&team);
    let counts = count_summary(&team);
    let details_open = *expanded.read();
    rsx! {

        section {
            class: "team-card",
            role: "status",
            "aria-label": "Команда адаптивного агента",
            div { class: "team-card-header",
                div { class: "team-card-title",
                    span { class: "team-member-marker",
                        if team.done { "✓" } else { "◌" }
                    }
                    strong { {tr("Адаптивный агент")} }
                    span { class: "team-card-subtitle", "{subtitle}" }
                    span { class: "team-card-meta", "· {counts}" }
                }
                div { class: "team-card-actions",
                    button {
                        class: "team-card-stop",
                        r#type: "button",
                        "aria-expanded": details_open,
                        onclick: move |_| expanded.toggle(),
                        if details_open { "Скрыть" } else { "Подробнее" }
                    }
                    if active_run {
                        button {
                            class: "team-card-stop team-card-stop-danger",
                            r#type: "button",
                            onclick: move |_| {
                                let app = state.read();
                                if let Some(control) = app.agent_control.as_ref() {
                                    control.cancel_team();
                                }
                                if let Some(token) = app.cancelled.as_ref() {
                                    token.cancel();
                                }
                            },
                            {tr("Остановить")}
                        }
                    }
                }
            }
            if details_open {
                div { class: "team-card-details",
                    for (index, member) in team.members.iter().enumerate() {
                        div {
                            key: "detail-{index}",
                            class: "team-member-detail",
                            div { class: "team-member-detail-head",
                                div { class: "team-member-row", "data-state": member.state.clone(),
                                    span { class: "team-member-marker", "{state_marker(&member.state)}" }
                                    strong { class: "team-member-role", "{member.role}" }
                                }
                                div { class: "team-member-head-actions",
                                    span {
                                        class: "team-member-status-pill",
                                        "data-state": member.state.clone(),
                                        "{state_label(&member.state)}"
                                    }
                                    if active_run && member.state == "running" {
                                        button {
                                            class: "team-card-stop team-card-stop-danger",
                                            r#type: "button",
                                            onclick: move |_| {
                                                if let Some(control) = state.read().agent_control.as_ref() {
                                                    control.cancel_specialist(index);
                                                }
                                            },
                                            {tr("Остановить")}
                                        }
                                    }
                                }
                            }
                            if !member.task.trim().is_empty() {
                                p { class: "team-member-task", "{member.task}" }
                            }
                            if !member.detail.trim().is_empty() {
                                p { class: "team-member-result", "{member_status_text(member)}" }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        coordinator_subtitle, count_summary,
        member_status_text, state_label, state_marker,
    };
    use crate::app::state::{TeamMemberState, TeamState};

    #[test]
    fn maps_member_states_to_honest_labels_and_markers() {
        assert_eq!(state_marker("completed"), "✓");
        assert_eq!(state_marker("running"), "◉");
        assert_eq!(state_marker("failed"), "✕");
        assert_eq!(state_marker("interrupted"), "✕");
        assert_eq!(state_marker("pending"), "◌");
        assert_eq!(state_label("skipped"), "Пропущен");
        assert_eq!(
            state_label("running"),
            "Выполняет работу"
        );
    }

    #[test]
    fn summarizes_active_and_completed_members_without_fake_percents()
     {
        let team = TeamState {
            members: vec![
                TeamMemberState {
                    role: "Архитектор".into(),
                    task: "Изучить схему".into(),
                    state: "completed".into(),
                    detail: String::new(),
                },
                TeamMemberState {
                    role: "Тестировщик".into(),
                    task: "Проверить тесты".into(),
                    state: "running".into(),
                    detail: "Запускает".into(),
                },
            ],
            summary: None,
            done: false,
        };
        assert_eq!(
            coordinator_subtitle(&team),
            "Координатор · в работе: 1"
        );
        assert_eq!(
            count_summary(&team),
            "Специалистов: 2 · работают: 1"
        );
        assert_eq!(
            member_status_text(&team.members[1]),
            "Выполняет работу · Запускает"
        );
        assert!(!count_summary(&team).contains('%'));
    }
}
