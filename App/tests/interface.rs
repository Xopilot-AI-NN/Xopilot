// Описание: Объявления модулей tests в общей структуре приложения.
use advanced_xopilot::db::Database;
use dioxus::prelude::*;
use xopilot::app::{self, state::AppState};
use xopilot::services::{chat_store, db::Store};

/// Собирает тестовую SQLCipher с сообщениями для рендера компонентов.
fn build_fixture() -> Element {
    let _state = use_context_provider(|| {
        let store = Store::new(
            Database::open(":memory:", &"a".repeat(64))
                .unwrap(),
        );
        let snapshot = store
            .with(|db| {
                let id =
                    db.create_chat("Проверка интерфейса")?;
                db.add_message_full(
                    id,
                    "user",
                    "Сообщение пользователя",
                    None,
                    None,
                    &[],
                    None,
                )?;
                db.add_message_full(
                    id,
                    "ai",
                    "**Настоящий Markdown**",
                    None,
                    None,
                    &[],
                    Some(0.5),
                )?;
                chat_store::load(db, Some(id))
            })
            .unwrap();
        let mut state = AppState {
            store: Some(store),
            ready: true,
            model: "model-test".into(),
            ..Default::default()
        };
        state.apply(snapshot);
        Signal::new(state)
    });
    rsx! {
        app::menu::menu::build_menu {

        }
        app::chat::chat::build_chat {

        }
        xopilot::settings::main::build_settings_dialog {

        }
        app::settings::api_settings::build_api_settings {

        }
        xopilot::settings::account::main::build_account_page {

        }
        app::canvas::canvas_editor::build_canvas_dialog {

        }
        app::workspace::workspace_browser::build_workspaces_dialog {

        }
        app::chat::composer::prompt_templates::build_templates {

        }
    }
}

/// Проверяет рендер основных экранов с настоящим хранилищем.
#[test]
fn all_migrated_screens_render_with_real_store_context() {
    let mut dom = VirtualDom::new(build_fixture);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    for text in [
        "Проверка интерфейса",
        "Сообщение пользователя",
        "<strong>Настоящий Markdown</strong>",
        "Подключить провайдера",
        "Войти через Google",
        "Новое пространство",
        "Сохранить",
        "Поиск шаблонов",
        "model-test",
    ] {
        assert!(html.contains(text), "Missing: {text}");
    }
    assert!(html.contains("type=\"file\""));
    assert!(html.contains("type=\"password\""));
    assert_eq!(
        html.matches("<strong>OneFast</strong>").count(),
        1
    );
    assert!(!html.contains("onefast-card"));
    assert!(
        !html.contains(
            "placeholder=\"Идентификатор модели\""
        )
    );
}

/// Создаёт тестовое окно с открытыми настройками.
fn window_fixture() -> Element {
    let _state = use_context_provider(|| {
        let store = Store::new(
            Database::open(":memory:", &"a".repeat(64))
                .unwrap(),
        );
        let snapshot = store
            .with(|db| chat_store::load(db, None))
            .unwrap();
        let mut state = AppState {
            store: Some(store),
            ready: true,
            screen: app::state::Screen::Settings,
            ..Default::default()
        };
        state.apply(snapshot);
        Signal::new(state)
    });
    rsx! {
        app::main::build_window {

        }
    }
}

/// Проверяет сохранение чата под настройками и доступность разделов.
#[test]
fn settings_overlay_retains_chat_and_exposes_original_sections()
 {
    let mut dom = VirtualDom::new(window_fixture);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    assert!(html.contains("role=\"dialog\""));
    assert!(
        html.contains("id=\"chat-prompt\""),
        "Chat must remain mounted behind settings"
    );
    for label in [
        "Параметры приложения",
        "Профиль и аккаунт",
        "Персонализация",
        "Модели",
        "История",
        "Обновления",
        "О приложении",
    ] {
        assert!(
            html.contains(label),
            "Missing original section: {label}"
        );
    }
    assert!(!html.contains(
        "История хранится локально в SQLCipher."
    ));
    assert!(!html.contains("Твой ИИ. Твои проекты."));
}

/// Создаёт состояние раскрытого выдвижного меню.
fn open_drawer_fixture() -> Element {
    let _state = use_context_provider(|| {
        Signal::new(AppState {
            sidebar: Some(Signal::new(true)),
            chats: (1..=500)
                .map(|id| chat_store::Chat {
                    id,
                    title: format!("History {id}"),
                    count: 5,
                    workspace_name: None,
                })
                .collect(),
            ..Default::default()
        })
    });
    rsx! {
        app::menu::menu::build_menu_overlay {

        }
    }
}

#[test]
fn drawer_mounts_only_the_first_history_page() {
    let mut dom = VirtualDom::new(open_drawer_fixture);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    assert!(html.contains("id=\"drawer-chat-1\""));
    assert!(!html.contains("id=\"drawer-chat-500\""));
    assert!(html.contains("Показать ещё"));
}

/// Проверяет удаление блокирующего HTML-атрибута у открытого меню.
#[test]
fn open_drawer_removes_inert_instead_of_setting_it_to_false()
 {
    let mut dom = VirtualDom::new(open_drawer_fixture);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    assert!(html.contains("drawer-layer open"));
    assert!(
        !html.contains("inert="),
        "Любое значение HTML inert блокирует меню"
    );
    assert!(html.contains("aria-modal=\"true\""));
}

#[test]
fn work_log_preserves_order_and_collapses_public_summaries()
{
    fn fixture() -> Element {
        use xopilot::services::task_history::Action;
        use_context_provider(|| {
            Signal::new(AppState::default())
        });
        let actions = ["search_web", "model_step_v1", "read_project_file", "model_reasoning"]
            .into_iter()
            .enumerate()
            .map(|(id, tool)| Action {
                id,
                tool: tool.into(),
                state: "completed".into(),
                output: serde_json::json!({"result":format!("entry-{id}")}),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        rsx! {
            app::tasks::action_card::build_action_cards {
                request_id: 1, actions, active: false,
            }
        }
    }

    let mut dom = VirtualDom::new(fixture);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    assert!(html.contains("entry-0"));
    assert!(html.contains("entry-1"));
    assert!(html.contains("entry-2"));
    assert!(
        html.find("entry-0").unwrap()
            < html.find("entry-1").unwrap()
    );
    assert!(
        html.find("entry-1").unwrap()
            < html.find("entry-2").unwrap()
    );
    assert!(!html.contains("entry-3"));
}
