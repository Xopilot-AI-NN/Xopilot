// Проверяю работу единого адаптивного координатора, зависимые волны специалистов,
// передачу результатов между специалистами, отмену, права и сохранение настроек.
use anyhow::Result;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::mpsc,
};
use tokio_util::sync::CancellationToken;
use xopilot::services::{
    agent::{
        self, ContextData, Event, Settings, TeamSignal,
    },
    agent_modes::{self, Depth},
    api_chat::ApiConfig,
    db::Store,
    generation::Configuration,
};

/// Совместимый mock-сервер отвечает координатору, исследователям и исполнителю независимо.
async fn server_with_plan(
    plan_reply: String,
) -> Result<(
    Configuration,
    Arc<Mutex<Vec<Value>>>,
    tokio::task::JoinHandle<()>,
)> {
    let listener =
        tokio::net::TcpListener::bind("127.0.0.1:0")
            .await?;
    let url =
        format!("http://{}/v1", listener.local_addr()?);
    let records = Arc::new(Mutex::new(Vec::new()));
    let requests = records.clone();
    let task = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) =
                listener.accept().await
            else {
                break;
            };
            let requests = requests.clone();
            let plan_reply = plan_reply.clone();
            tokio::spawn(async move {
                let mut bytes = Vec::new();
                let mut chunk = [0; 4096];
                let body = loop {
                    let n = stream
                        .read(&mut chunk)
                        .await
                        .unwrap();
                    if n == 0 {
                        return;
                    }
                    bytes.extend_from_slice(&chunk[..n]);
                    if let Some(start) = bytes
                        .windows(4)
                        .position(|w| w == b"\r\n\r\n")
                    {
                        let headers =
                            String::from_utf8_lossy(
                                &bytes[..start],
                            );
                        let size: usize = headers
                            .lines()
                            .find_map(|s| {
                                s.to_lowercase()
                                    .strip_prefix(
                                        "content-length:",
                                    )
                                    .map(|s| {
                                        s.trim()
                                            .parse()
                                            .unwrap()
                                    })
                            })
                            .unwrap();
                        if bytes.len() >= start + 4 + size {
                            break serde_json::from_slice::<
                                Value,
                            >(
                                &bytes[start + 4
                                    ..start + 4 + size],
                            )
                            .unwrap();
                        }
                    }
                };
                requests.lock().unwrap().push(body.clone());
                let system = body["messages"][0]["content"]
                    .as_str()
                    .unwrap();
                let content = if system
                    .contains("You coordinate a team")
                {
                    plan_reply
                } else if system.contains(
                    "Give a short public work plan",
                ) {
                    "Проверю данные и результат".to_owned()
                } else if system
                    .contains("research specialist")
                {
                    let read = body["messages"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|m| {
                            m["role"] == "assistant"
                                && m["content"]
                                    .as_str()
                                    .is_some_and(|s| {
                                        s.contains(
                                            "list_canvases",
                                        )
                                    })
                        });
                    if read {
                        json!({"final":"Находка специалиста: список документов проверен"}).to_string()
                    } else {
                        json!({"tool":"list_canvases","arguments":{}}).to_string()
                    }
                } else {
                    tokio::time::sleep(
                        std::time::Duration::from_millis(
                            90,
                        ),
                    )
                    .await;
                    let note = body["messages"]
                        .to_string()
                        .contains("Добавь проверку");
                    json!({"final":if note {"Уточнённый ответ"} else {"Итог задачи"}}).to_string()
                };
                let payload = json!({"choices":[{"message":{"content":content}}]}).to_string();
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                );
                let _ = stream
                    .write_all(header.as_bytes())
                    .await;
                let _ = stream
                    .write_all(payload.as_bytes())
                    .await;
            });
        }
    });
    Ok((
        Configuration::Api(ApiConfig {
            url,
            model: "modes-test".into(),
            key: String::new(),
            http_private: false,
        }),
        records,
        task,
    ))
}

async fn server() -> Result<(
    Configuration,
    Arc<Mutex<Vec<Value>>>,
    tokio::task::JoinHandle<()>,
)> {
    server_with_plan(
        json!({"specialists":[],"verification_rounds":0})
            .to_string(),
    )
    .await
}

/// Простой запрос: координатор выбирает 0 специалистов и идёт напрямую в исполнителя.
#[tokio::test]
async fn adaptive_agent_runs_directly_when_team_not_needed()
-> Result<()> {
    let directory = tempfile::tempdir()?;
    let store =
        Store::new(advanced_xopilot::db::Database::open(
            directory.path().join("test.db"),
            "key",
        )?);
    let chat =
        store.with(|db| Ok(db.create_chat("Тест")?))?;
    let (config, requests, server) = server().await?;
    let (events, mut traces) = mpsc::unbounded_channel();
    let (updates, _) = mpsc::unbounded_channel();
    let answer = agent_modes::run(
        config,
        vec![
            json!({"role":"system","content":"Инструкции"}),
            json!({"role":"user","content":"Сколько будет 2+2?"}),
        ],
        CancellationToken::new(),
        updates,
        ContextData {
            store,
            chat,
            workspace: Default::default(),
            settings: Settings {
                enabled: true,
                depth: Depth::Medium,
                ..Default::default()
            },
            control: Default::default(),
            events,
        },
    )
    .await?;
    assert_eq!(answer, "Итог задачи");
    let requests = requests.lock().unwrap();
    // 1 запрос координатору + 1 запрос исполнителю; исследователей не создано.
    assert_eq!(requests.len(), 2);
    assert!(!requests.iter().any(|r| {
        r["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("research specialist")
    }));
    let mut saw_team_plan = false;
    while let Ok(event) = traces.try_recv() {
        if matches!(
            event,
            Event::Team(TeamSignal::Plan { .. })
        ) {
            saw_team_plan = true;
        }
    }
    assert!(!saw_team_plan);
    server.abort();
    Ok(())
}

#[tokio::test]
async fn manual_thinking_runs_selected_checks_without_enabling_agent()
-> Result<()> {
    let directory = tempfile::tempdir()?;
    let store =
        Store::new(advanced_xopilot::db::Database::open(
            directory.path().join("test.db"),
            "key",
        )?);
    let chat =
        store.with(|db| Ok(db.create_chat("Тест")?))?;
    let (config, requests, server) = server().await?;
    let (events, mut traces) = mpsc::unbounded_channel();
    let (updates, _) = mpsc::unbounded_channel();
    agent_modes::run(
        config,
        vec![
            json!({"role":"system","content":"Инструкции"}),
            json!({"role":"user","content":"Сколько будет 2+2?"}),
        ],
        CancellationToken::new(),
        updates,
        ContextData {
            store,
            chat,
            workspace: Default::default(),
            settings: Settings { verification: Some(Depth::High), ..Default::default() },
            control: Default::default(),
            events,
        },
    ).await?;
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 4);
    for request in &requests[..3] {
        assert!(
            request["messages"][0]["content"]
                .as_str()
                .unwrap()
                .contains("Give a short public work plan")
        );
    }
    let reply_context = &requests[3]["messages"];
    assert_eq!(reply_context[0]["content"], "Инструкции");
    assert_eq!(
        reply_context[2]["content"],
        "Сколько будет 2+2?"
    );
    assert!(
        reply_context[1]["content"]
            .as_str()
            .unwrap()
            .contains("Проверю данные и результат")
    );
    let mut completed = 0;
    while let Ok(event) = traces.try_recv() {
        match event {
            Event::Deliberation { state, .. }
                if state == "completed" =>
            {
                completed += 1
            }
            Event::Team(_) => panic!(
                "В обычном чате не должно быть команды"
            ),
            _ => {}
        }
    }
    assert_eq!(completed, 3);
    server.abort();
    Ok(())
}

/// Сложный запрос: координатор запускает специалистов волнами по зависимостям,
/// передаёт реальный результат первого второму, затем исполнителю и делает проверку.
#[tokio::test]
async fn adaptive_coordinator_runs_dependent_waves_and_passes_results()
-> Result<()> {
    let plan_json = json!({
        "specialists": [
            {
                "role": "Архитектор",
                "task": "Прочитай список документов",
                "depends_on": []
            },
            {
                "role": "Проверяющий",
                "task": "Проверь выводы архитектора",
                "depends_on": [0]
            }
        ],
        "verification_rounds": 1
    })
    .to_string();
    let directory = tempfile::tempdir()?;
    let store =
        Store::new(advanced_xopilot::db::Database::open(
            directory.path().join("test.db"),
            "key",
        )?);
    let chat =
        store.with(|db| Ok(db.create_chat("Тест")?))?;
    let (config, requests, server) =
        server_with_plan(plan_json).await?;
    let (events, mut traces) = mpsc::unbounded_channel();
    let (updates, _) = mpsc::unbounded_channel();
    let content = json!([
        {"type":"text","text":"Проверь список документов"},
        {"type":"image_url","image_url":{"url":"data:image/png;base64,ZmFrZQ=="}}
    ]);
    let answer = agent_modes::run(
        config,
        vec![
            json!({"role":"system","content":"Системные инструкции"}),
            json!({"role":"user","content":content}),
        ],
        CancellationToken::new(),
        updates,
        ContextData {
            store,
            chat,
            workspace: Default::default(),
            settings: Settings {
                enabled: true,
                depth: Depth::Medium,
                ..Default::default()
            },
            control: Default::default(),
            events,
        },
    )
    .await?;
    assert_eq!(answer, "Итог задачи");
    let requests = requests.lock().unwrap();
    let workers: Vec<&Value> = requests
        .iter()
        .filter(|r| {
            let prompt = r["messages"][0]["content"]
                .as_str()
                .unwrap();
            if !prompt.contains("research specialist") {
                return false;
            }
            assert!(prompt.contains("Research-only mode"));
            assert!(prompt.contains("- list_canvases {}"));
            for unavailable in [
                "write_project_file",
                "run_project_command",
                "create_canvas",
                "update_canvas",
                "save_memory",
            ] {
                assert!(
                    !prompt.contains(unavailable),
                    "Provider saw {unavailable}"
                );
            }
            true
        })
        .collect();
    // 2 специалиста × 2 шага (вызов list_canvases + final) = 4 запроса.
    assert_eq!(workers.len(), 4);
    // Второй специалист должен реально получить результат первого в своём контексте!
    assert!(workers.iter().any(|r| {
        let body = r["messages"].to_string();
        body.contains("Проверь выводы архитектора")
            && body.contains("Результат специалиста 1 (Архитектор)")
            && body.contains("Находка специалиста: список документов проверен")
    }));
    // Мультимедиа передаётся исследователям.
    assert!(workers.iter().all(|r| {
        r["messages"].as_array().unwrap().iter().any(|m| {
            m["content"].as_array().is_some_and(|parts| {
                parts
                    .iter()
                    .any(|p| p["type"] == "image_url")
            })
        })
    }));
    let planning_passes = requests
        .iter()
        .filter(|r| {
            r["messages"][0]["content"]
                .as_str()
                .unwrap()
                .contains("Give a short public work plan")
        })
        .count();
    assert_eq!(planning_passes, 1);
    let mut plan_count = 0;
    let mut done_summary = None;
    let mut tools = 0;
    while let Ok(event) = traces.try_recv() {
        match event {
            Event::Team(TeamSignal::Plan {
                specialists,
            }) => {
                plan_count = specialists.len();
            }
            Event::Team(TeamSignal::Done { summary }) => {
                done_summary = Some(summary);
            }
            Event::ToolStarted { id, .. }
                if id >= 10000 =>
            {
                tools += 1;
            }
            _ => {}
        }
    }
    assert_eq!(plan_count, 2);
    assert_eq!(
        done_summary.as_deref(),
        Some("Готово специалистов: 2 из 2")
    );
    assert_eq!(tools, 2);
    assert_eq!(
        [
            Depth::Light,
            Depth::Medium,
            Depth::High,
            Depth::Maximum
        ]
        .map(Depth::rounds),
        [1, 2, 3, 4]
    );
    server.abort();
    Ok(())
}

/// Отдельного специалиста можно остановить через Control, не срывая второго и задачу.
#[tokio::test]
async fn cancelling_single_specialist_keeps_others_running()
-> Result<()> {
    let listener =
        tokio::net::TcpListener::bind("127.0.0.1:0")
            .await?;
    let url =
        format!("http://{}/v1", listener.local_addr()?);
    let control = agent::Control::default();
    let cancel_handle = control.clone();
    let server = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) =
                listener.accept().await
            else {
                break;
            };
            let cancel_handle = cancel_handle.clone();
            tokio::spawn(async move {
                let mut bytes = Vec::new();
                let mut chunk = [0; 4096];
                let body = loop {
                    let n = stream
                        .read(&mut chunk)
                        .await
                        .unwrap();
                    if n == 0 {
                        return;
                    }
                    bytes.extend_from_slice(&chunk[..n]);
                    if let Some(start) = bytes
                        .windows(4)
                        .position(|w| w == b"\r\n\r\n")
                    {
                        let headers =
                            String::from_utf8_lossy(
                                &bytes[..start],
                            );
                        let size: usize = headers
                            .lines()
                            .find_map(|s| {
                                s.to_lowercase()
                                    .strip_prefix(
                                        "content-length:",
                                    )
                                    .map(|s| {
                                        s.trim()
                                            .parse()
                                            .unwrap()
                                    })
                            })
                            .unwrap();
                        if bytes.len() >= start + 4 + size {
                            break serde_json::from_slice::<
                                Value,
                            >(
                                &bytes[start + 4
                                    ..start + 4 + size],
                            )
                            .unwrap();
                        }
                    }
                };
                let system = body["messages"][0]["content"]
                    .as_str()
                    .unwrap();
                let content = if system
                    .contains("You coordinate a team")
                {
                    json!({
                        "specialists": [
                            {"role": "Медленный", "task": "Медленная проверка", "depends_on": []},
                            {"role": "Быстрый", "task": "Быстрая проверка", "depends_on": []}
                        ],
                        "verification_rounds": 0
                    })
                    .to_string()
                } else if system
                    .contains("research specialist")
                {
                    let prompt =
                        body["messages"].to_string();
                    if prompt.contains("Медленная проверка")
                    {
                        // Отменяем только первого специалиста в разгар его работы.
                        cancel_handle.cancel_specialist(0);
                        tokio::time::sleep(
                            std::time::Duration::from_secs(
                                5,
                            ),
                        )
                        .await;
                        json!({"final":"не должно дойти"})
                            .to_string()
                    } else {
                        json!({"final":"Второй завершился успешно"}).to_string()
                    }
                } else {
                    json!({"final":"Итог с одним выжившим"})
                        .to_string()
                };
                let payload = json!({"choices":[{"message":{"content":content}}]}).to_string();
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                );
                let _ = stream
                    .write_all(header.as_bytes())
                    .await;
                let _ = stream
                    .write_all(payload.as_bytes())
                    .await;
            });
        }
    });
    let config = Configuration::Api(ApiConfig {
        url,
        model: "cancel-test".into(),
        key: String::new(),
        http_private: false,
    });
    let directory = tempfile::tempdir()?;
    let store =
        Store::new(advanced_xopilot::db::Database::open(
            directory.path().join("test.db"),
            "key",
        )?);
    let chat =
        store.with(|db| Ok(db.create_chat("Тест")?))?;
    let (events, mut traces) = mpsc::unbounded_channel();
    let (updates, _) = mpsc::unbounded_channel();
    let answer = agent_modes::run(
        config,
        vec![
            json!({"role":"system","content":"Инструкции"}),
            json!({"role":"user","content":"Проверь"}),
        ],
        CancellationToken::new(),
        updates,
        ContextData {
            store,
            chat,
            workspace: Default::default(),
            settings: Settings {
                enabled: true,
                ..Default::default()
            },
            control,
            events,
        },
    )
    .await?;
    assert_eq!(answer, "Итог с одним выжившим");
    let mut done_summary = None;
    let mut cancelled_member = false;
    while let Ok(event) = traces.try_recv() {
        match event {
            Event::Team(TeamSignal::Done { summary }) => {
                done_summary = Some(summary)
            }
            Event::Team(TeamSignal::Member {
                index: 0,
                state,
                ..
            }) if state == "interrupted" => {
                cancelled_member = true
            }
            _ => {}
        }
    }
    assert!(cancelled_member);
    assert_eq!(
        done_summary.as_deref(),
        Some("Готово специалистов: 1 из 2")
    );
    server.abort();
    Ok(())
}

/// Уточнение, пришедшее во время запроса, сохраняется и учитывается до финального ответа.
#[tokio::test]
async fn running_task_accepts_note_and_closes_inbox_after_completion()
-> Result<()> {
    let directory = tempfile::tempdir()?;
    let store =
        Store::new(advanced_xopilot::db::Database::open(
            directory.path().join("test.db"),
            "key",
        )?);
    let chat =
        store.with(|db| Ok(db.create_chat("Тест")?))?;
    let (config, requests, server) = server().await?;
    let control = agent::Control::default();
    let input = control.clone();
    let (events, mut receiver) = mpsc::unbounded_channel();
    let (updates, _) = mpsc::unbounded_channel();
    let saved = store.clone();
    let task = tokio::spawn(agent_modes::run(
        config,
        vec![
            json!({"role":"system","content":"Инструкции"}),
            json!({"role":"user","content":"Исходная просьба"}),
        ],
        CancellationToken::new(),
        updates,
        ContextData {
            store,
            chat,
            workspace: Default::default(),
            settings: Settings {
                enabled: true,
                ..Default::default()
            },
            control,
            events,
        },
    ));
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        async {
            while requests.lock().unwrap().len() < 2 {
                tokio::time::sleep(
                    std::time::Duration::from_millis(5),
                )
                .await;
            }
        },
    )
    .await?;
    input.submit("Добавь проверку")?;
    assert_eq!(task.await??, "Уточнённый ответ");
    assert!(input.submit("Поздний запрос").is_err());
    assert!(
        saved
            .with(|db| Ok(db.get_messages(chat)?))?
            .iter()
            .any(|m| m.content == "Добавь проверку")
    );
    let mut applied = false;
    while let Ok(event) = receiver.try_recv() {
        if matches!(event, Event::NotesApplied { .. }) {
            applied = true;
        }
    }
    assert!(applied);
    server.abort();
    Ok(())
}

/// Исследователь не получает изменяющие инструменты и не может подставить неизвестное имя.
#[test]
fn research_permissions_are_read_only() {
    for name in [
        "write_project_file",
        "run_project_command",
        "git_project",
        "create_canvas",
        "update_canvas",
        "save_memory",
        "unknown",
    ] {
        assert!(!agent::read_only_tool(name));
    }
    assert!(agent::read_only_tool("read_project_file"));
    let control = agent::Control::default();
    for _ in 0..20 {
        control.submit("Уточнение").unwrap();
    }
    assert!(control.submit("Лишнее").is_err());
    assert_eq!(control.take_pending().len(), 20);
}

/// Выключенный агент отвечает напрямую без запуска координатора.
#[tokio::test]
async fn disabled_agent_skips_coordinator_and_tools()
-> Result<()> {
    let directory = tempfile::tempdir()?;
    let store =
        Store::new(advanced_xopilot::db::Database::open(
            directory.path().join("test.db"),
            "key",
        )?);
    let chat =
        store.with(|db| Ok(db.create_chat("Тест")?))?;
    let (config, requests, server) = server().await?;
    let (events, _) = mpsc::unbounded_channel();
    let (updates, _) = mpsc::unbounded_channel();
    agent_modes::run(
        config,
        vec![
            json!({"role":"system","content":"Обычный чат"}),
            json!({"role":"user","content":"Привет"}),
        ],
        CancellationToken::new(),
        updates,
        ContextData {
            store,
            chat,
            workspace: Default::default(),
            settings: Settings {
                enabled: false,
                ..Default::default()
            },
            control: Default::default(),
            events,
        },
    )
    .await?;
    assert_eq!(requests.lock().unwrap().len(), 1);
    server.abort();
    Ok(())
}

/// Настройки адаптивного агента переживают перезагрузку, а старые поля JSON не ломают чтение.
#[test]
fn advanced_preferences_survive_reload() -> Result<()> {
    use xopilot::services::api_chat::reasoning::Effort;
    let directory = tempfile::tempdir()?;
    let store =
        Store::new(advanced_xopilot::db::Database::open(
            directory.path().join("test.db"),
            "key",
        )?);
    let chat =
        store.with(|db| Ok(db.create_chat("Тест")?))?;
    // Имитация сохранённых настроек старого формата с mode/reasoning.
    store.write(
        &format!("agent_preferences:{chat}"),
        &json!({
            "enabled": true,
            "automatic": false,
            "max_steps": 12,
            "mode": "reinforced",
            "reasoning": true,
            "depth": "maximum",
            "thinking": "medium"
        }),
    )?;
    let restored = agent::settings(&store, chat)?;
    assert_eq!(restored.depth, Depth::Maximum);
    assert_eq!(restored.verification, Some(Depth::Medium));
    assert_eq!(restored.reasoning_effort, None);
    assert!(!restored.automatic);
    assert!(!restored.read_only);
    let settings = Settings {
        enabled: true,
        depth: Depth::High,
        verification: Some(Depth::Light),
        reasoning_effort: Some(Effort::High),
        ..Default::default()
    };
    agent::save_settings(&store, chat, &settings)?;
    let restored = agent::settings(&store, chat)?;
    assert!(restored.enabled);
    assert_eq!(restored.depth, Depth::High);
    assert_eq!(restored.verification, Some(Depth::Light));
    assert_eq!(
        restored.reasoning_effort,
        Some(Effort::High)
    );
    let control = agent::Control::default();
    control.submit("Ожидает шага")?;
    let lifetime = control.close_on_drop();
    drop(lifetime);
    assert!(control.submit("Слишком поздно").is_err());
    assert_eq!(control.take_pending(), ["Ожидает шага"]);
    Ok(())
}
