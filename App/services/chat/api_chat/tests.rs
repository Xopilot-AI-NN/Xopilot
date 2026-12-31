// Описание: Модульные тесты конфигурации, декодера SSE и потокового клиента API.
use super::*;
use crate::services::db::Store;
use crate::services::generation::metrics::ContextTokens;
use advanced_xopilot::db::Database;
use anyhow::ensure;
use serde_json::{Value, json};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

#[test]
fn chat_prompt_keeps_user_preferences_and_navigation_without_a_persona()
 {
    let instructions = "Отвечай на испанском языке.";
    let messages = build_messages(&[], instructions);
    let prompt = messages[0]["content"].as_str().unwrap();
    assert!(prompt.ends_with(instructions));
    for label in [
        "«Действия» → «Canvas»",
        "«Рабочие пространства»",
        "«Каталог моделей»",
        "«Разрешения»",
        "«Обзор» → «Инструкции для модели»",
        "«Действия» → «Таймер ИИ»",
    ] {
        assert!(prompt.contains(label));
    }
    for fixed in [
        "Ты Xopilot",
        "Стиль и качество ответа",
        "Доступные инструменты Xopilot",
        "1–3 предложения",
    ] {
        assert!(!prompt.contains(fixed));
    }
}

#[test]
fn rhai_hint_follows_only_the_latest_user_request() {
    let message = |role: &str, text: &str| {
        advanced_xopilot::db::StoredMessage {
            id: 0,
            role: role.into(),
            content: text.into(),
            quote: None,
            reply_to: None,
            attachments: vec![],
            created_at: 0,
            elapsed_seconds: None,
        }
    };
    let mut history = vec![message("user", "Скрипт RHAI?")];
    let instructions = "Сделай кратко";
    let prompt = build_messages(&history, instructions);
    let system = prompt[0]["content"].as_str().unwrap();
    assert!(system.contains("let age = 30;"));
    assert!(system.ends_with(instructions));
    history.push(message("user", "Что такое rhaiTools?"));
    history.push(message("assistant", "Rhai"));
    let prompt = build_messages(&history, instructions);
    assert!(
        !prompt[0]["content"]
            .as_str()
            .unwrap()
            .contains("let age = 30;")
    );
}

#[test]
fn chat_reasoning_sets_supported_provider_parameters_only()
{
    use reasoning::Effort::{High, Low, Medium};
    let google = "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions".parse().unwrap();
    let openai =
        "https://api.openai.com/v1/chat/completions"
            .parse()
            .unwrap();
    let compatible =
        "https://example.com/v1/chat/completions"
            .parse()
            .unwrap();
    for (url, model, effort, options) in [
        (
            &google,
            "gemini-2.5-flash",
            Some(Medium),
            json!({"include_thoughts":true,"thinking_budget":8192}),
        ),
        (
            &google,
            "gemini-3.1-pro-preview",
            Some(High),
            json!({"include_thoughts":true,"thinking_level":"high"}),
        ),
        (
            &google,
            "gemini-3-pro-preview",
            Some(Medium),
            json!({"include_thoughts":true}),
        ),
        (
            &google,
            "gemini-3-pro-preview",
            None,
            json!({"include_thoughts":true}),
        ),
        (
            &google,
            "gemini-2.5-flash-image",
            Some(Low),
            Value::Null,
        ),
        (
            &compatible,
            "gemini-3.1-pro-preview",
            Some(High),
            Value::Null,
        ),
    ] {
        let mut body = json!({"model":model});
        configure_chat_reasoning(url, &mut body, effort);
        assert_eq!(
            body["extra_body"]["google"]["thinking_config"],
            options
        );
        assert!(body.get("reasoning_effort").is_none());
    }
    for (model, expected) in [
        ("gpt-5.4-mini-2026-03-17", Some("low")),
        ("gpt-5.3-chat-latest", None),
        ("gpt-4.1", None),
        ("-20", None),
    ] {
        let mut body = json!({"model":model});
        configure_chat_reasoning(
            &openai,
            &mut body,
            Some(Low),
        );
        assert_eq!(
            body["reasoning_effort"].as_str(),
            expected
        );
        assert!(body.get("extra_body").is_none());
    }
}

#[test]
fn gemini_summary_request_targets_only_supported_google_chat()
 {
    let google = "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions";
    for (endpoint, model, expected) in [
        (google, "gemini-2.5-flash", true),
        (google, "gemini-3.1-pro-preview", true),
        (google, "gemini-4-neon", true),
        (google, "gemini-2.5-flash-image", false),
        (google, "gemini-2.0-flash", false),
        (
            "https://example.com/v1/chat/completions",
            "gemini-3.1-pro-preview",
            false,
        ),
    ] {
        let mut body =
            json!({"model": model, "stream": true});
        let enabled = request_gemini_summaries(
            &endpoint.parse().unwrap(),
            &mut body,
        );
        assert_eq!(enabled.is_some(), expected);
        if expected {
            assert_eq!(
                body["extra_body"]["google"]["thinking_config"],
                json!({"include_thoughts":true})
            );
        } else {
            assert!(body.get("extra_body").is_none());
        }
    }
}

#[tokio::test]
async fn gemini_sse_delivers_summaries_before_the_final_answer()
-> Result<()> {
    use super::super::generation::ReasoningSummary;
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        sync::{mpsc, oneshot},
    };

    let listener =
        tokio::net::TcpListener::bind("127.0.0.1:0")
            .await?;
    let address = listener.local_addr()?;
    let (release_answer, wait) = oneshot::channel();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await?;
        let mut socket = BufReader::new(socket);
        let mut line = String::new();
        loop {
            line.clear();
            ensure!(
                socket.read_line(&mut line).await? > 0,
                "Incomplete HTTP request headers"
            );
            if line == "\r\n" {
                break;
            }
        }
        let mut socket = socket.into_inner();
        let summary = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"<thought>Проверяю \",\"extra_content\":{\"google\":{\"thought\":true}}}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"условия.\",\"extra_content\":{\"google\":{\"thought\":true}}}}]}\n\n",
        );
        socket.write_all(summary.as_bytes()).await?;
        wait.await?;
        socket.write_all(concat!(
                "data: {\"choices\":[{\"delta\":{\"content\":\"</thought>Ответ.\"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"extra_content\":{\"google\":{\"thought_signature\":\"opaque\"}}},\"finish_reason\":\"stop\"}]}\n\n",
                "data: [DONE]\n\n",
            ).as_bytes()).await?;
        Ok::<_, anyhow::Error>(())
    });
    let (summaries, mut summary_rx) =
        mpsc::unbounded_channel();
    let (updates, mut answer_rx) =
        mpsc::unbounded_channel();
    let reader = tokio::spawn(async move {
        let response =
            reqwest::get(format!("http://{address}"))
                .await?;
        ReasoningSummary::scope(
            None,
            move |text| {
                let _ = summaries.send(text.to_string());
            },
            read_chat_response(
                response,
                &CancellationToken::new(),
                updates,
                false,
                &mut Usage::default(),
                Some(GeminiThoughts::default()),
            ),
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        assert_eq!(
            summary_rx.recv().await.as_deref(),
            Some("Проверяю ")
        );
        assert_eq!(
            summary_rx.recv().await.as_deref(),
            Some("условия.")
        );
        assert!(answer_rx.try_recv().is_err());
    })
    .await?;
    release_answer.send(()).map_err(|_| {
        anyhow::anyhow!("Стенд закрыл соединение")
    })?;
    assert_eq!(reader.await??.text, "Ответ.");
    assert_eq!(
        answer_rx.recv().await.as_deref(),
        Some("Ответ.")
    );
    assert_eq!(summary_rx.recv().await, None);
    server.await??;
    Ok(())
}

#[tokio::test]
async fn gemini_json_keeps_unmarked_answer_and_ignores_signatures()
-> Result<()> {
    use super::super::generation::ReasoningSummary;
    for (body, expected_summary, expected_answer) in [
        (
            r#"{"choices":[{"message":{"content":"<thought>Сводка.</thought>Ответ.","extra_content":{"google":{"thought":true,"thought_signature":"opaque"}}}}]}"#,
            Some("Сводка."),
            "Ответ.",
        ),
        (
            r#"{"choices":[{"message":{"content":"<thought>пример XML</thought>","extra_content":{"google":{"thought_signature":"opaque"}}}}]}"#,
            None,
            "<thought>пример XML</thought>",
        ),
    ] {
        let address =
            spawn_reply(200, "application/json", body)
                .await;
        let response =
            reqwest::get(format!("http://{address}"))
                .await?;
        let (summaries, mut summary_rx) =
            tokio::sync::mpsc::unbounded_channel();
        let reply = ReasoningSummary::scope(
            None,
            move |text| {
                let _ = summaries.send(text.to_string());
            },
            read_chat_response(
                response,
                &CancellationToken::new(),
                tokio::sync::mpsc::unbounded_channel().0,
                false,
                &mut Usage::default(),
                Some(GeminiThoughts::default()),
            ),
        )
        .await?;
        assert_eq!(reply.text, expected_answer);
        assert_eq!(
            summary_rx.recv().await.as_deref(),
            expected_summary
        );
    }
    Ok(())
}

#[tokio::test]
async fn only_public_reasoning_summaries_reach_the_work_log()
 {
    let (summaries, mut received) =
        tokio::sync::mpsc::unbounded_channel();
    super::super::generation::ReasoningSummary::scope(
            None,
            move |text| { let _ = summaries.send(text.to_owned()); },
            async {
                let mut usage = Usage::default();
                let (content, _) = decode_line(
                    r#"data: {"choices":[{"delta":{"reasoning_content":"private","reasoning":"also private","reasoning_details":[{"type":"reasoning.text","text":"hidden"},{"type":"reasoning.summary","summary":"Проверяю "}]}}]}"#,
                    &mut usage,
                )
                .unwrap();
                assert_eq!(content, None);
                report_reasoning_summary(&json!({"reasoning_summary": "данные."}));
                report_reasoning_summary(&json!({"reasoning_details":[{"type":"reasoning.text","text":"private only"}]}));
            },
        )
        .await;
    assert_eq!(
        received.recv().await.as_deref(),
        Some("Проверяю ")
    );
    assert_eq!(
        received.recv().await.as_deref(),
        Some("данные.")
    );
    assert_eq!(received.recv().await, None);
}

fn test_store() -> Store {
    Store::new(
        Database::open(":memory:", &"a".repeat(64))
            .unwrap(),
    )
}

fn config(url: &str, model: &str, key: &str) -> ApiConfig {
    ApiConfig {
        url: url.into(),
        model: model.into(),
        key: key.into(),
        http_private: false,
    }
}

#[test]
fn edit_keeps_preset_selection_and_scopes_the_saved_key() {
    let store = test_store();
    let first = config(
        "https://first.example/v1",
        "first",
        "first-key",
    );
    let second = config(
        "https://second.example/v1",
        "second",
        "second-key",
    );
    save_configuration(&store, &first).unwrap();
    save_configuration(&store, &second).unwrap();
    let models = saved_models(&store).unwrap();
    let (first_id, second_id) =
        (&models[0].id, &models[1].id);
    let renamed = config(&first.url, "renamed", "");

    assert_eq!(
        update_saved_model(&store, first_id, &renamed)
            .unwrap(),
        None
    );
    assert_eq!(
        selected_configuration(&store).unwrap(),
        second
    );
    assert!(
        update_saved_model(
            &store,
            first_id,
            &config(
                &second.url,
                &second.model,
                "different"
            )
        )
        .is_err()
    );
    assert_eq!(
        select_saved_model(&store, first_id).unwrap(),
        "renamed"
    );
    assert_eq!(
        selected_configuration(&store).unwrap().key,
        "first-key"
    );

    let moved =
        config("https://third.example/v1", "new", "");
    assert!(
        update_saved_model(&store, first_id, &moved)
            .is_err()
    );
    let moved = ApiConfig {
        key: "third-key".into(),
        ..moved
    };
    assert_eq!(
        update_saved_model(&store, first_id, &moved)
            .unwrap()
            .as_deref(),
        Some("new")
    );
    assert_eq!(
        selected_configuration(&store).unwrap(),
        moved
    );
    assert_eq!(
        saved_models(&store)
            .unwrap()
            .iter()
            .map(|model| &model.id)
            .collect::<Vec<_>>(),
        vec![first_id, second_id]
    );
}

#[test]
fn same_model_on_two_providers_has_independent_presets() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("presets.db");
    let db_key = "a".repeat(64);
    let store =
        Store::new(Database::open(&path, &db_key).unwrap());
    let first = config(
        " HTTPS://ONE.EXAMPLE:443/v1/// ",
        " shared ",
        " first-secret ",
    );
    let second = config(
        "https://two.example/v1",
        "shared",
        "second-secret",
    );
    save_configuration(&store, &first).unwrap();
    let first_id =
        saved_models(&store).unwrap()[0].id.clone();
    save_configuration(&store, &second).unwrap();
    drop(store);

    let store =
        Store::new(Database::open(&path, &db_key).unwrap());
    let models = saved_models(&store).unwrap();
    assert_eq!(models.len(), 2);
    assert_eq!(
        models[0],
        SavedApiModel {
            account: String::new(),
            id: first_id.clone(),
            url: "https://one.example/v1".into(),
            model: "shared".into(),
            selected: false,
            http_private: false,
        }
    );
    assert_ne!(models[1].id, first_id);
    assert!(models[1].selected);
    assert_eq!(
        selected_configuration(&store).unwrap(),
        second
    );
    assert_eq!(
        select_saved_model(&store, &first_id).unwrap(),
        "shared"
    );
    assert_eq!(
        selected_configuration(&store).unwrap().key,
        "first-secret"
    );

    save_configuration(
        &store,
        &config("https://one.example/v1", "shared", ""),
    )
    .unwrap();
    let updated = saved_models(&store).unwrap();
    assert_eq!(updated.len(), 2);
    assert_eq!(updated[0].id, first_id);
    assert!(updated[0].selected);
    assert!(
        selected_configuration(&store)
            .unwrap()
            .key
            .is_empty()
    );
    select_saved_model(&store, &models[1].id).unwrap();
    assert_eq!(
        selected_configuration(&store).unwrap(),
        second
    );
}

#[test]
fn legacy_migration_keeps_local_selection_until_explicit_api_selection()
 {
    let store = test_store();
    let legacy = config(
        "https://legacy.example/v1/",
        " old ",
        "legacy-secret",
    );
    store.write(KEY, &legacy).unwrap();
    assert_eq!(configuration(&store).unwrap(), legacy);
    store
        .with(|db| {
            db.set_setting(PROVIDER_KEY, "local")?;
            db.set_setting("chat_model", "local.gguf")?;
            Ok(())
        })
        .unwrap();

    let migrated = saved_models(&store).unwrap();
    assert_eq!(migrated.len(), 1);
    assert_eq!(
        migrated[0].url,
        "https://legacy.example/v1"
    );
    assert_eq!(migrated[0].model, "old");
    assert!(!migrated[0].selected);
    assert_eq!(saved_models(&store).unwrap(), migrated);
    assert_eq!(
        store.read::<ApiConfig>(KEY).unwrap(),
        ApiConfig::default()
    );
    assert!(!is_api_selected(&store).unwrap());
    assert!(selected_configuration(&store).is_err());
    assert_eq!(
        select_saved_model(&store, &migrated[0].id)
            .unwrap(),
        "old"
    );
    assert_eq!(
        selected_configuration(&store).unwrap(),
        legacy.validate().unwrap()
    );
    assert_eq!(
        store
            .with(|db| Ok(db.get_setting("chat_model")?))
            .unwrap()
            .as_deref(),
        Some("local.gguf")
    );
}

#[test]
fn active_legacy_api_cannot_be_removed_until_switching() {
    let store = test_store();
    let legacy = config(
        "https://legacy.example",
        "old",
        "deleted-secret",
    );
    store.write(KEY, &legacy).unwrap();
    store
        .with(|db| {
            db.set_setting(PROVIDER_KEY, "api")?;
            Ok(())
        })
        .unwrap();
    let models = saved_models(&store).unwrap();
    assert!(models[0].selected);
    assert!(
        remove_saved_model(&store, &models[0].id).is_err()
    );
    assert_eq!(
        selected_configuration(&store).unwrap(),
        legacy
    );

    let replacement =
        config("https://new.example", "new", "");
    save_configuration(&store, &replacement).unwrap();
    remove_saved_model(&store, &models[0].id).unwrap();
    assert_eq!(saved_models(&store).unwrap().len(), 1);
    assert!(
        select_saved_model(&store, &models[0].id).is_err()
    );
    assert_eq!(
        selected_configuration(&store).unwrap(),
        replacement
    );
    assert_eq!(
        store.read::<ApiConfig>(KEY).unwrap(),
        ApiConfig::default()
    );
    assert!(
        !store
            .with(|db| Ok(db
                .get_setting(SAVED_MODELS_KEY)?
                .unwrap()))
            .unwrap()
            .contains("deleted-secret")
    );
}

#[test]
fn removing_inactive_current_preset_does_not_restore_legacy()
 {
    let store = test_store();
    store
        .write(
            KEY,
            &config(
                "https://legacy.example",
                "old",
                "legacy-secret",
            ),
        )
        .unwrap();
    let models = saved_models(&store).unwrap();
    assert!(!models[0].selected);
    assert!(!is_api_selected(&store).unwrap());
    remove_saved_model(&store, &models[0].id).unwrap();
    assert!(saved_models(&store).unwrap().is_empty());
    assert_eq!(
        configuration(&store).unwrap(),
        ApiConfig::default()
    );
    assert!(!is_api_selected(&store).unwrap());
    assert_eq!(
        store.read::<ApiConfig>(KEY).unwrap(),
        ApiConfig::default()
    );
}
/// Проверяет ограничения адреса API и запрет credentials в URL.
#[test]
fn url_rejects_remote_http_credentials_and_query() {
    for url in [
        "http://example.com/v1",
        "https://u:p@example.com/v1",
        "https://example.com/v1?key=secret",
    ] {
        assert!(
            ApiConfig {
                url: url.into(),
                model: "m".into(),
                key: String::new(),
                http_private: false
            }
            .validate()
            .is_err()
        );
    }
    assert!(
        ApiConfig {
            url: "http://localhost:8080/v1".into(),
            model: "m".into(),
            key: String::new(),
            http_private: false
        }
        .validate()
        .is_ok()
    );
}

/// Частная сеть: HTTP только после явного доверия; публичный HTTP и имена
/// хостов запрещены даже с флагом.
#[test]
fn http_requires_explicit_trust_outside_loopback() {
    let ok = |url: &str, trust: bool| {
        ApiConfig {
            url: url.into(),
            model: "m".into(),
            key: String::new(),
            http_private: trust,
        }
        .validate()
    };
    assert!(ok("https://example.com/v1", false).is_ok());
    for url in [
        "http://localhost:8080/v1",
        "http://127.0.0.1:8080/v1",
        "http://[::1]:8080/v1",
    ] {
        assert!(ok(url, false).is_ok(), "{url}");
    }
    for url in [
        "http://10.42.0.2:8080/v1",
        "http://192.168.1.5:8080/v1",
        "http://172.16.0.9/v1",
        "http://172.31.255.1/v1",
        "http://169.254.3.2/v1",
        "http://[fd00::1]:8080/v1",
    ] {
        assert!(ok(url, false).is_err(), "{url}");
        let validated = ok(url, true).unwrap();
        assert_eq!(
            validated.url,
            url.trim_end_matches('/')
        );
        assert!(validated.http_private, "{url}");
    }
    assert!(ok("http://8.8.8.8/v1", true).is_err());
    assert!(
        ok("http://server.local:8080/v1", true).is_err()
    );
    let https = ApiConfig {
        url: "https://example.com/v1".into(),
        model: "m".into(),
        key: String::new(),
        http_private: true,
    };
    assert!(!https.validate().unwrap().http_private);
    assert!(private_http_hint("http://10.42.0.2:8080/v1"));
    assert!(!private_http_hint("http://127.0.0.1:8080/v1"));
    assert!(!private_http_hint("https://example.com/v1"));
}

/// Недоверенная модель хранится, но не используется; доверие отзывается сбросом флага.
#[test]
fn stored_private_http_stays_usable_only_after_trust() {
    let store = test_store();
    let untrusted = ApiConfig {
        url: "http://10.42.0.2:8080/v1".into(),
        model: "lan".into(),
        key: String::new(),
        http_private: false,
    };
    save_configuration(&store, &untrusted).unwrap();
    let error = selected_configuration(&store)
        .unwrap_err()
        .to_string();
    assert!(error.contains("явного доверия"), "{error}");
    let trusted = ApiConfig {
        http_private: true,
        ..untrusted
    };
    save_configuration(&store, &trusted).unwrap();
    let selected = selected_configuration(&store).unwrap();
    assert_eq!(selected.url, "http://10.42.0.2:8080/v1");
    assert!(selected.http_private);
    assert!(saved_models(&store).unwrap()[0].http_private);
}
#[test]
fn quick_http_confirmation_only_trusts_the_displayed_preset()
 {
    let store = test_store();
    let local = config(
        "http://10.42.0.1:8080/v1",
        "lan",
        "lan-key",
    );
    let cloud = config(
        "https://example.com/v1",
        "cloud",
        "cloud-key",
    );
    save_configuration(&store, &local).unwrap();
    save_configuration(&store, &cloud).unwrap();
    let models = saved_models(&store).unwrap();
    let id = &models[0].id;
    assert!(select_saved_model(&store, id).is_err());
    assert!(
        trust_and_select_saved_model(
            &store,
            id,
            "http://10.42.0.2:8080/v1"
        )
        .is_err()
    );
    assert!(
        trust_and_select_saved_model(
            &store,
            &models[1].id,
            &cloud.url
        )
        .is_err()
    );
    assert_eq!(
        selected_configuration(&store).unwrap(),
        cloud
    );
    assert_eq!(saved_models(&store).unwrap(), models);
    assert_eq!(
        trust_and_select_saved_model(
            &store, id, &local.url
        )
        .unwrap(),
        "lan"
    );
    let mut trusted = local;
    trusted.http_private = true;
    assert_eq!(
        selected_configuration(&store).unwrap(),
        trusted
    );
    let models = saved_models(&store).unwrap();
    assert!(models[0].http_private);
    assert!(!models[1].http_private);
    select_saved_model(&store, &models[1].id).unwrap();
    assert_eq!(
        select_saved_model(&store, id).unwrap(),
        "lan"
    );
}

/// Мини-сервер для диагностики: один запрос, фиксированный ответ.
async fn spawn_reply(
    status: u16,
    content_type: &'static str,
    body: &'static str,
) -> std::net::SocketAddr {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener =
        tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut stream, _) =
            listener.accept().await.unwrap();
        let mut buffer = [0u8; 4096];
        let _ = stream.read(&mut buffer).await;
        let response = format!(
            "HTTP/1.1 {status} T\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(response.as_bytes()).await;
    });
    address
}

#[tokio::test]
async fn usage_is_recorded_once_per_reply_across_model_steps()
 {
    let usage = metrics::Accumulator::default();
    let sse = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"Step one\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":1}}\n\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":10,\"prompt_tokens_details\":{\"cached_tokens\":6},\"completion_tokens\":3}}\n\n",
        "data: [DONE]\n\n",
    );
    let json = r#"{"choices":[{"message":{"content":"Step two"}}],"usage":{"prompt_tokens":20,"prompt_cache_hit_tokens":12,"completion_tokens":5}}"#;
    for (kind, body) in [
        ("text/event-stream", sse),
        ("application/json", json),
    ] {
        let address = spawn_reply(200, kind, body).await;
        let accumulator = usage.clone();
        tokio::spawn(async move {
                let (updates, _) = tokio::sync::mpsc::unbounded_channel();
                generate_chat_reply(
                    config(&format!("http://{address}/v1"), "m", ""),
                    vec![json!({"role":"user","content":"Next step"})],
                    CancellationToken::new(), updates, false, Some(&accumulator),
                ).await.unwrap()
            }).await.unwrap();
    }
    let (last, totals) = usage.snapshot();
    assert_eq!(
        (totals.calls, totals.input, totals.output),
        (2, 30, 8)
    );
    assert_eq!(totals.cached_input, 18);
    assert!(totals.exact());
    assert!(matches!(
        last.unwrap().context,
        ContextTokens::Input(20)
    ));
}

#[tokio::test]
async fn check_connection_reports_models_auth_and_incompatible_api()
 {
    let address = spawn_reply(
        200,
        "application/json",
        r#"{"data":[{"id":"qwen"},{"id":"llama"}]}"#,
    )
    .await;
    let models = check_connection(&config(
        &format!("http://{address}/v1"),
        "qwen",
        "",
    ))
    .await
    .unwrap();
    assert_eq!(models, ["qwen", "llama"]);

    let address = spawn_reply(
        401,
        "application/json",
        r#"{"error":"bad key"}"#,
    )
    .await;
    let error = check_connection(&config(
        &format!("http://{address}/v1"),
        "m",
        "",
    ))
    .await
    .unwrap_err()
    .to_string();
    assert!(error.contains("Ключ не принят"), "{error}");

    let address =
        spawn_reply(200, "text/html", "<html>hi</html>")
            .await;
    let error = check_connection(&config(
        &format!("http://{address}/v1"),
        "m",
        "",
    ))
    .await
    .unwrap_err()
    .to_string();
    assert!(error.contains("не является JSON"), "{error}");
}

#[tokio::test]
async fn check_connection_reports_refused_connection() {
    let listener =
        tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let error = check_connection(&config(
        &format!("http://{address}/v1"),
        "m",
        "",
    ))
    .await
    .unwrap_err()
    .to_string();
    assert!(error.contains("отклонено"), "{error}");
}

/// Публичный HTTP не проверяется сетью: отклоняется валидацией.
#[tokio::test]
async fn check_connection_never_contacts_a_disallowed_host()
{
    let error = check_connection(&config(
        "http://8.8.8.8/v1",
        "m",
        "",
    ))
    .await
    .unwrap_err()
    .to_string();
    assert!(error.contains("HTTPS"), "{error}");
}

#[test]
fn retry_is_scoped_to_google_and_respects_retry_after() {
    let google = "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions";
    assert!(is_google_ai_studio(&google.parse().unwrap()));
    let other = google.replace(
        "googleapis.com",
        "googleapis.com.example.org",
    );
    assert!(!is_google_ai_studio(&other.parse().unwrap()));

    let mut headers = reqwest::header::HeaderMap::new();
    assert_eq!(
        retry_delay(&headers, 1),
        Some(Duration::from_secs(1))
    );
    headers.insert(
        reqwest::header::RETRY_AFTER,
        "5".parse().unwrap(),
    );
    assert_eq!(
        retry_delay(&headers, 2),
        Some(Duration::from_secs(5))
    );
    headers.insert(
        reqwest::header::RETRY_AFTER,
        "60".parse().unwrap(),
    );
    assert_eq!(retry_delay(&headers, 2), None);
}

#[test]
fn nullable_provider_error_preserves_text_and_rejects_real_errors()
-> Result<()> {
    let mut usage = Usage::default();
    let (text, done) = decode_line(
        r#"data: {"error":null,"choices":[{"delta":{"content":"Готово"}}]}"#,
        &mut usage,
    )?;
    assert_eq!(text.as_deref(), Some("Готово"));
    assert!(!done);
    for error in [
        json!("input_audio not supported SECRET"),
        json!({"message":"SECRET","param":"messages.1.input_audio"}),
    ] {
        let event =
            format!("data: {}", json!({"error":error}));
        let msg = decode_line(&event, &mut usage)
            .unwrap_err()
            .to_string();
        assert!(msg.contains("Модель Live"));
        assert!(!msg.contains("SECRET"));
    }
    assert!(
        messages::check_provider_error(
            &json!({"error":{"code":"invalid_api_key"}})
        )
        .unwrap_err()
        .to_string()
        .contains("ключ")
    );
    Ok(())
}

#[test]
fn final_stream_event_can_carry_usage_without_choices()
-> Result<()> {
    let mut usage = Usage::default();
    let (text, done) = decode_line(
        r#"data: {"choices":[{"delta":{"content":"Привет"}}],"usage":null}"#,
        &mut usage,
    )?;
    assert_eq!(text.as_deref(), Some("Привет"));
    assert!(!done);
    assert!(usage.prompt.is_none());

    let (text, done) = decode_line(
        r#"data: {"choices":[],"usage":{"prompt_tokens":128,"completion_tokens":9,"total_tokens":137},"timings":{"predicted_per_second":12.5}}"#,
        &mut usage,
    )?;
    assert!(text.is_none());
    assert!(!done);
    assert!(decode_line("data: [DONE]", &mut usage)?.1);
    assert_eq!(usage.prompt, Some(128));
    assert_eq!(usage.completion, Some(9));
    assert_eq!(usage.tokens_per_second, Some(12.5));
    assert_eq!(usage.context_length, None);
    usage.update(&json!({"context_length": 8192}));
    usage.update(&json!({"context_length": 0}));
    assert_eq!(usage.context_length, Some(8192));
    Ok(())
}

#[test]
fn only_known_endpoints_are_sent_the_usage_option() {
    for (url, supported) in [
        (
            "https://api.openai.com/v1/chat/completions",
            true,
        ),
        (
            "https://openrouter.ai/api/v1/chat/completions",
            true,
        ),
        (
            "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
            true,
        ),
        (
            "https://api.openai.com.example.org/v1/chat/completions",
            false,
        ),
        (
            "http://127.0.0.1:8080/v1/chat/completions",
            false,
        ),
    ] {
        assert_eq!(
            supports_usage_option(&url.parse().unwrap()),
            supported,
            "{url}"
        );
    }
}

#[tokio::test]
async fn temporary_503_is_retried_before_streaming() {
    use tokio::io::{
        AsyncBufReadExt, AsyncWriteExt, BufReader,
    };

    let server =
        tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap();
    let url = format!(
        "http://{}/chat/completions",
        server.local_addr().unwrap()
    );
    let mock = tokio::spawn(async move {
        for status in [
            "503 Service Unavailable",
            "503 Service Unavailable",
            "200 OK",
        ] {
            let (socket, _) =
                server.accept().await.unwrap();
            let mut socket = BufReader::new(socket);
            loop {
                let mut line = String::new();
                assert_ne!(
                    socket
                        .read_line(&mut line)
                        .await
                        .unwrap(),
                    0
                );
                if line == "\r\n" {
                    break;
                }
            }
            socket.get_mut().write_all(format!(
                    "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                ).as_bytes()).await.unwrap();
        }
    });
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let request = client.post(url).build().unwrap();
    let response = send_request(
        &client,
        request,
        true,
        true,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    mock.await.unwrap();
}

/// Проверяет разбор фрагментированного UTF-8 и переводов CRLF в SSE.
#[test]
fn stream_survives_fragmented_unicode_and_crlf() {
    let raw = "data: {\"choices\":[{\"delta\":{\"content\":\"Привет\"}}]}\r\n\r\ndata: [DONE]";
    let mut decoder = EventDecoder::default();
    let mut lines = Vec::new();
    for byte in raw.as_bytes() {
        lines.extend(decoder.push(&[*byte]).unwrap());
    }
    lines.extend(decoder.finish().unwrap());
    let mut usage = Usage::default();
    assert_eq!(
        decode_line(&lines[0], &mut usage)
            .unwrap()
            .0
            .as_deref(),
        Some("Привет")
    );
    assert!(decode_line(&lines[2], &mut usage).unwrap().1);
}

#[test]
fn cache_key_tracks_the_system_prefix_only_on_openai() {
    let url = "https://api.openai.com/v1/chat/completions"
        .parse()
        .unwrap();
    let mut body = json!({"model":"m","messages":[{"role":"system","content":"a".repeat(1024)},{"role":"user","content":"one"}]});
    let key =
        client::prompt_cache_key(&url, &body).unwrap();
    body["messages"]
        .as_array_mut()
        .unwrap()
        .push(json!({"role":"user","content":"two"}));
    assert_eq!(
        client::prompt_cache_key(&url, &body).unwrap(),
        key
    );
    body["messages"][0]["content"] =
        json!("a".repeat(1025));
    assert_ne!(
        client::prompt_cache_key(&url, &body).unwrap(),
        key
    );
    assert!(client::prompt_cache_key(&"https://api.openai.com.example/v1/chat/completions".parse().unwrap(),&body).is_none());
}

#[test]
fn compatible_cache_counts_are_bounded() {
    let mut usage = Usage::default();
    usage.update(
        &json!({"timings":{"cache_n":15,"prompt_n":5}}),
    );
    assert_eq!(
        (usage.prompt, usage.cached_prompt),
        (Some(20), Some(15))
    );
    usage.update(&json!({"usage":{"input_tokens":10,"input_tokens_details":{"cached_tokens":8}}}));
    assert_eq!(
        (usage.prompt, usage.cached_prompt),
        (Some(10), Some(8))
    );
    usage.update(
        &json!({"usage":{"cached_tokens":u64::MAX}}),
    );
    assert_eq!(usage.cached_prompt, None);
}

#[test]
fn provider_error_text_is_never_echoed() {
    for (error, expected) in [
        (
            json!({"message":"Invalid token SECRET"}),
            "Ошибка API: запрос отклонён провайдером",
        ),
        (
            json!("Invalid token SECRET"),
            "Ошибка API: запрос отклонён провайдером",
        ),
        (
            json!({"code":"bad_request","message":"SECRET"}),
            "Ошибка API: запрос отклонён провайдером (bad_request)",
        ),
        (
            json!({"code":"key SECRET"}),
            "Ошибка API: запрос отклонён провайдером",
        ),
    ] {
        let message = messages::check_provider_error(
            &json!({"error": error}),
        )
        .unwrap_err()
        .to_string();
        assert_eq!(message, expected);
    }
}
