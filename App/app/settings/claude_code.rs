use crate::{
    app::{i18n::tr, shared::icons, state::AppState},
    services::{
        claude_code::{self, Action, Status},
        runtime::background,
    },
};
use dioxus::prelude::*;

#[component]
pub(super) fn ClaudeCodeSection() -> Element {
    let state = use_context::<Signal<AppState>>();
    let app = state.read();
    let folder = app
        .workspace
        .as_ref()
        .map(|ws| ws.folder.clone())
        .filter(|path| !path.is_empty());
    let mut attempt = use_signal(|| 0u64);
    let mut waiting = use_signal(|| false);
    let mut pending = use_signal(|| false);
    let mut status = use_signal(|| None::<Status>);
    let mut notice = use_signal(|| "");
    let busy = *pending.read();
    let connected =
        *status.read() == Some(Status::Connected);
    let launch = move |action| {
        if *pending.peek() {
            return;
        }
        let root = folder.clone().map(Into::into);
        pending.set(true);
        notice.set("");
        spawn(async move {
            let result = background(claude_code::run(
                action,
                root.clone(),
            ))
            .await;
            pending.set(false);
            match result {
                Ok(Status::Launched) => {
                    if action == Action::Login {
                        status.set(None);
                        attempt += 1;
                        let current = *attempt.peek();
                        waiting.set(true);
                        notice.set("Завершите вход в Claude Code. Подключение проверится автоматически.");
                        for _ in 0..30 {
                            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                            if !*waiting.peek()
                                || *attempt.peek()
                                    != current
                            {
                                return;
                            }
                            let result = background(
                                claude_code::run(
                                    Action::Check,
                                    root.clone(),
                                ),
                            )
                            .await;
                            if !*waiting.peek()
                                || *attempt.peek()
                                    != current
                            {
                                return;
                            }
                            match result {
                                Ok(Status::SignedOut) => continue,
                                Ok(value) => {
                                    status.set(Some(value));
                                    notice.set("");
                                }
                                Err(_) => notice.set("Не удалось проверить вход. Повторите проверку."),
                            }
                            waiting.set(false);
                            return;
                        }
                        waiting.set(false);
                        notice.set("Вход пока не подтверждён. Проверьте подключение после входа.");
                    } else {
                        notice.set("Claude Code открыт в отдельном терминале.");
                    }
                }
                Ok(value) => status.set(Some(value)),
                Err(_) => {
                    status.set(None);
                    notice.set("Не удалось запустить Claude Code. Проверьте установку CLI, терминал и папку проекта.");
                }
            }
        });
    };
    let mut initial = launch.clone();
    use_effect(move || initial(Action::Check));
    let mut check = launch.clone();
    let mut login = launch.clone();
    let mut start = launch;
    rsx! {
        section { class: "api-card claude-code", "aria-label": "Claude Code",
            div { class: "api-header-row",
                div { class: "api-title-group",
                    span { class: "api-title-badge", icons::build_icon { name: "code" } }
                    h2 { "Claude Code" }
                }
                if connected {
                    span { class: "api-codex-badge", {tr("Подключено")} }
                }
            }
            p { class: "api-subtitle",
                {tr("Вход и работа с проектом проходят в официальном CLI. Xopilot не хранит токены Claude Code.")}
            }
            div { class: "api-header-row",
                if waiting() {
                    button { class: "button", r#type: "button",
                        onclick: move |_| { waiting.set(false); notice.set(""); },
                        "Прекратить ожидание"
                    }
                } else {
                    button { class: "button", r#type: "button", disabled: busy,
                        onclick: move |_| check(Action::Check),
                        {tr("Проверить Claude Code")}
                    }
                    if connected {
                        if let Some(ws) = app.workspace.as_ref().filter(|ws| !ws.folder.is_empty()) {
                            button { class: "button primary", r#type: "button", disabled: busy || app.workspace_locked() || app.workspace_unsaved,
                                title: "{ws.folder}",
                                onclick: move |_| start(Action::Start),
                                {tr("Открыть в Claude Code")}, " · {ws.name}"
                            }
                        } else {
                            small { {tr("Для запуска выберите проект с локальной папкой.")} }
                        }
                    } else if *status.read() != Some(Status::Missing) {
                        button { class: "button primary", r#type: "button", disabled: busy,
                            onclick: move |_| login(Action::Login),
                            {tr("Войти в Claude Code")}
                        }
                    }
                }
            }
            div { role: "status", class: "api-subtitle",
                if busy { {tr("Подождите…")} }
                else if *status.read() == Some(Status::Missing) {
                    {tr("Установите официальный Claude Code в ~/.local/bin или системный каталог.")}
                } else if *status.read() == Some(Status::SignedOut) {
                    {tr("В Claude Code не выполнен вход.")}
                } else { {tr(*notice.read())} }
            }
        }
    }
}
