// Описание: Модульные тесты состояния приложения, ревизий и очереди обновлений.
use super::generation_runner::ReplyUpdates;
use super::session::{
    ChatChange, WorkspaceWrite, dismiss, navigate,
};
use super::types::{AppState, Screen};
use crate::services::task_history::Action;
use advanced_xopilot::db::StoredMessage;
use dioxus::prelude::*;

mod workspace_tests {
    use super::*;

    #[test]
    fn workspace_writes_and_chat_changes_exclude_each_other()
     {
        VirtualDom::new(|| rsx! {}).in_scope(
            ScopeId::ROOT,
            || {
                let state = Signal::new(AppState {
                    screen: Screen::Workspaces,
                    ..AppState::default()
                });

                let change =
                    ChatChange::begin(state).unwrap();
                assert!(
                    WorkspaceWrite::begin(state).is_none()
                );
                dismiss(state);
                assert_eq!(
                    state.peek().screen,
                    Screen::Workspaces
                );
                drop(change);

                let write =
                    WorkspaceWrite::begin(state).unwrap();
                assert!(ChatChange::begin(state).is_err());
                navigate(state, Screen::Chats);
                assert_eq!(
                    state.peek().screen,
                    Screen::Workspaces
                );
                drop(write);

                navigate(state, Screen::Chats);
                assert_eq!(
                    state.peek().screen,
                    Screen::Chats
                );
            },
        );
    }
}

mod reply_update_tests {
    use super::*;

    #[test]
    fn only_a_new_visible_reply_without_a_stream_gets_an_entrance()
     {
        let mut app = AppState {
            active: Some(1),
            active_request: Some(10),
            shown_reply_request: Some(10),
            ..AppState::default()
        };
        let reply =
            |id, role: &str, content: &str| StoredMessage {
                id,
                role: role.into(),
                content: content.into(),
                quote: None,
                reply_to: None,
                attachments: vec![],
                created_at: 0,
                elapsed_seconds: None,
            };
        app.append_visible_for(
            1,
            reply(11, "ai", "Уже было в потоке"),
        );
        assert!(!app.can_animate_reply(11));
        app.append_visible_for(
            2,
            reply(12, "ai", "Фоновый ответ"),
        );
        assert!(!app.can_animate_reply(12));
        app.append_visible_for(
            1,
            reply(13, "user", "Сообщение пользователя"),
        );
        app.append_visible_for(1, reply(14, "ai", "\n"));
        assert!(!app.can_animate_reply(13));
        assert!(!app.can_animate_reply(14));
        app.append_visible_for(
            1,
            reply(15, "assistant", "Ответ целиком"),
        );
        assert!(app.can_animate_reply(15));
    }

    #[test]
    fn batching_preserves_text_order_and_keeps_background_chat_isolated()
     {
        VirtualDom::new(|| rsx! {}).in_scope(ScopeId::ROOT, || {
            let mut app = AppState { active: Some(2), streaming: "другой чат".into(), ..AppState::default() };
            app.action_history.insert(7, vec![Action { id: 8, output: serde_json::json!({"result": "начало"}), ..Default::default() }]);
            let state = Signal::new(app);
            let mut updates = ReplyUpdates::default();
            updates.text.push_str("первый ");
            updates.text.push_str("второй");
            updates.summaries.entry(8).or_default().push_str(" и конец");
            updates.flush(state, 1, 7);
            updates.flush(state, 1, 7);
            let app = state.peek();
            assert_eq!(app.streaming, "другой чат");
            assert_eq!(app.streaming_for(1), "первый второй");
            assert_eq!(app.action_history[&7][0].output["result"], "начало и конец");
            assert!(!updates.pending());
        });
    }
}

mod revision_tests {
    use super::AppState;
    use crate::services::chat_store::Chat;
    use advanced_xopilot::db::StoredMessage;

    #[test]
    fn title_update_preserves_history_revision_and_invalidates_stale_snapshot()
     {
        let mut state = AppState {
            active: Some(7),
            chats: vec![Chat {
                id: 7,
                title: "Новый чат".into(),
                count: 1,
            }],
            ..Default::default()
        };
        let initial_history = state.history_revision;
        let initial_title = state.title_revision;

        state.set_chat_title(7, "Краткий заголовок".into());

        assert_eq!(
            state.chats[0].title,
            "Краткий заголовок"
        );
        assert_eq!(state.history_revision, initial_history);
        assert_eq!(state.title_revision, initial_title + 1);
        assert!(state.snapshot_stale(
            7,
            initial_history,
            initial_title
        ));
        assert!(!state.snapshot_stale(
            7,
            state.history_revision,
            state.title_revision
        ));

        let updated_title_rev = state.title_revision;
        state.append_visible(StoredMessage {
            id: 11,
            role: "user".into(),
            content: "Сообщение".into(),
            quote: None,
            reply_to: None,
            attachments: Vec::new(),
            created_at: 0,
            elapsed_seconds: None,
        });

        assert_eq!(state.title_revision, updated_title_rev);
        assert_eq!(
            state.history_revision,
            initial_history + 1
        );
        assert!(state.snapshot_stale(
            7,
            initial_history,
            updated_title_rev
        ));
    }
}
