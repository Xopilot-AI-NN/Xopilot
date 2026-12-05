use std::path::PathBuf;

use dioxus::prelude::*;

use crate::{
    app::{
        shared::icons,
        state::{AppState, Screen},
    },
    services::{self, pc_session::Session},
};

#[component]
pub(super) fn PcPanel() -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut folder = use_signal(String::new);
    let mut error = use_signal(String::new);
    let mut session = use_signal(|| None::<Session>);

    let mut active = use_signal(|| false);
    let mut log = use_signal(Vec::<String>::new);
    use_drop(move || {
        if let Ok(value) = session.try_peek()
            && let Some(grant) = value.as_ref()
        {
            grant.stop();
        }
    });
    use_effect(move || {
        let close_panel = {
            let value = state.read();
            value.pc_panel_chat.is_some()
                && (value.screen != Screen::Chat
                    || value.pc_panel_chat != value.active)
        };
        if close_panel {
            state.write().pc_panel_chat = None;
        }
        let value = state.read();
        let grant = session.read().clone();
        if let Some(grant) = grant
            && (value.screen != Screen::Chat
                || !value
                    .store
                    .as_ref()
                    .zip(value.active)
                    .is_some_and(|(store, chat)| {
                        grant.matches(store, chat)
                    }))
        {
            grant.stop();
            active.set(false);
            log.set(Vec::new());
            session.set(None);
        }
    });
    use_resource(move || {
        let grant = session.read().clone();
        async move {
            let Some(grant) = grant else {
                return;
            };
            loop {
                services::runtime::background(async {
                    tokio::time::sleep(
                        std::time::Duration::from_millis(
                            250,
                        ),
                    )
                    .await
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
    let running = *active.read();
    let busy = state.read().busy;
    let open = {
        let value = state.read();
        value.screen == Screen::Chat
            && value.active.is_some()
            && value.pc_panel_chat == value.active
    };
    if !open && !running {
        return rsx! {};
    }
    let linux =
        cfg!(all(target_os = "linux", feature = "desktop"));
    #[cfg(all(target_os = "linux", feature = "desktop"))]
    let picker = rsx! { button { class:"button", disabled:busy, onclick: move |_| choose_folder(folder), "Обзор…" } };
    #[cfg(not(all(
        target_os = "linux",
        feature = "desktop"
    )))]
    let picker = rsx! {};
    let journal = log.read().join("\n");
    rsx! {
        style { {include_str!("pc_panel.css")} }
        section { class: "pc-session", "aria-label": "Доступ к папке", "data-active": running,
            div { class: "pc-session-bar",
                if open {
                    button { class: "plain-icon", "aria-label": "Свернуть доступ к папке",
                        onclick: move |_| state.write().pc_panel_chat = None,
                        icons::build_icon { name: "close" }
                    }
                }
                if running {
                    small { "Доступ к папке активен" }
                    button { class: "button danger", "aria-label": "Стоп: управление ПК", onclick: move |_| {
                        if let Some(grant) = session.peek().as_ref() { grant.stop(); log.set(grant.log()); }
                        active.set(false);
                    }, "Стоп" }
                }
            }
            if open {
                div { id:"pc-session-details", class: "pc-session-details",
                    if !linux {
                        p { "Изолированные команды доступны только на Linux Desktop." }
                    } else {
                        strong { "Доступ к папке" }
                        div { class:"pc-session-rights", span {"Только чтение"} span {"Текущий чат"} span {"5 минут"} }
                        p { class:"pc-session-description", "ИИ может узнать путь, размер и список файлов выбранной папки. Результаты видны в локальном журнале." }
                        if running {
                            if let Some(grant) = session.read().as_ref() { p { class:"pc-session-folder", "{grant.root().display()}" } }
                        } else {
                            label { r#for: "pc-session-folder", "Рабочая папка" }
                            div { class: "pc-session-picker",
                                input {
                                    id: "pc-session-folder", "aria-label": "Папка для управления ПК",
                                    placeholder: "/home/…/project", value: "{folder}", disabled: busy,
                                    oninput: move |event| {
                                        folder.set(event.value());
                                        error.set(String::new());
                                    },
                                }
                                {picker}
                            }
                            div { class:"pc-session-actions",
                            button { class: "button primary", disabled: busy || folder.read().trim().is_empty(),
                                onclick: move |_| {
                                    let (chat, store) = {
                                        let value = state.peek();
                                        if super::image_prompt::model(&value).is_some() {
                                            error.set("Выключите режим генерации изображений перед запуском команд ПК".into()); return;
                                        }
                                        if value.busy || value.live_active || value.uploading || !value.message_queue.is_empty() {
                                            error.set("Сначала завершите текущую работу чата".into()); return;
                                        }
                                        let (Some(chat), Some(store)) = (value.active, value.store.clone()) else { error.set("Откройте чат".into()); return; };
                                        (chat, store)
                                    };
                                    let folder = PathBuf::from(folder.peek().trim());
                                    match Session::begin(store, chat, &folder) {
                                        Ok(grant) => { log.set(grant.log()); session.set(Some(grant)); active.set(true); error.set(String::new()); }
                                        Err(cause) => error.set(format!("{cause:#}")),
                                    }
                                }, "Разрешить команды на 5 минут"
                            }
                            }
                        }
                    }
                    if !error.read().is_empty() { p { role:"alert", "{error}" } }
                    if !log.read().is_empty() {
                        details { class: "themed-disclosure pc-session-journal", open: true,
                            summary { "Локальный журнал действий" }
                            pre { "{journal}" }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(all(target_os = "linux", feature = "desktop"))]
fn choose_folder(mut folder: Signal<String>) {
    use dioxus::desktop::wry::WebViewExtUnix;
    use gtk::prelude::*;
    let parent = try_consume_context::<
        dioxus::desktop::DesktopContext,
    >()
    .and_then(|desktop| {
        desktop.webview.webview().toplevel()
    })
    .and_downcast::<gtk::Window>();
    spawn(async move {
        let chooser = gtk::FileChooserNative::new(
            Some("Рабочая папка для Xopilot"),
            parent.as_ref(),
            gtk::FileChooserAction::SelectFolder,
            Some("Выбрать"),
            Some("Отмена"),
        );
        if chooser.run_future().await
            == gtk::ResponseType::Accept
            && let Some(path) = chooser.filename()
            && let Some(path) = path.to_str()
        {
            folder.set(path.to_owned());
        }
        chooser.destroy();
    });
}
