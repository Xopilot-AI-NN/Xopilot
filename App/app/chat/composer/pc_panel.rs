use std::path::Path;

use dioxus::prelude::*;

use crate::{
    app::{
        shared::{icons, popover},
        state::{self, AppState, Screen},
    },
    services::{self, pc_session::Session},
};

#[component]
pub(in crate::app::chat) fn PcPanel() -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut error = use_signal(String::new);
    let mut session =
        use_signal(|| None::<(Session, (String, String))>);
    let mut active = use_signal(|| false);
    let mut log = use_signal(Vec::<String>::new);
    use_drop(move || {
        if let Ok(value) = session.try_peek()
            && let Some((grant, _)) = value.as_ref()
        {
            grant.stop();
        }
    });
    use_effect(move || {
        let value = state.read();
        let close = value.pc_panel_chat.is_some()
            && (value.screen != Screen::Chat
                || value.pc_panel_chat != value.active);
        let grant = session.read().clone();
        if let Some((grant, scope)) = grant {
            if value.screen != Screen::Chat
                || project_scope(&value).as_ref()
                    != Some(&scope)
                || !value
                    .store
                    .as_ref()
                    .zip(value.active)
                    .is_some_and(|(store, chat)| {
                        grant.matches(store, chat)
                    })
            {
                grant.stop();
                active.set(false);
                session.set(None);
                log.set(Vec::new());
                error.set(String::new());
            } else if (!value.agent.enabled
                || super::image_prompt::model(&value)
                    .is_some())
                && grant.active()
            {
                grant.stop();
                active.set(false);
                log.set(grant.log());
            }
        }
        drop(value);
        if close {
            state.write().pc_panel_chat = None;
        }
    });
    use_resource(move || {
        let grant = session.read().clone();
        async move {
            let Some((grant, _)) = grant else {
                return;
            };
            loop {
                services::runtime::background(async {
                    tokio::time::sleep(
                        std::time::Duration::from_millis(
                            250,
                        ),
                    )
                    .await;
                })
                .await;
                let running = grant.active();
                if *active.peek() != running {
                    if !running {
                        grant.stop();
                    }
                    active.set(running);
                }
                let items = grant.log();
                if items != *log.peek() {
                    log.set(items);
                }
                if !running {
                    break;
                }
            }
        }
    });
    let (eligible, scope, hint) = {
        let value = state.read();
        if !cfg!(all(
            target_os = "linux",
            feature = "desktop"
        )) || value.pc_panel_chat.is_none()
            || value.pc_panel_chat != value.active
        {
            return rsx! {};
        }
        let scope = project_scope(&value);
        let allowed = can_enable(&value).is_ok();
        let running = *active.read();
        let hint = if running {
            "Отозвать доступ к папке проекта"
        } else if !value.agent.enabled {
            "Доступ к ПК доступен адаптивному агенту"
        } else if scope.is_none() {
            "Подключите папку проекта в рабочих пространствах"
        } else if !allowed {
            "Доступ можно включить в свободном чате с текстовой моделью"
        } else {
            "Разрешить чтение папки проекта в этом чате на 5 минут"
        };
        let eligible = scope.is_some() && allowed;
        (eligible, scope, hint)
    };
    let running = *active.read();
    let journal = log.read().join("\n");
    let mut close_panel = move || {
        state.write().pc_panel_chat = None;
        document::eval(
            "document.getElementById('chat-tools-toggle')?.focus({preventScroll:true});",
        );
    };
    rsx! {
        style { {include_str!("pc_panel.css")} }
        popover::build_popover {
            id: "pc-access-panel",
            anchor: "chat-tools-toggle",
            role: "dialog",
            label: "Управление ПК",
            onclose: move |_| close_panel(),
            section { class: "pc-session",
                header {
                    strong { "Разрешения и журнал ПК" }
                    button { class: "plain-icon", "aria-label": "Закрыть журнал ПК",
                        onclick: move |_| close_panel(),
                        icons::build_icon { name: "close" }
                    }
                }
                button { id: "pc-access-toggle", class: "pc-access-toggle", r#type: "button", role: "switch",
                    "aria-label": "Управление ПК", "aria-checked": running, title: hint,
                    disabled: !running && !eligible,
                    onclick: move |_| {
                        let previous = session.peek().clone();
                        if let Some((grant, _)) = previous.as_ref().filter(|(grant, _)| grant.active()) {
                            grant.stop();
                            log.set(grant.log());
                            active.set(false);
                            return;
                        }
                        let value = state.peek();
                        if can_enable(&value).is_err() { return; }
                        let (Some(chat), Some(store), Some(scope)) = (value.active, value.store.clone(), project_scope(&value)) else { return; };
                        drop(value);
                        let result = if let Some((grant, _)) = previous.as_ref().filter(|(grant, old)| old == &scope && grant.matches(&store, chat)) {
                            grant.renew()
                        } else {
                            Session::begin(store, chat, Path::new(&scope.1))
                        };
                        match result {
                            Ok(grant) => {
                                log.set(grant.log());
                                session.set(Some((grant, scope)));
                                active.set(true);
                                error.set(String::new());
                            }
                            Err(cause) => error.set(format!("{cause:#}")),
                        }
                    },
                    span { "Управление ПК" }
                    span { class: "pc-switch-track", "aria-hidden": "true" }
                    span { class: "pc-switch-state", if running { "Вкл" } else { "Выкл" } }
                }
                if !running && !eligible { p { class: "pc-access-hint", "{hint}" } }
                if !error.read().is_empty() { small { class: "pc-access-error", role: "alert", "{error}" } }
                if let Some((_, folder)) = scope {
                    p { "Папка проекта: {folder}" }
                    p { "Только чтение · текущий чат · до 5 минут. Вывод не отправляется модели." }
                }
                if !journal.is_empty() { pre { "{journal}" } }
                button { class: "button", onclick: move |_| state::navigate(state, Screen::Workspaces), "Настройки проекта" }
            }
        }
    }
}

fn project_scope(
    value: &AppState,
) -> Option<(String, String)> {
    let workspace = value.workspace.as_ref()?;
    let folder = workspace.folder.trim();
    (!folder.is_empty())
        .then(|| (workspace.id.clone(), folder.to_owned()))
}

fn can_enable(value: &AppState) -> anyhow::Result<()> {
    anyhow::ensure!(
        value.agent.enabled,
        "Включите адаптивный агент"
    );
    anyhow::ensure!(
        super::image_prompt::model(value).is_none(),
        "Сначала выключите генерацию изображений"
    );
    anyhow::ensure!(
        !value.changing_chat
            && !value.busy
            && !value.live_active
            && !value.uploading
            && value.message_queue.is_empty(),
        "Сначала завершите текущую работу чата"
    );
    Ok(())
}
