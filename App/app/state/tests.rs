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
                workspace_name: None,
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

mod pending_prompt_tests {
    use super::*;
    use crate::services::agent::Question;

    #[test]
    fn finished_run_drops_its_question_only() {
        let question = || Question {
            question: "Как продолжить?".into(),
            options: vec!["Да".into()],
            response: Default::default(),
        };
        let mut app = AppState {
            active: Some(1),
            question: Some(question()),
            ..AppState::default()
        };
        app.with_run_mut(2, |run| {
            *run.question = Some(question());
        });
        app.clear_pending_prompts(1);
        assert!(app.question.is_none());
        app.with_run_mut(2, |run| {
            assert!(run.question.is_some());
        });
        app.clear_pending_prompts(2);
        app.with_run_mut(2, |run| {
            assert!(run.question.is_none());
        });
    }
}

mod agent_reply_tests {
    use super::super::generation_runner::update_team;
    use super::*;
    use crate::services::agent::{TeamMember, TeamSignal};

    #[test]
    fn final_answer_replaces_the_streamed_preview() {
        VirtualDom::new(|| rsx! {}).in_scope(
            ScopeId::ROOT,
            || {
                let state = Signal::new(AppState {
                    active: Some(1),
                    ..AppState::default()
                });
                let mut updates = ReplyUpdates::default();
                updates.preview("Готово, файл");
                updates.flush(state, 1, 7);
                updates.finish("Действие не выполнено");
                // Каналы независимы: черновик может прийти после ответа.
                updates.preview(" создан");
                updates.flush(state, 1, 7);
                assert_eq!(
                    state.peek().streaming,
                    "Действие не выполнено"
                );
            },
        );
    }

    #[test]
    fn second_delegation_updates_its_own_card() {
        let plan = || TeamSignal::Plan {
            specialists: vec![TeamMember {
                role: "Роль".into(),
                task: "Задача".into(),
            }],
        };
        let mut actions = Vec::new();
        update_team(&mut actions, plan());
        update_team(
            &mut actions,
            TeamSignal::Done {
                summary: "первая".into(),
            },
        );
        update_team(&mut actions, plan());
        update_team(
            &mut actions,
            TeamSignal::Member {
                index: 0,
                state: "running".into(),
                detail: String::new(),
            },
        );
        assert_ne!(actions[0].id, actions[1].id);
        assert_eq!(
            actions[0].output["members"][0]["state"],
            "pending"
        );
        assert_eq!(
            actions[1].output["members"][0]["state"],
            "running"
        );
        update_team(
            &mut actions,
            TeamSignal::Done {
                summary: "вторая".into(),
            },
        );
        assert_eq!(actions[0].output["summary"], "первая");
        assert_eq!(actions[1].output["summary"], "вторая");
        assert_eq!(actions[1].state, "completed");
    }
}

#[test]
fn drawer_does_not_invalidate_chat_history() {
    VirtualDom::new(|| rsx! {}).in_scope(
        ScopeId::ROOT,
        || {
            let mut state = Signal::new(AppState {
                sidebar: Some(Signal::new(false)),
                ..Default::default()
            });
            let mut reads = 0;
            let history = Memo::new(move || {
                reads += 1;
                (state.read().messages.len(), reads)
            });
            let drawer = Memo::new(move || {
                state.read().sidebar_open()
            });

            assert_eq!(history(), (0, 1));
            for visible in [true, false, true] {
                state.peek().set_sidebar(visible);
                assert_eq!(drawer(), visible);
                assert_eq!(history(), (0, 1));
            }
            navigate(state, Screen::Settings);
            assert!(!drawer());
            assert_eq!(history(), (0, 2));
            state.write().active = Some(1);
            assert_eq!(history(), (0, 3));
        },
    );
}

#[test]
fn timer_target_tracks_model_permissions_and_session()
-> anyhow::Result<()> {
    use super::TimerTarget;
    use crate::services::{
        agent, api_chat, chat_store, db::Store,
    };
    let store =
        Store::new(advanced_xopilot::db::Database::open(
            ":memory:",
            &"a".repeat(64),
        )?);
    let mut config = api_chat::ApiConfig {
        url: "http://127.0.0.1:8080/v1".into(),
        model: "test-a".into(),
        ..Default::default()
    };
    api_chat::save_configuration(&store, &config)?;
    let mut app = AppState {
        store: Some(store.clone()),
        ready: true,
        ..Default::default()
    };
    app.apply(store.with(|db| chat_store::load(db, None))?);
    let id = app.active.unwrap();
    let target = TimerTarget::capture(&app, id)?;
    assert!(TimerTarget::capture(&app, id)? == target);
    config.model = "test-b".into();
    api_chat::save_configuration(&store, &config)?;
    assert!(TimerTarget::capture(&app, id)? != target);
    let current = TimerTarget::capture(&app, id)?;
    let mut settings = agent::settings(&store, id)?;
    settings.approval_mode = agent::ApprovalMode::Safe;
    agent::save_settings(&store, id, &settings)?;
    assert!(TimerTarget::capture(&app, id)? != current);
    let updated = TimerTarget::capture(&app, id)?;
    app.session_revision += 1;
    assert!(TimerTarget::capture(&app, id)? != updated);
    app.chats.clear();
    assert!(TimerTarget::capture(&app, id).is_err());
    Ok(())
}

#[test]
fn timer_removal_is_chat_scoped_and_idempotent()
-> anyhow::Result<()> {
    use super::ScheduledPrompt;
    use crate::services::chat_store;
    let db = advanced_xopilot::db::Database::open(
        ":memory:", "test-key",
    )?;
    let a = db.create_chat("A")?;
    let b = db.create_chat("B")?;
    let mut app = AppState::default();
    app.apply(chat_store::load(&db, Some(a))?);
    let job = |chat| ScheduledPrompt {
        id: uuid::Uuid::new_v4(),
        chat,
        text: "Запрос".into(),
        end: std::time::Instant::now(),
        cancel: Default::default(),
    };
    let first = job(a);
    let second = job(b);
    app.scheduled =
        vec![first.clone(), job(a), second.clone()];
    app.apply(chat_store::load(&db, Some(b))?);
    assert_eq!(app.scheduled_chats(), [a, a, b]);
    assert!(!first.cancel.is_cancelled());
    db.delete_chat(a)?;
    app.apply(chat_store::load(&db, Some(b))?);
    assert_eq!(app.scheduled_chats(), [b]);
    assert!(first.cancel.is_cancelled());
    assert!(!second.cancel.is_cancelled());
    assert!(app.take_scheduled(first.id).is_none());
    assert!(app.take_scheduled(second.id).is_some());
    assert!(app.take_scheduled(second.id).is_none());
    assert!(second.cancel.is_cancelled());
    Ok(())
}

#[tokio::test]
async fn background_read_releases_the_ui_and_keeps_live_status()
-> anyhow::Result<()> {
    use super::generation_runner::with_history;
    use crate::services::{
        chat_store, db::Store, task_history::RequestStatus,
    };
    use std::task::{Context, Waker};

    let db = advanced_xopilot::db::Database::open(
        ":memory:", "test-key",
    )?;
    let a = db.create_chat("A")?;
    let b = db.create_chat("B")?;
    let add = |role, text| {
        db.append_chat_message(
            a,
            role,
            text,
            None,
            &[],
            None,
            false,
        )
    };
    let question = add("user", "First")?.id;
    let answer = add("ai", "Answer")?.id;
    RequestStatus::Completed.save_with_reply(
        &db,
        question,
        Some(answer),
    )?;
    let running = add("user", "Next")?.id;
    RequestStatus::Running.save(&db, running)?;
    let opened = chat_store::load(&db, Some(a))?;
    let mut app = AppState::default();
    app.apply(chat_store::load(&db, Some(b))?);
    let store = Store::new(db);
    app.store = Some(store.clone());
    app.with_run_mut(a, |run| {
        *run.busy = true;
        *run.active_request = Some(running);
        run.requests
            .statuses
            .insert(running, RequestStatus::Running);
    });
    let dom = VirtualDom::new(|| rsx! {});
    let mut state =
        dom.in_scope(ScopeId::ROOT, || Signal::new(app));
    let inspect = |messages: &[StoredMessage], requests: &crate::services::task_history::Requests,
                   _: &std::collections::VecDeque<i64>| {
        assert_eq!(messages.len(), 3);
        assert_eq!(requests.replies.get(&question), Some(&answer));
        assert_eq!(requests.statuses[&running], RequestStatus::Running);
        Ok(())
    };
    with_history(state, &store, a, true, inspect).await?;
    assert!(state.peek().requests.replies.is_empty());
    // Recreate an evicted run. Loading A while the worker waits on the
    // database must merge the links from the snapshot and keep Running.
    state.write().with_run_mut(a, |run| {
        run.requests.replies.clear();
    });
    let mut read = std::pin::pin!(with_history(
        state, &store, a, false, inspect
    ));
    store.with(|_| {
        let mut cx = Context::from_waker(Waker::noop());
        assert!(read.as_mut().poll(&mut cx).is_pending());
        state
            .try_write()
            .expect("UI is writable during I/O")
            .apply(opened);
        Ok(())
    })?;
    read.await?;
    assert_eq!(state.peek().active_request, Some(running));
    Ok(())
}
