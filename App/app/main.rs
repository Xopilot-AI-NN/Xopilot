// Файл: App/app/main.rs
// Разработчик: DenBroLiik
// Описание: Окно собирается из меню, чата, строки ввода и страниц настроек.
use super::{
    chat, menu,
    state::{self, AppState},
    theme::palette,
};
use crate::{
    app::{dialogs, shared::icons},
    services,
};
use dioxus::prelude::*;

#[cfg(all(
    feature = "desktop",
    not(target_os = "android")
))]
#[path = "shared/pet.rs"]
pub(crate) mod pet;

const FONT: &str = super::shared::static_assets::FONT;

#[cfg(all(target_os = "linux", feature = "desktop"))]
fn configure_live_capture(
    window: &dioxus::desktop::DesktopContext,
) {
    use dioxus::desktop::wry::WebViewExtUnix;
    use gtk::prelude::*;
    use webkit2gtk::{
        PermissionRequestExt, SettingsExt,
        UserMediaPermissionRequestExt, WebViewExt,
    };

    let webview = window.webview.webview();
    if let Some(settings) = WebViewExt::settings(&webview) {
        settings.set_enable_media_stream(true);
    }
    webview.connect_permission_request(|view, request| {
        let Some(media) = request.downcast_ref::<webkit2gtk::UserMediaPermissionRequest>() else {
            return false;
        };
        // Linux Live использует ALSA для звука; WebView получает только видео и только по разрешению.
        if media.is_for_audio_device() || !view.uri().is_some_and(|uri| uri.starts_with("dioxus://index.html/")) {
            request.deny();
            return true;
        }
        let Some(parent) = view.toplevel().and_downcast::<gtk::Window>() else {
            request.deny();
            return true;
        };
        let dialog = gtk::MessageDialog::new(
            Some(&parent),
            gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
            gtk::MessageType::Question,
            gtk::ButtonsType::YesNo,
            "Разрешить Xopilot захват камеры или экрана для Live?",
        );
        dialog.set_default_response(gtk::ResponseType::No);
        let request = request.clone();
        dialog.connect_response(move |dialog, response| {
            if response == gtk::ResponseType::Yes { request.allow(); } else { request.deny(); }
            dialog.close();
        });
        dialog.show();
        true
    });
}

/// Инициализирует приложение и фоновое сохранение черновика.
#[component]
pub fn build_app_ui() -> Element {
    #[cfg(all(target_os = "linux", feature = "desktop"))]
    use_hook(|| {
        configure_live_capture(&dioxus::desktop::window())
    });

    let state = use_context_provider(|| {
        Signal::new_in_scope(
            AppState {
                theme: "light".into(),
                ..Default::default()
            },
            dioxus::core::ScopeId::ROOT,
        )
    });
    use_future(move || async move {
        state::initialize(state).await;
    });
    let draft_revision = use_hook(|| {
        std::sync::Arc::new(
            std::sync::atomic::AtomicU64::new(0),
        )
    });
    let draft_to_save = use_memo(move || {
        let value = state.read();
        (
            value.session_revision,
            value.active,
            value.draft.clone(),
        )
    });
    // Отменяем ожидание предыдущего черновика, когда пользователь продолжает ввод.
    let writer_revision = draft_revision.clone();
    let _draft_writer = use_resource(move || {
        use std::sync::atomic::Ordering;
        let revision = writer_revision
            .fetch_add(1, Ordering::SeqCst)
            + 1;
        let current_revision = writer_revision.clone();
        let (_session, active, draft) =
            draft_to_save.read().clone();
        let store = state.peek().store.clone();
        async move {
            if let (Some(store), Some(id)) = (store, active)
            {
                let result = services::runtime::background(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                    store
                        .run(move |db| {
                            if current_revision.load(Ordering::SeqCst) == revision {
                                services::drafts::write_draft_if_changed(db, id, &draft)?;
                            }
                            Ok(())
                        })
                        .await
                })
                .await;
                state::report(state, result);
            }
        }
    });
    #[cfg(all(
        feature = "desktop",
        not(target_os = "android")
    ))]
    {
        let flush_revision = draft_revision.clone();
        dioxus::desktop::use_wry_event_handler(
            move |event, _| {
                use dioxus::desktop::{
                    WindowEvent, tao::event::Event,
                };
                if matches!(
                    event,
                    Event::WindowEvent {
                        event: WindowEvent::CloseRequested
                            | WindowEvent::Destroyed,
                        ..
                    } | Event::LoopDestroyed
                ) {
                    flush_revision.fetch_add(
                        1,
                        std::sync::atomic::Ordering::SeqCst,
                    );
                    super::shared::session_lifecycle::flush_on_close(state);
                }
            },
        );
    }
    let session_revision =
        use_memo(move || state.read().session_revision)();
    rsx! {
        self::build_window {
            key: "{session_revision}",
        }

        super::shared::static_assets::build_static_assets {}
    }
}

/// Компоновка отдельно от инициализации: её можно проверить на тестовой базе.
#[component]
pub fn build_window() -> Element {
    #[cfg(all(
        feature = "desktop",
        not(target_os = "android")
    ))]
    use_context_provider(pet::PetContext::new);
    let mut state = use_context::<Signal<AppState>>();
    let (
        theme,
        ready,
        has_store,
        error,
        notice,
        pending_screen,
        pending_section,
        approval,
        outside_chat,
    ) = use_memo(move || {
        let value = state.read();
        let has_store = value.store.is_some();
        (
            value.theme.clone(),
            value.ready,
            has_store,
            (!has_store)
                .then(|| value.error.clone())
                .flatten(),
            (!has_store)
                .then(|| value.notice.clone())
                .flatten(),
            value.pending_screen,
            value.pending_section,
            value.approval.as_ref().map(|approval| {
                (
                    approval.title.clone(),
                    approval.details.clone(),
                )
            }),
            value.screen != state::Screen::Chat,
        )
    })();
    let approval_open = approval.is_some();
    use_effect(use_reactive(
        (&theme, &ready, &has_store),
        |(_, ready, has_store)| {
            if !ready || !has_store {
                return;
            }
            spawn(async move {
                let color = document::eval(r#"
                const app = document.querySelector('.app[data-ready=true]');
                if (!app) return null;
                const background = getComputedStyle(app).backgroundColor;
                const rgb = background.match(/^rgb\((\d+),\s*(\d+),\s*(\d+)\)$/);
                if (!rgb) return null;
                const color = rgb.slice(1).map(Number);
                const hex = '#' + color.map(value => value.toString(16).padStart(2, '0')).join('');
                document.documentElement.style.setProperty('--xopilot-startup-bg', hex);
                const system = app.dataset.theme === 'system';
                const key = app.dataset.devTest === 'true' ? 'xopilot-dev-test-startup-color' : 'xopilot-startup-color';
                try {
                    if (system) localStorage.removeItem(key);
                    else localStorage.setItem(key, hex);
                } catch (_) {}
                return system ? -1 : (color[0] << 16) | (color[1] << 8) | color[2];
            "#).await;
                #[cfg(target_os = "android")]
            if let Ok(value) = color
                && let Some(color) = value.as_i64()
                && let Err(error) = services::android::cache_startup_color(color as i32)
            {
                tracing::debug!("{error:#}");
            }
                #[cfg(not(target_os = "android"))]
                let _ = color;
            });
        },
    ));
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    let workspace = use_memo(move || {
        state
            .read()
            .workspace
            .as_ref()
            .filter(|project| !project.folder.is_empty())
            .cloned()
    })();
    use_effect(use_reactive(
        (&ready, &has_store),
        move |(ready, has_store)| {
            if ready && has_store {
                spawn(async move {
                    let result = document::eval("await document.fonts.ready; await new Promise(requestAnimationFrame); return performance.now();").await;
                    if let Ok(value) = result {
                        tracing::info!(
                            web_ready_ms = value.as_f64(),
                            "Интерфейс готов"
                        );
                    }
                    #[cfg(target_os = "android")]
                    if let Err(error) = services::android::report_fully_drawn() {
                        tracing::debug!("{error:#}");
                    }
                });
            }
        },
    ));
    use_effect(use_reactive(
        (&pending_screen, &pending_section, &approval_open),
        move |(screen, section, approval)| {
            if screen.is_some()
                || section.is_some()
                || approval
            {
                document::eval(include_str!(
                    "shared/dialog_focus.js"
                ));
            }
        },
    ));
    #[cfg(all(
        feature = "desktop",
        not(target_os = "android")
    ))]
    let pet = rsx! {
        pet::build_pet {
            ready: ready && has_store,
            active: ready && !outside_chat && !approval_open && pending_screen.is_none() && pending_section.is_none(),
        }
    };
    #[cfg(not(all(
        feature = "desktop",
        not(target_os = "android")
    )))]
    let pet = rsx! {};
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    let main_content = rsx! {
        super::workspace::workbench::WorkspaceFrame {
            workspace,
            chat::chat::build_chat {}
            {pet}
        }
    };
    #[cfg(not(any(
        target_os = "linux",
        target_os = "windows"
    )))]
    let main_content =
        rsx! { chat::chat::build_chat {} {pet} };
    rsx! {
        document::Title {
            "Xopilot"
        }
        self::build_mobile_layout {
        }
        super::shared::notification_lifetime::build_notification_lifetime {
        }
        super::shared::session_lifecycle::build_session_lifecycle {
        }
        style {
            {
                format!(
                    "@font-face{{font-family:GoogleSans;src:url('{FONT}')}}@font-face{{font-family:MaterialIcons;src:url('{}')}}{}",
                    icons::FONT,
                    palette::STYLES,
                )
            }
        }
        document::Link {
            rel: "icon",
            href: super::shared::static_assets::ICON,
        }
        div {
            class: "app",
            "data-theme": theme,
            "data-platform": if cfg!(target_os = "android") { "android" } else { "desktop" },
            "data-ready": ready.to_string(),
            "data-dev-test": cfg!(feature = "dev-test").to_string(),
            if ready && !has_store {
                div {
                    class: "empty",
                    icons::build_icon {
                        name: "lock_outline",
                    }
                    h1 {
                        "История недоступна"
                    }
                    p {
                        "Проверьте системное хранилище ключей. Данные не перезаписывались."
                    }
                    button {
                        class: "button",
                        onclick: move |_| {
                            state.write().ready = false;
                            spawn(async move {
                                state::initialize(state).await;
                            });
                        },
                        "Повторить"
                    }
                }
            } else {
                div {
                    class: "layout",
                    inert: if ready { None } else { Some("") },
                    "aria-busy": (!ready).to_string(),
                    menu::menu::build_menu {
                    }
                    main {
                        class: "main",
                        {main_content}
                    }
                    menu::menu::build_menu_overlay {
                    }
                }
                dialogs::build_overlay {
                }
                chat::edit_chat::ChatEditOverlay {}
                if outside_chat {
                    aside {
                        class: "activity-corner",
                        "aria-label": "Уведомления приложения",
                        super::shared::activity_dock::build_activity_dock {}
                    }
                }
            }
            if !has_store {
                if let Some(error) = error {
                    div {
                        class: "snackbar error",
                        role: "alert",
                        span {
                            "{error}"
                        }
                        button {
                            class: "plain-icon",
                            title: "Закрыть сообщение",
                            onclick: move |_| state.write().error = None,
                            icons::build_icon {
                                name: "close",
                            }
                        }
                    }
                } else if let Some(notice) = notice {
                    div {
                        class: "snackbar",
                        role: "status",
                        span {
                            "{notice}"
                        }
                        button {
                            class: "plain-icon",
                            title: "Закрыть сообщение",
                            onclick: move |_| state.write().notice = None,
                            icons::build_icon {
                                name: "close",
                            }
                        }
                    }
                }
            }
            if pending_screen.is_some() || pending_section.is_some() {
                div {
                    class: "modal-backdrop confirmation-backdrop",
                    section {
                        class: "confirmation",
                        role: "alertdialog",
                        "aria-modal": "true",
                        "aria-label": "Несохранённые изменения",
                        tabindex: -1,
                        onkeydown: move |event| {
                            if event.key() == Key::Escape {
                                event.stop_propagation();
                                state.write().pending_screen = None;
                                state.write().pending_section = None;
                            }
                        },
                        h2 {
                            "Отбросить изменения?"
                        }
                        p {
                            "В форме есть несохранённые изменения."
                        }
                        div {
                            class: "row dialog-actions",
                            button {
                                class: "button",
                                onclick: move |_| {
                                    state.write().pending_screen = None;
                                    state.write().pending_section = None;
                                    document::eval(include_str!("shared/dialog_focus.js"));
                                },
                                "Остаться"
                            }
                            button {
                                class: "button danger",
                                onclick: move |_| state::discard_pending(state),
                                "Отбросить и перейти"
                            }
                        }
                    }
                }
            }
            if let Some((title, details)) = approval {
                div {
                    class: "modal-backdrop confirmation-backdrop",
                    section {
                        class: "confirmation agent-approval",
                        role: "alertdialog",
                        "aria-modal": "true",
                        "aria-label": "Подтверждение действия агента",
                        tabindex: -1,
                        onkeydown: move |event: KeyboardEvent| {
                            if event.key() == Key::Escape {
                                event.stop_propagation();
                                state::answer_action(state, false);
                            }
                        },
                        h2 {
                            "{title}"
                        }
                        pre {
                            class: "approval-details",
                            "{details}"
                        }
                        div {
                            class: "row dialog-actions",
                            button {
                                class: "button",
                                onclick: move |_| state::answer_action(state, false),
                                "Отклонить"
                            }
                            button {
                                class: "button primary",
                                onclick: move |_| {
                                    state::answer_action(state, true);
                                },
                                "Разрешить действие"
                            }
                            button {
                                class: "button danger",
                                onclick: move |_| {
                                    state::cancel(state);
                                    state.write().approval = None;
                                },
                                "Остановить задачу"
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Подключает Android-геометрию один раз на окно; на ПК системные панели учитывает WebKit.
#[component]
fn build_mobile_layout() -> Element {
    #[cfg(target_os = "android")]
    return rsx! {
        super::shared::mobile_viewport::build_mobile_viewport {
        }
    };
    #[cfg(not(target_os = "android"))]
    rsx! {}
}
