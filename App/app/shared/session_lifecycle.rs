// Описание: Снимок окна переживает пересоздание процесса; «Назад» не закрывает корневой WebView.
// Обычный возврат из фона сохраняет всю живую Dioxus-модель. SQLCipher нужен для другого случая:
// Android уже уничтожил процесс, и вместо него создан новый. Снимок не является кешем секретов ОС.
use crate::{
    app::state::{self, AppState, Screen},
    services::{self, ui_session::Session},
};
use dioxus::prelude::*;

/// Собирает только навигацию и прокрутку, не сериализуя пароли и незавершённые команды агента.
fn snapshot(value: &AppState) -> Session {
    Session {
        screen: value.screen,
        settings_section: value.settings_section,
        sidebar: value.sidebar_open(),
        panel_docked: value.panel_docked,
        workspace_view: value.workspace_view,
        history: value.dialog_history.clone(),
        scrolls: value.session_scrolls.clone(),
        chat_scroll: value.chat_scroll,
    }
}

/// Сохраняет снимок и актуальный черновик вне потока интерфейса.
async fn persist(state: Signal<AppState>) {
    let (store, session, active, draft) = {
        let value = state.peek();
        (
            value.store.clone(),
            snapshot(&value),
            value.active,
            value.draft.clone(),
        )
    };
    if let Some(store) = store {
        let result =
            services::runtime::blocking(move || {
                services::ui_session::save(
                    &store, &session, active, &draft,
                )
            })
            .await;
        state::report(state, result);
    }
}

/// Синхронно сбрасывает несохранённый черновик и снимок навигации перед закрытием окна.
/// Захватывает mutex `Store`, дожидаясь завершения уже начатых фоновых записей.
#[cfg(all(
    feature = "desktop",
    not(target_os = "android")
))]
pub(crate) fn flush_on_close(state: Signal<AppState>) {
    let (store, ready, session, active, draft) = {
        let value = state.peek();
        (
            value.store.clone(),
            value.ready,
            snapshot(&value),
            value.active,
            value.draft.clone(),
        )
    };
    let Some(store) = store else {
        return;
    };
    if let Err(error) = store.with(|db| {
        if let Some(id) = active {
            services::drafts::write_draft_if_changed(
                db, id, &draft,
            )?;
        }
        if ready {
            let session_changed =
                match db.get_setting("ui_session_v1")? {
                    Some(raw) => serde_json::from_str::<
                        Session,
                    >(&raw)
                    .map(|saved| saved != session)
                    .unwrap_or(false),
                    None => session != Session::default(),
                };
            if session_changed {
                db.set_setting(
                    "ui_session_v1",
                    &serde_json::to_string(&session)?,
                )?;
            }
        }
        Ok(())
    }) {
        tracing::warn!(
            %error,
            "Не удалось сохранить состояние перед закрытием окна"
        );
    }
}

#[derive(serde::Deserialize)]
struct LifecycleEvent {
    kind: String,
    #[cfg(target_os = "android")]
    edge: Option<super::android_drawer::Edge>,
    #[serde(default)]
    scrolls: std::collections::HashMap<String, f64>,
    #[serde(default)]
    chat_scroll: f64,
}

/// Меню можно открывать жестом только в готовом чате без перекрывающих окон.
#[cfg(target_os = "android")]
fn can_open_drawer(value: &AppState) -> bool {
    value.ready
        && value.store.is_some()
        && value.screen == Screen::Chat
        && !value.sidebar_open()
        && value.pending_screen.is_none()
        && value.pending_section.is_none()
}

/// Фиксирует навигацию при изменении и немедленно при уходе приложения в фон.
/// Короткий debounce объединяет несколько изменений одного перехода; visibilitychange
/// не ждёт этого таймера и отдельно сохраняет самый свежий черновик перед остановкой UI.
#[component]
pub fn build_session_lifecycle() -> Element {
    let mut state = use_context::<Signal<AppState>>();
    #[cfg(target_os = "android")]
    let webview = {
        use dioxus::mobile::wry::WebViewExtAndroid;
        dioxus::mobile::use_window().webview.handle()
    };
    let navigation = use_memo(move || {
        let value = state.read();
        (value.ready, snapshot(&value))
    });
    let _writer = use_resource(move || {
        let (ready, _) = navigation.read().clone();
        async move {
            if ready {
                services::runtime::background(async {
                    tokio::time::sleep(
                        std::time::Duration::from_millis(
                            150,
                        ),
                    )
                    .await
                })
                .await;
                persist(state).await;
            }
        }
    });
    use_future(move || async move {
        let mut bridge = document::eval(concat!(
            include_str!("../menu/drawer_swipe.js"),
            "\n",
            include_str!("session_lifecycle.js"),
        ));
        while let Ok(event) =
            bridge.recv::<LifecycleEvent>().await
        {
            if event.kind == "drawer_edge" {
                #[cfg(target_os = "android")]
                super::android_drawer::set_edge(
                    webview,
                    event.edge.filter(|_| {
                        can_open_drawer(&state.peek())
                    }),
                );
                continue;
            }
            if event.kind == "open_drawer" {
                #[cfg(target_os = "android")]
                if can_open_drawer(&state.peek()) {
                    state.peek().set_sidebar(true);
                }
                // У жеста нет снимка прокрутки. Оставляем текущую позицию чата.
                continue;
            }
            if event.kind == "close_drawer" {
                #[cfg(target_os = "android")]
                if state.peek().sidebar_open() {
                    state.peek().set_sidebar(false);
                }
                continue;
            }
            {
                let mut value = state.write();
                value.session_scrolls = event.scrolls;
                value.chat_scroll = event.chat_scroll;
            }
            if event.kind == "back" {
                let value = state.peek();
                let approval = value.approval.is_some();
                let pending =
                    value.pending_screen.is_some()
                        || value.pending_section.is_some();
                let root = value.screen == Screen::Chat
                    && !value.sidebar_open();
                let drawer = value.sidebar_open();
                let section = value.screen
                    == Screen::Settings
                    && value.settings_section.is_some();
                drop(value);
                if pending {
                    state.write().pending_screen = None;
                    state.write().pending_section = None;
                } else if drawer {
                    state.peek().set_sidebar(false);
                } else if section {
                    state::select_settings_section(
                        state, None,
                    );
                } else if !root {
                    state::dismiss(state);
                } else if approval {
                    state::answer_action(state, false);
                } else {
                    persist(state).await;
                    #[cfg(target_os = "android")]
                    state::report(state, services::android::move_to_background());
                }
            } else if event.kind == "background" {
                persist(state).await;
            }
        }
    });
    rsx! {}
}
