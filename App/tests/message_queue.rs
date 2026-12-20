use advanced_xopilot::db::Database;
use xopilot::{
    app::state::AppState,
    services::{db::Store, drafts::Draft, reply_series},
};

fn open_chat() -> (tempfile::TempDir, AppState) {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(
        dir.path().join("chat.db"),
        &"c".repeat(64),
    )
    .unwrap();
    let id = db.create_chat("Новый чат").unwrap();
    (
        dir,
        AppState {
            store: Some(Store::new(db)),
            active: Some(id),
            busy: true,
            ..Default::default()
        },
    )
}

#[test]
fn accepts_while_busy_and_persists_ids_text_and_attachments()
 {
    let (_dir, mut state) = open_chat();
    let chat = state.active.unwrap();
    let draft = Draft {
        text: "Первое".into(),
        files: vec![(
            "фото.png".into(),
            "/tmp/photo.png".into(),
        )],
        reply_to: None,
    };
    state.enqueue_message(&draft, true).unwrap();
    let first = state.message_queue[0];
    state
        .enqueue_message(
            &Draft {
                text: "Второе".into(),
                reply_to: Some(first),
                ..Default::default()
            },
            true,
        )
        .unwrap();
    assert!(state.busy);
    let history = state
        .store
        .as_ref()
        .unwrap()
        .with(|db| Ok(db.get_messages(chat)?))
        .unwrap();
    assert_eq!(history, state.messages);
    assert_eq!(history[0].attachments, draft.files);
    assert_eq!(history[1].content, "Второе");
    assert_eq!(history[1].reply_to_id(), Some(first));
    assert_eq!(
        history[1].reply_original(&history),
        Some(&history[0])
    );
    assert_eq!(state.message_queue[1], history[1].id);
    let request = reply_series::history_for_request(
        &history,
        first,
        &state
            .message_queue
            .iter()
            .skip(1)
            .copied()
            .collect(),
    )
    .unwrap();
    assert_eq!(request, vec![history[0].clone()]);
}

#[test]
fn rejection_leaves_local_draft_and_no_message() {
    let (_dir, mut state) = open_chat();
    state.draft = Draft {
        text: "Сохранить текст".into(),
        reply_to: Some(999),
        ..Default::default()
    };
    assert!(
        state
            .enqueue_message(&state.draft.clone(), true)
            .is_err()
    );
    assert_eq!(state.draft.text, "Сохранить текст");
    assert!(state.message_queue.is_empty());
    assert!(state.messages.is_empty());
}

#[test]
fn queue_recovers_and_model_history_preserves_completed_turns()
 {
    let (_dir, mut state) = open_chat();
    let chat = state.active.unwrap();
    for text in
        ["Первый запрос", "Следующий запрос", "Ждёт ответа"]
    {
        state
            .enqueue_message(
                &Draft {
                    text: text.into(),
                    ..Default::default()
                },
                true,
            )
            .unwrap();
    }
    let store = state.store.as_ref().unwrap();
    let (first, second) =
        (state.messages[0].id, state.messages[1].id);
    let snapshot = store
        .with(|db| {
            let reply = db.append_chat_message(
                chat,
                "ai",
                "Первый ответ",
                None,
                &[],
                None,
                false,
            )?;
            db.set_setting(
                &format!("chat_request_v1:{first}"),
                &format!("completed:{}", reply.id),
            )?;
            db.set_setting(
                &format!("chat_request_v1:{second}"),
                "running",
            )?;
            xopilot::services::chat_store::load(
                db,
                Some(chat),
            )
        })
        .unwrap();
    state.busy = false;
    state.apply(snapshot);
    use xopilot::services::task_history::RequestStatus;
    assert_eq!(
        state.requests.statuses[&second],
        RequestStatus::Interrupted
    );
    assert_eq!(state.message_queue, [state.messages[2].id]);
    let history = reply_series::model_history(
        &state.messages,
        &state.requests.replies,
    );
    assert_eq!(
        history
            .iter()
            .map(|message| message.content.as_str())
            .collect::<Vec<_>>(),
        [
            "Первый запрос",
            "Первый ответ",
            "Следующий запрос",
            "Ждёт ответа"
        ]
    );
}

#[test]
fn inaccessible_reply_ids_and_non_protocol_outputs_are_rejected()
 {
    assert!(reply_series::decide(r#"{"decision":"send","text":"Ответ","covered":[99]}"#, None, &[5]).is_err());
    assert!(
        reply_series::decide(
            "Вот внутренний черновик",
            None,
            &[]
        )
        .is_err()
    );
    assert_eq!(
        reply_series::decide(
            r#"{"decision":"finish"}"#,
            None,
            &[5]
        )
        .unwrap(),
        None
    );
    assert_eq!(
        reply_series::decide(
            "Вот решение:\n```json\n{\"decision\":\"send\",\"text\":\"Ответ\",\"covered\":[5]}\n```",
            None,
            &[5]
        )
        .unwrap()
        .map(|follow_up| follow_up.text),
        Some("Ответ".into())
    );
}

#[test]
fn old_quotes_still_load_and_snapshot_remaps_reply_links() {
    let source =
        Database::open(":memory:", &"c".repeat(64))
            .unwrap();
    let chat = source.create_chat("Старый чат").unwrap();
    let original = source
        .add_message_full(
            chat,
            "user",
            "Оригинал",
            Some("Цитата старого формата"),
            Some("Старый текст ответа"),
            &[],
            None,
        )
        .unwrap();
    source
        .append_chat_message(
            chat,
            "user",
            "Ответ",
            Some(original),
            &[],
            None,
            true,
        )
        .unwrap();

    let target =
        Database::open(":memory:", &"c".repeat(64))
            .unwrap();
    let occupied =
        target.create_chat("Другой чат").unwrap();
    target
        .add_message_full(
            occupied,
            "user",
            "Чужой чат",
            None,
            None,
            &[],
            None,
        )
        .unwrap();
    let snapshot =
        source.sync_chat_snapshot(chat).unwrap().unwrap();
    let imported = target
        .apply_sync_chat(
            None,
            None,
            Some(&snapshot),
            "test_receipt",
            "{}",
        )
        .unwrap()
        .unwrap();
    let history = target.get_messages(imported).unwrap();
    assert_ne!(history[0].id, original);
    assert_eq!(
        history[0].quote.as_deref(),
        Some("Цитата старого формата")
    );
    assert_eq!(
        history[0].reply_to.as_deref(),
        Some("Старый текст ответа")
    );
    assert_eq!(
        history[1].reply_to_id(),
        Some(history[0].id)
    );
    assert_eq!(
        target
            .sync_chat_snapshot(imported)
            .unwrap()
            .as_deref(),
        Some(snapshot.as_str())
    );
}

/// Локальная модель получает настоящий запрос сверки. Для запуска укажите .litertlm
/// в XOPILOT_CHAT_TEST_MODEL_PATH и отдельный XOPILOT_DATA_DIR.
#[test]
#[ignore = "требует установленную модель LiteRT"]
fn local_model_revises_draft_after_cpu_clarification() {
    use xopilot::services::{generation, runtime};
    let path = std::env::var_os(
        "XOPILOT_CHAT_TEST_MODEL_PATH",
    )
    .expect(
        "Укажите .litertlm в XOPILOT_CHAT_TEST_MODEL_PATH",
    );
    let db = Database::open(":memory:", &"c".repeat(64))
        .unwrap();
    let chat = db.create_chat("unit2").unwrap();
    let request = db
        .add_message_full(
            chat,
            "user",
            "как запустить тест на unit2?",
            None,
            None,
            &[],
            None,
        )
        .unwrap();
    db.add_message_full(chat, "ai", "Сначала открой проект unit2 и найди обычную команду запуска теста.", None, None, &[], None)
        .unwrap();
    let clarification = db
        .add_message_full(
            chat,
            "user",
            "только на CPU",
            None,
            None,
            &[],
            None,
        )
        .unwrap();
    let draft = reply_series::FollowUp {
        text: "Перед запуском выбери CUDA и укажи GPU."
            .into(),
        covered: vec![],
    };
    let messages = reply_series::prompt(
        &db.get_messages(chat).unwrap(),
        request,
        &[clarification],
        Some(&draft),
    );
    let (updates, _) =
        tokio::sync::mpsc::unbounded_channel();
    let raw = runtime::runtime()
        .block_on(generation::reply(
            generation::Configuration::Local {
                path: path.into(),
                backend: "cpu".into(),
            },
            messages,
            tokio_util::sync::CancellationToken::new(),
            updates,
        ))
        .unwrap();
    let answer = reply_series::decide(
        &raw,
        Some(draft),
        &[clarification],
    )
    .unwrap_or_else(|error| panic!("{error:#}: {raw}"))
    .expect("Модель должна учесть уточнение");
    println!("Реплика Gemma: {}", answer.text);
    assert_eq!(
        answer.covered,
        [clarification],
        "{}",
        answer.text
    );
    assert!(
        answer.text.to_lowercase().contains("cpu"),
        "{}",
        answer.text
    );
    assert!(
        !answer.text.to_lowercase().contains("выбери cuda"),
        "{}",
        answer.text
    );
}

#[test]
fn queue_persists_across_restart_and_chat_switches_without_duplicates()
 {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("chat.db");
    let key = "c".repeat(64);
    let (chat_a, chat_b, queued_ids) = {
        let db = Database::open(&db_path, &key).unwrap();
        let chat_a = db.create_chat("Чат A").unwrap();
        let chat_b = db.create_chat("Чат B").unwrap();
        let mut state = AppState {
            store: Some(Store::new(db)),
            active: Some(chat_a),
            busy: true,
            ..Default::default()
        };
        for text in [
            "Первое в очереди",
            "Второе в очереди",
            "Третье в очереди",
        ] {
            state
                .enqueue_message(
                    &Draft {
                        text: text.into(),
                        ..Default::default()
                    },
                    true,
                )
                .unwrap();
        }
        let ids: Vec<i64> =
            state.message_queue.iter().copied().collect();
        assert_eq!(ids.len(), 3);
        (chat_a, chat_b, ids)
    };

    // Имитация перезапуска: открываем базу заново, активен другой чат B, затем переключаемся на A.
    let db = Database::open(&db_path, &key).unwrap();
    let mut restarted = AppState {
        store: Some(Store::new(db)),
        ..Default::default()
    };
    let snap_b = restarted
        .store
        .as_ref()
        .unwrap()
        .with(|db| {
            xopilot::services::chat_store::load(
                db,
                Some(chat_b),
            )
        })
        .unwrap();
    restarted.apply(snap_b);
    assert!(restarted.message_queue.is_empty());

    let snap_a = restarted
        .store
        .as_ref()
        .unwrap()
        .with(|db| {
            xopilot::services::chat_store::load(
                db,
                Some(chat_a),
            )
        })
        .unwrap();
    restarted.apply(snap_a);
    assert_eq!(
        restarted
            .message_queue
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        queued_ids
    );
    // Повторный apply того же снимка не дублирует элементы очереди.
    let snap_a_again = restarted
        .store
        .as_ref()
        .unwrap()
        .with(|db| {
            xopilot::services::chat_store::load(
                db,
                Some(chat_a),
            )
        })
        .unwrap();
    restarted.apply(snap_a_again);
    assert_eq!(
        restarted
            .message_queue
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        queued_ids
    );
}

#[test]
fn write_draft_if_changed_skips_unchanged_and_corrupted_but_flushes_edits()
 {
    use xopilot::services::drafts::{
        read_draft, write_draft_if_changed,
    };
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(
        dir.path().join("drafts.db"),
        &"c".repeat(64),
    )
    .unwrap();
    let chat = db.create_chat("Черновик").unwrap();

    // Пустой черновик в новом чате не создаёт лишнюю запись.
    assert!(
        !write_draft_if_changed(
            &db,
            chat,
            &Draft::default()
        )
        .unwrap()
    );
    assert!(
        db.get_setting(&format!("draft:{chat}"))
            .unwrap()
            .is_none()
    );

    // Изменённый черновик записывается немедленно, повтор без изменений пропускается.
    let edited = Draft {
        text: "Незавершённый текст".into(),
        ..Default::default()
    };
    assert!(
        write_draft_if_changed(&db, chat, &edited).unwrap()
    );
    assert!(
        !write_draft_if_changed(&db, chat, &edited)
            .unwrap()
    );
    assert_eq!(read_draft(&db, chat).unwrap(), edited);

    // Повреждённая запись не перезаписывается автоматически.
    db.set_setting(
        &format!("draft:{chat}"),
        "{broken-json",
    )
    .unwrap();
    assert!(
        !write_draft_if_changed(
            &db,
            chat,
            &Draft::default()
        )
        .unwrap()
    );
    assert_eq!(
        db.get_setting(&format!("draft:{chat}"))
            .unwrap()
            .as_deref(),
        Some("{broken-json")
    );
}

#[test]
fn live_pinned_configuration_ignores_subsequent_provider_switch()
 {
    use xopilot::services::{api_chat, generation};
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(
        dir.path().join("live.db"),
        &"c".repeat(64),
    )
    .unwrap();
    let store = Store::new(db);
    api_chat::save_configuration(
        &store,
        &api_chat::ApiConfig {
            url: "https://api-a.example.com/v1".into(),
            model: "live-model-a".into(),
            key: "key-a".into(),
            http_private: false,
        },
    )
    .unwrap();

    let pinned =
        generation::audio_configuration(&store).unwrap();

    // Меняем провайдера и модель в хранилище во время активной Live-сессии.
    api_chat::save_configuration(
        &store,
        &api_chat::ApiConfig {
            url: "https://api-b.example.com/v1".into(),
            model: "live-model-b".into(),
            key: "key-b".into(),
            http_private: false,
        },
    )
    .unwrap();

    assert!(
        generation::audio_configuration(&store).unwrap()
            == generation::selected(&store).unwrap()
    );
    let choice = generation::live_models(&store)
        .unwrap()
        .into_iter()
        .find(|(_, title)| title.contains("live-model-a"))
        .unwrap()
        .0;
    store
        .with(|db| {
            db.set_setting("live_model", &choice)?;
            Ok(())
        })
        .unwrap();
    drop(store);
    let store = Store::new(
        Database::open(
            dir.path().join("live.db"),
            &"c".repeat(64),
        )
        .unwrap(),
    );
    assert!(
        generation::audio_configuration(&store).unwrap()
            == pinned
    );
    api_chat::remove_saved_model(
        &store,
        choice.strip_prefix("api:").unwrap(),
    )
    .unwrap();
    assert!(
        generation::audio_configuration(&store).is_err()
    );
    let current = generation::selected(&store).unwrap();
    match (&pinned, &current) {
        (
            generation::Configuration::Api(pinned_api),
            generation::Configuration::Api(current_api),
        ) => {
            assert_eq!(pinned_api.model, "live-model-a");
            assert_eq!(
                pinned_api.url,
                "https://api-a.example.com/v1"
            );
            assert_eq!(current_api.model, "live-model-b");
        }
        _ => panic!("Ожидались API-конфигурации"),
    }
}
