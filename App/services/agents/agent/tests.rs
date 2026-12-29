// Описание: Модульные тесты протокола, ограничений области и инструментов агента.
use crate::services::db::Store;
use crate::services::workspaces::Workspace;
use anyhow::Result;
use serde_json::json;
use std::collections::HashMap;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

#[cfg(test)]
mod protocol_tests {
    use super::super::{Reply, parse};
    /// Проверяет целые NDJSON-действия и запрещает выполнение обрывка JSON.
    #[test]
    fn complete_ndjson_actions_are_accepted_without_accepting_partial_json()
     {
        let reply=parse("{\"tool\":\"list_project_files\",\"arguments\":{}}\n{\"tool\":\"read_project_file\",\"arguments\":{\"path\":\"a.txt\"}}").unwrap();
        assert!(
            matches!(reply,Reply::Calls(calls) if calls.len()==2)
        );
        assert!(parse("{\"tool\":\"list_project_files\",\"arguments\":{}}\n{\"tool\":").is_err());
        assert!(parse("{\"final\":\"done\"}\n{\"tool\":\"list_project_files\"}").is_err());
    }
}

#[cfg(test)]
mod research_tests {
    use super::super::events::{ContextData, Event};
    use super::super::executor::execute;
    use super::super::tools::Call;
    use super::super::tools::{
        add_instructions, instructions,
    };
    use super::super::*;
    use super::*;

    #[tokio::test]
    async fn gemma_memory_tool_call_executes_and_persists_after_approval()
    -> Result<()> {
        let store = Store::new(
            advanced_xopilot::db::Database::open(
                ":memory:",
                &"a".repeat(64),
            )?,
        );
        store.write(
            "profile_v1",
            &json!({"memory":{"enabled":true,"automatic":false,"items":[]}}),
        )?;
        let chat = store.with(|db| {
            Ok(db.create_chat("Memory import")?)
        })?;
        let (events, mut receiver) =
            mpsc::unbounded_channel();
        let context = ContextData {
            store: store.clone(),
            chat,
            workspace: Workspace::default(),
            settings: Settings {
                enabled: true,
                approval_mode: ApprovalMode::Safe,
                ..Default::default()
            },
            control: Default::default(),
            events,
        };
        let call = Call {
            tool: "save_memory_batch".into(),
            arguments: json!({"items":[
                {"category":"preferences","text":"Предпочитает русский язык."},
                {"category":"work","text":"Разрабатывает Xopilot."}
            ]}),
        };
        let token = CancellationToken::new();
        let mut revisions = HashMap::new();
        let pending = execute(
            &call,
            &context,
            &token,
            &mut revisions,
        );
        let approval = async {
            let Some(Event::Approval(approval)) =
                receiver.recv().await
            else {
                panic!(
                    "Ожидалось подтверждение обновления памяти"
                );
            };
            approval.answer(true);
        };
        let (result, ()) = tokio::join!(pending, approval);
        let result = result?;
        assert_eq!(result["saved"], 2);
        assert_eq!(
            crate::services::user_memory::read(&store)?["items"]
                .as_array().unwrap().len(),
            2
        );
        Ok(())
    }

    #[tokio::test]
    async fn agent_canvas_updates_require_current_text_and_scope()
    -> Result<()> {
        use crate::services::canvases;
        let store = Store::new(
            advanced_xopilot::db::Database::open(
                ":memory:",
                &"a".repeat(64),
            )?,
        );
        let chat =
            store.with(|db| Ok(db.create_chat("Test")?))?;
        let (events, mut receiver) =
            mpsc::unbounded_channel();
        let mut context = ContextData {
            store: store.clone(),
            chat,
            workspace: Workspace::default(),
            settings: Settings {
                approval_mode: ApprovalMode::Autonomous,
                ..Default::default()
            },
            control: Default::default(),
            events,
        };
        let token = CancellationToken::new();
        let mut revisions = HashMap::new();
        let other = canvases::save_document(
            &store,
            canvases::Document {
                title: "Private".into(),
                kind: "text".into(),
                workspace_id: Some(String::new()),
                ..Default::default()
            },
        )?;
        let list = Call {
            tool: "list_canvases".into(),
            arguments: json!({}),
        };
        assert_eq!(
            execute(
                &list,
                &context,
                &token,
                &mut revisions
            )
            .await?,
            json!([])
        );
        let read = |id: &str| Call {
            tool: "read_canvas".into(),
            arguments: json!({"id":id}),
        };
        assert!(
            execute(
                &read(&other.id),
                &context,
                &token,
                &mut revisions
            )
            .await
            .is_err()
        );
        let mut doc = canvases::save_document(
            &store,
            canvases::Document {
                title: "Note".into(),
                kind: "text".into(),
                chat_id: Some(chat),
                ..Default::default()
            },
        )?;
        let items = execute(
            &list,
            &context,
            &token,
            &mut revisions,
        )
        .await?;
        assert_eq!(
            items,
            json!([{"id":doc.id,"title":"Note","kind":"text"}])
        );
        let update = Call {
            tool: "update_canvas".into(),
            arguments: json!({"id":doc.id,"content":"agent"}),
        };
        assert!(
            execute(
                &update,
                &context,
                &token,
                &mut revisions
            )
            .await
            .is_err()
        );
        execute(
            &read(&doc.id),
            &context,
            &token,
            &mut revisions,
        )
        .await?;
        doc.content = "user".into();
        let saved = canvases::save_document(&store, doc)?;
        assert!(
            execute(
                &update,
                &context,
                &token,
                &mut revisions
            )
            .await
            .is_err()
        );
        assert_eq!(
            execute(
                &read(&saved.id),
                &context,
                &token,
                &mut revisions
            )
            .await?["content"],
            "user"
        );
        assert_eq!(
            execute(
                &update,
                &context,
                &token,
                &mut revisions
            )
            .await?["content"],
            "agent"
        );
        context.settings.enabled = true;
        context.settings.approval_mode = ApprovalMode::Safe;
        let edit = Call {
            tool: "update_canvas".into(),
            arguments: json!({"id":saved.id,"content":"revised"}),
        };
        let pending = execute(
            &edit,
            &context,
            &token,
            &mut revisions,
        );
        let review = async {
            let Some(Event::Approval(approval)) =
                receiver.recv().await
            else {
                panic!("missing review")
            };
            let (before, after) =
                approval.comparison.as_deref().unwrap();
            assert_eq!(before, "agent");
            assert_eq!(after, "revised");
            let mut changed =
                canvases::list_documents(&store)
                    .unwrap()
                    .into_iter()
                    .find(|doc| doc.id == saved.id)
                    .unwrap();
            changed.content = "concurrent".into();
            canvases::save_document(&store, changed)
                .unwrap();
            approval.answer(true);
        };
        let (result, ()) = tokio::join!(pending, review);
        assert!(result.is_err());
        token.cancel();
        let run = Call {
            tool: "run_code".into(),
            arguments: json!({"language":"rhai","code":"40+2"}),
        };
        assert!(
            execute(&run, &context, &token, &mut revisions)
                .await
                .is_err()
        );
        Ok(())
    }

    #[tokio::test]
    async fn prompt_and_discovery_match_mode_and_folder()
    -> Result<()> {
        let store = Store::new(
            advanced_xopilot::db::Database::open(
                ":memory:",
                &"a".repeat(64),
            )?,
        );
        let chat =
            store.with(|db| Ok(db.create_chat("Тест")?))?;
        let root = tempfile::tempdir()?;
        let token = CancellationToken::new();
        for (attached, read_only) in [
            (false, false),
            (false, true),
            (true, false),
            (true, true),
        ] {
            let context = ContextData {
                store: store.clone(),
                chat,
                workspace: Workspace {
                    folder: if attached {
                        root.path()
                            .to_string_lossy()
                            .into_owned()
                    } else {
                        String::new()
                    },
                    ..Default::default()
                },
                settings: Settings {
                    enabled: true,
                    read_only,
                    approval_mode: crate::services::agent::ApprovalMode::Autonomous,
                    ..Default::default()
                },
                control: Default::default(),
                events: mpsc::unbounded_channel().0,
            };
            let prompt = instructions(
                &context.workspace,
                &context.settings,
                false,
            );
            let discovery = execute(
                &Call {
                    tool: "discover_tools".into(),
                    arguments: json!({}),
                },
                &context,
                &token,
                &mut HashMap::new(),
            )
            .await?;
            assert!(prompt.contains("tool"));
            assert!(prompt.contains("discover_tools"));
            let via_tool = execute(
                &Call {
                    tool: "tool".into(),
                    arguments: json!({"query": "memory"}),
                },
                &context,
                &token,
                &mut HashMap::new(),
            )
            .await?;
            let via_tool_names: Vec<&str> =
                via_tool["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|item| {
                        item["name"].as_str()
                    })
                    .collect();
            assert!(
                via_tool_names.contains(&"search_memory")
            );
            assert!(!via_tool_names.contains(&"tool"));
            assert!(
                !via_tool_names.contains(&"discover_tools")
            );
            let names: Vec<&str> = discovery["tools"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|item| item["name"].as_str())
                .collect();
            for name in [
                "list_project_files",
                "read_project_file",
                "search_project",
            ] {
                assert_eq!(
                    names.contains(&name),
                    attached,
                    "{name}"
                );
            }
            for name in
                ["git_project", "write_project_file"]
            {
                assert_eq!(
                    names.contains(&name),
                    attached && !read_only,
                    "{name}"
                );
            }
            assert!(
                !names.contains(&"run_project_command")
            );
            let error = execute(
                &Call { tool: "run_project_command".into(), arguments: json!({"argv":["sh", "-c", "exit 0"]}) },
                &context,
                &token,
                &mut HashMap::new(),
            ).await.unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("изолированный доступ")
            );
            for name in [
                "create_canvas",
                "update_canvas",
                "save_memory",
                "save_memory_batch",
            ] {
                assert_eq!(
                    names.contains(&name),
                    !read_only,
                    "{name}"
                );
            }
            for name in [
                "list_canvases",
                "read_canvas",
                "search_web",
                "read_website",
                "search_memory",
                "search_chats",
            ] {
                assert!(names.contains(&name), "{name}");
            }
            assert_eq!(
                names.contains(&"ask_user"),
                !read_only,
                "ask_user"
            );
            assert_eq!(
                names.contains(&"list_recent_chats"),
                !read_only && context.settings.enabled,
                "list_recent_chats"
            );
            if !attached {
                let error = execute(
                    &Call { tool: "read_project_file".into(), arguments: json!({"path":"example.txt"}) },
                    &context,
                    &token,
                    &mut HashMap::new(),
                ).await.unwrap_err();
                assert!(
                    error.to_string().contains(
                        "Подключите папку проекта"
                    )
                );
            }
        }
        Ok(())
    }

    #[test]
    fn instructions_do_not_modify_the_first_user_message() {
        let user = json!({"role":"user","content":"Read the attachment"});
        let mut messages = vec![user.clone()];
        add_instructions(
            &mut messages,
            &Workspace::default(),
            &Settings::default(),
            false,
        );
        assert_eq!(messages[0]["role"], "system");
        assert!(
            messages[0]["content"]
                .as_str()
                .unwrap()
                .contains("Project folder: none attached")
        );
        assert_eq!(messages[1], user);
    }

    /// Даже подставленный JSON не даёт исследователю право изменить файл при automatic=true.
    #[tokio::test]
    async fn researcher_cannot_write_even_with_automatic_permission()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("keep.txt");
        std::fs::write(&path, "old")?;
        let store = Store::new(
            advanced_xopilot::db::Database::open(
                root.path().join("test.db"),
                "key",
            )?,
        );
        let chat =
            store.with(|db| Ok(db.create_chat("Тест")?))?;
        let context = ContextData {
            store,
            chat,
            workspace: Workspace {
                folder: root
                    .path()
                    .to_string_lossy()
                    .into(),
                ..Default::default()
            },
            settings: Settings {
                read_only: true,
                approval_mode: crate::services::agent::ApprovalMode::Autonomous,
                ..Default::default()
            },
            control: Default::default(),
            events: mpsc::unbounded_channel().0,
        };
        let call = Call {
            tool: "write_project_file".into(),
            arguments: json!({"path":"keep.txt","content":"new"}),
        };
        let error = execute(
            &call,
            &context,
            &CancellationToken::new(),
            &mut HashMap::new(),
        )
        .await
        .unwrap_err();
        assert!(
            error.to_string().contains("Исследователь")
        );
        assert_eq!(std::fs::read_to_string(path)?, "old");
        Ok(())
    }

    #[tokio::test]
    async fn search_chats_defaults_to_current_chat_and_requires_approval_for_other_chats()
    -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = advanced_xopilot::db::Database::open(
            dir.path().join("xopilot.db"),
            "test-key",
        )?;
        let chat_a = db.create_chat("Чат A")?;
        let chat_b = db.create_chat("Чат B")?;
        db.add_message_full(
            chat_a,
            "user",
            "секретный маркер альфа",
            None,
            None,
            &[],
            None,
        )?;
        db.add_message_full(
            chat_b,
            "user",
            "секретный маркер бета",
            None,
            None,
            &[],
            None,
        )?;
        let store = Store::new(db);
        let token = CancellationToken::new();

        // По умолчанию search_chats ищет только в текущем чате (даже в read_only).
        let read_only_ctx = ContextData {
            store: store.clone(),
            chat: chat_a,
            workspace: Workspace::default(),
            settings: Settings {
                enabled: true,
                read_only: true,
                approval_mode: crate::services::agent::ApprovalMode::Autonomous,
                ..Default::default()
            },
            control: Default::default(),
            events: mpsc::unbounded_channel().0,
        };
        let hits = execute(
            &Call { tool: "search_chats".into(), arguments: json!({"query": "секретный маркер"}) },
            &read_only_ctx,
            &token,
            &mut HashMap::new(),
        ).await?;
        let arr = hits.as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["chat_id"], chat_a);

        assert!(execute(&Call{tool:"search_chats".into(),arguments:json!({"chat_id":chat_b,"query":""})},&read_only_ctx,&token,&mut HashMap::new()).await.is_err());
        for i in 0..9 {
            read_only_ctx.store.with(|db| {
                Ok(db.add_message_full(
                    chat_a,
                    "user",
                    &format!(
                        "{}Искомое {i}",
                        "я".repeat(450)
                    ),
                    None,
                    None,
                    &[],
                    None,
                )?)
            })?;
        }
        let compact=execute(&Call{tool:"search_chats".into(),arguments:json!({"chat_id":chat_a,"query":"искомое"})},&read_only_ctx,&token,&mut HashMap::new()).await?;
        assert_eq!(compact.as_array().unwrap().len(), 6);
        assert!(
            compact[0]["excerpt"]
                .as_str()
                .unwrap()
                .ends_with("Искомое 3")
        );
        // В read_only запрещён выход за пределы текущего чата.
        let err = execute(
            &Call { tool: "search_chats".into(), arguments: json!({"query": "бета", "include_other_chats": true}) },
            &read_only_ctx,
            &token,
            &mut HashMap::new(),
        ).await.unwrap_err();
        assert!(err.to_string().contains("текущем чате"));

        let err_list = execute(
            &Call {
                tool: "list_recent_chats".into(),
                arguments: json!({}),
            },
            &read_only_ctx,
            &token,
            &mut HashMap::new(),
        )
        .await
        .unwrap_err();
        assert!(
            err_list.to_string().contains("Исследователь")
        );

        // Даже в automatic-режиме чтение других чатов требует явного подтверждения.
        let (tx, mut rx) = mpsc::unbounded_channel();
        let auto_ctx = ContextData {
            store: store.clone(),
            chat: chat_a,
            workspace: Workspace::default(),
            settings: Settings {
                enabled: true,
                read_only: false,
                approval_mode: crate::services::agent::ApprovalMode::Autonomous,
                ..Default::default()
            },
            control: Default::default(),
            events: tx,
        };
        let deny_task = tokio::spawn(async move {
            while let Some(event) = rx.recv().await {
                if let Event::Approval(approval) = event {
                    approval.answer(false);
                    break;
                }
            }
        });
        let denied = execute(
            &Call { tool: "search_chats".into(), arguments: json!({"query": "бета", "include_other_chats": true}) },
            &auto_ctx,
            &token,
            &mut HashMap::new(),
        ).await.unwrap_err();
        deny_task.await?;
        assert!(
            denied.to_string().contains("не подтвердил")
        );

        // После явного согласия пользователя поиск по другим чатам разрешается.
        let (tx2, mut rx2) = mpsc::unbounded_channel();
        let approved_ctx = ContextData {
            store,
            chat: chat_a,
            workspace: Workspace::default(),
            settings: Settings {
                enabled: true,
                read_only: false,
                approval_mode: crate::services::agent::ApprovalMode::Autonomous,
                ..Default::default()
            },
            control: Default::default(),
            events: tx2,
        };
        let allow_task = tokio::spawn(async move {
            while let Some(event) = rx2.recv().await {
                if let Event::Approval(approval) = event {
                    approval.answer(true);
                    break;
                }
            }
        });
        let all_hits = execute(
            &Call { tool: "search_chats".into(), arguments: json!({"query": "бета", "include_other_chats": true}) },
            &approved_ctx,
            &token,
            &mut HashMap::new(),
        ).await?;
        allow_task.await?;
        let all_arr = all_hits.as_array().unwrap();
        assert_eq!(all_arr.len(), 1);
        assert_eq!(all_arr[0]["chat_id"], chat_b);
        Ok(())
    }

    #[test]
    fn permission_policy_enforces_three_modes_and_specialist_bounds()
     {
        use crate::services::agent::events::ContextData;
        use crate::services::agent::permissions::{
            self, ApprovalMode, PermissionDecision,
        };
        use serde_json::json;
        use tokio::sync::mpsc;

        let dir = tempfile::tempdir().unwrap();
        let store = crate::services::db::Store::new(
            advanced_xopilot::db::Database::open(
                dir.path().join("policy.db"),
                "key",
            )
            .unwrap(),
        );
        let chat = store
            .with(|db| Ok(db.create_chat("Тест")?))
            .unwrap();
        let (events, _) = mpsc::unbounded_channel();
        let mut ctx = ContextData {
            store,
            chat,
            workspace: Default::default(),
            settings: Settings {
                enabled: true,
                approval_mode: ApprovalMode::Manual,
                ..Default::default()
            },
            control: Default::default(),
            events,
        };

        // Manual: project reads, web reads, writes, and sensitive actions require confirmation.
        assert!(matches!(
            permissions::evaluate(
                "list_canvases",
                &json!({}),
                &ctx
            ),
            PermissionDecision::Allow
        ));
        assert!(matches!(
            permissions::evaluate(
                "read_project_file",
                &json!({"path": "a.txt"}),
                &ctx
            ),
            PermissionDecision::Confirm { .. }
        ));
        assert!(matches!(
            permissions::evaluate(
                "search_web",
                &json!({"query": "rust"}),
                &ctx
            ),
            PermissionDecision::Confirm { .. }
        ));
        assert!(matches!(
            permissions::evaluate(
                "create_canvas",
                &json!({"content": "hi"}),
                &ctx
            ),
            PermissionDecision::Confirm { .. }
        ));

        ctx.settings.enabled = false;
        for tool in ["create_canvas", "update_canvas"] {
            assert_eq!(
                permissions::evaluate(
                    tool,
                    &json!({}),
                    &ctx
                ),
                PermissionDecision::Allow
            );
        }
        for tool in ["write_project_file", "save_memory"] {
            assert!(matches!(
                permissions::evaluate(
                    tool,
                    &json!({}),
                    &ctx
                ),
                PermissionDecision::Confirm { .. }
            ));
        }
        ctx.settings.enabled = true;

        // Specialist in Manual mode asks for user confirmation for project/web reads instead of hard-denying.
        ctx.settings.read_only = true;
        assert!(matches!(
            permissions::evaluate(
                "read_project_file",
                &json!({"path": "a.txt"}),
                &ctx
            ),
            PermissionDecision::Confirm { .. }
        ));
        assert!(matches!(
            permissions::evaluate(
                "create_canvas",
                &json!({"content": "hi"}),
                &ctx
            ),
            PermissionDecision::Deny(_)
        ));
        ctx.settings.read_only = false;

        // Safe: reads allowed, writes & privileged actions require confirmation.
        ctx.settings.approval_mode = ApprovalMode::Safe;
        use crate::services::onefast_mcp;
        assert!(matches!(
            permissions::evaluate(
                "onefast_mcp",
                &json!({"name":"web_search"}),
                &ctx
            ),
            PermissionDecision::Deny(_)
        ));
        onefast_mcp::update(&ctx.store, "", |s| {
            s.confirm_web = true
        })
        .unwrap();
        assert!(matches!(
            permissions::evaluate(
                "search_web",
                &json!({"query":"rust"}),
                &ctx
            ),
            PermissionDecision::Confirm { .. }
        ));
        ctx.settings.read_only = true;
        assert!(matches!(
            permissions::evaluate(
                "search_web_advanced",
                &json!({"query":"rust"}),
                &ctx
            ),
            PermissionDecision::Confirm { .. }
        ));
        ctx.settings.read_only = false;
        onefast_mcp::update(&ctx.store, "", |s| {
            s.confirm_web = false
        })
        .unwrap();
        assert!(matches!(
            permissions::evaluate(
                "read_project_file",
                &json!({"path": "a.txt"}),
                &ctx
            ),
            PermissionDecision::Allow
        ));
        assert!(matches!(
            permissions::evaluate(
                "search_web",
                &json!({"query": "rust"}),
                &ctx
            ),
            PermissionDecision::Allow
        ));
        assert!(matches!(
            permissions::evaluate(
                "write_project_file",
                &json!({"path": "a.txt", "content": "x"}),
                &ctx
            ),
            PermissionDecision::Confirm { .. }
        ));
        assert!(
            matches!(
                permissions::evaluate(
                    "inspect_computer_folder",
                    &json!({"command": "list"}),
                    &ctx
                ),
                PermissionDecision::Confirm { .. }
            ) || matches!(
                permissions::evaluate(
                    "inspect_computer_folder",
                    &json!({"command": "list"}),
                    &ctx
                ),
                PermissionDecision::Deny(_)
            )
        );

        // Autonomous: reversible workspace writes allowed, sensitive/privacy/PC still require confirmation.
        ctx.settings.approval_mode =
            ApprovalMode::Autonomous;
        assert!(matches!(
            permissions::evaluate(
                "create_canvas",
                &json!({"content": "hi"}),
                &ctx
            ),
            PermissionDecision::Allow
        ));
        assert!(matches!(
            permissions::evaluate(
                "write_project_file",
                &json!({"path": "a.txt", "content": "x"}),
                &ctx
            ),
            PermissionDecision::Allow
        ));
        assert!(matches!(
            permissions::evaluate(
                "save_memory",
                &json!({"text": "fact"}),
                &ctx
            ),
            PermissionDecision::Confirm { .. }
        ));
        assert!(matches!(
            permissions::evaluate(
                "save_memory_batch",
                &json!({"items": [{"text": "fact", "category": "fact"}]}),
                &ctx
            ),
            PermissionDecision::Confirm { .. }
        ));
        assert!(matches!(
            permissions::evaluate(
                "list_recent_chats",
                &json!({}),
                &ctx
            ),
            PermissionDecision::Confirm { .. }
        ));
    }

    #[test]
    fn legacy_automatic_migrates_to_safe_without_elevation()
    {
        use crate::services::agent::ApprovalMode;
        assert_eq!(
            ApprovalMode::from_setting(None, false),
            ApprovalMode::Manual
        );
        assert_eq!(
            ApprovalMode::from_setting(
                Some("automatic"),
                false
            ),
            ApprovalMode::Safe
        );
        assert_eq!(
            ApprovalMode::from_setting(None, true),
            ApprovalMode::Safe
        );
        assert_eq!(
            ApprovalMode::from_setting(
                Some("autonomous"),
                false
            ),
            ApprovalMode::Autonomous
        );
    }
}
