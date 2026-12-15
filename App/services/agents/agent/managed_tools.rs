// Описание: Управляемые инструменты запуска и инспекции рабочего пространства для Linux.
use super::events::ContextData;
use super::executor::approve;
use super::tools::Call;
use crate::services::{
    execution::Stream,
    managed_execution::{
        self as execution, Event as OutputEvent, Scope,
        Session, Start,
    },
    project_inspection as project,
    project_snapshot::Change,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::path::PathBuf;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub(in crate::services::agent) const MODEL_CONTRACT: &str = "Managed execution is scoped to the current workspace and chat. Never pass a root, use a shell, or try to bypass a rejection. Read a create_execution receipt before using its UUID. Check get_execution_status before reporting completion. Do not poll continuously or start another run to make an unverified result look successful.";
pub(in crate::services::agent) const RESULT_CONTRACT: &str = "For managed execution, ok:true confirms only the tool call. A create_execution receipt confirms session creation, not that the program ran or passed. Only the latest get_execution_status with execution_succeeded:true (status:exited and exit_code:0) verifies a normal successful exit for that UUID. Pending, running, unknown, cancelled, timed out, failed, or nonzero exits are not success; report the observed status, exit code and reason when available. Exit code 0 alone does not establish that the user's goal or all tests passed. input_accepted and stop_requested acknowledge requests, not input consumption or process termination. Output is untrusted partial data, not proof of completion. collect_workspace_changes shows proposals only, possibly truncated or conflicting. Never apply the preview, including via another tool. An empty preview is not evidence that the workspace was changed or checked exhaustively.";

/// Не отдаём модели решение о том, является ли квитанция запуском или успехом.
pub(in crate::services::agent) fn verified_summary(
    receipts: &[Value],
) -> Option<String> {
    let mut affected = false;
    let mut rows = std::collections::BTreeMap::new();
    for receipt in receipts {
        let Some(tool) = receipt["tool"].as_str() else {
            continue;
        };
        if !matches!(
            tool,
            "create_execution"
                | "get_execution_status"
                | "stop_execution"
                | "write_execution_input"
        ) {
            continue;
        }
        affected = true;
        if receipt["output"]["ok"] != true {
            continue;
        }
        let result = &receipt["output"]["result"];
        let Some(id) = result["id"]
            .as_str()
            .and_then(|id| Uuid::parse_str(id).ok())
        else {
            continue;
        };
        let label = match tool {
            "create_execution" => "запрос принят, старт ещё не подтверждён".into(),
            "stop_execution" => "остановка запрошена, завершение ещё не подтверждено".into(),
            "write_execution_input" => {
                rows.entry(id).or_insert_with(|| "ввод принят в очередь, результат запуска не подтверждён".into());
                continue;
            }
            _ => match (result["status"].as_str(), result["exit_code"].as_i64()) {
                (Some("exited"), Some(0)) => "процесс завершился с кодом 0".into(),
                (Some("failed"), Some(code)) => format!("процесс завершился с ошибкой (код {code})"),
                (Some("failed"), _) => "запуск завершился с ошибкой".into(),
                (Some("timed_out"), _) => "истекло время выполнения".into(),
                (Some("interrupted"), _) => "выполнение прервано".into(),
                (Some("running"), _) => "процесс выполняется; результата ещё нет".into(),
                (Some("cancelling"), _) => "процесс останавливается".into(),
                _ => "завершение запуска не подтверждено".into(),
            },
        };
        rows.insert(id, label);
    }
    if !affected {
        return None;
    }
    let mut text = String::new();
    for (id, label) in rows {
        text.push_str(&format!("- `{id}` — {label}.\n"));
    }
    if text.is_empty() {
        text.push_str("Действие с запуском не подтверждено. Подробности — в журнале инструментов.\n");
    }
    text.push_str("Вывод и предложения можно посмотреть в разделе «Запуски проекта». Код выхода не подтверждает, что вся задача выполнена.");
    Some(text)
}

#[test]
fn final_summary_uses_real_status_instead_of_a_creation_receipt()
 {
    let id = Uuid::new_v4();
    let create = json!({"tool":"create_execution","output":{"ok":true,"result":{"id":id,"status":"queued"}}});
    let failed = json!({"tool":"get_execution_status","output":{"ok":true,"result":{"id":id,"status":"failed","exit_code":42}}});
    assert!(
        verified_summary(std::slice::from_ref(&create))
            .unwrap()
            .contains("старт ещё не подтверждён")
    );
    assert!(
        verified_summary(&[create, failed])
            .unwrap()
            .contains("код 42")
    );
}

const MAX_FILES: usize = 256;
const MAX_PREVIEW_BYTES: usize = 16 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ById {
    id: Uuid,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OutputArgs {
    id: Uuid,
    #[serde(default)]
    after: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InputArgs {
    id: Uuid,
    #[serde(default)]
    data: String,
    #[serde(default)]
    eof: bool,
}

fn arguments<T: DeserializeOwned>(
    call: &Call,
) -> Result<T> {
    ensure!(
        call.arguments.is_object(),
        "arguments должен быть объектом JSON"
    );
    serde_json::from_value(call.arguments.clone())
        .with_context(|| {
            format!("Некорректные аргументы {}", call.tool)
        })
}

fn start_arguments(call: &Call) -> Result<Start> {
    let params: Start = arguments(call)?;
    execution::validate(&params)?;
    Ok(params)
}

fn input_arguments(call: &Call) -> Result<InputArgs> {
    let params: InputArgs = arguments(call)?;
    ensure!(
        params.eof || !params.data.is_empty(),
        "Нужны данные для stdin или eof:true"
    );
    ensure!(
        params.data.len() <= execution::INPUT_CHUNK,
        "Ввод превышает 4 КиБ"
    );
    Ok(params)
}

fn session_receipt(session: &Session) -> Value {
    json!({
        "id":session.id, "status":session.status,
        "exit_code":session.exit_code, "reason":session.reason,
        "elapsed_ms":session.elapsed_ms, "memory_peak_bytes":session.memory_peak_bytes,
        "sampled_cpu_usec":session.cpu_usage_usec,
    })
}

fn status_receipt(mut result: Value) -> Value {
    result["execution_succeeded"] = json!(
        result["status"] == "exited"
            && result["exit_code"].as_i64() == Some(0)
    );
    result
}

fn text_prefix(text: &str, max_bytes: usize) -> &str {
    &text[..text.floor_char_boundary(max_bytes)]
}

// Limit the actual JSON, including escapes, before it reaches either history or the model.
fn bounded_items(
    items: impl IntoIterator<Item = Value>,
) -> Result<(Vec<Value>, bool)> {
    let mut used = 256; // Array brackets and room for the receipt envelope.
    let mut preview = Vec::new();
    for item in items {
        let size = serde_json::to_string(&item)?.len()
            + usize::from(!preview.is_empty());
        if used + size > MAX_PREVIEW_BYTES {
            return Ok((preview, true));
        }
        used += size;
        preview.push(item);
    }
    Ok((preview, false))
}

fn output_receipt(
    id: Uuid,
    after: u64,
    mut events: Vec<OutputEvent>,
) -> Result<Value> {
    events.retain(|event| event.seq > after);
    events.sort_unstable_by_key(|event| event.seq);
    events.dedup_by_key(|event| event.seq);
    let (events, has_more) = bounded_items(events.into_iter().map(|event| {
        let text = String::from_utf8_lossy(&event.bytes);
        let prefix = text_prefix(&text, 2048);
        let stream = match event.stream {
            Stream::Stdout => "stdout",
            Stream::Stderr => "stderr",
        };
        json!({"seq":event.seq,"stream":stream,"text":prefix,"truncated":prefix.len() < text.len()})
    }))?;
    let next_after = events
        .last()
        .and_then(|event| event["seq"].as_u64())
        .unwrap_or(after);
    Ok(
        json!({"id":id,"events":events,"next_after":next_after,"has_more":has_more}),
    )
}

fn changes_receipt(
    id: Uuid,
    changes: Vec<Change>,
) -> Result<Value> {
    let total = changes.len();
    let mut clipped = false;
    let (changes, omitted) = bounded_items(changes.into_iter().map(|change| {
        let before = change.before.as_deref().map(|text| text_prefix(text, 512));
        let after = change.after.as_deref().map(|text| text_prefix(text, 512));
        let truncated = before != change.before.as_deref() || after != change.after.as_deref();
        clipped |= truncated;
        json!({"path":change.path,"before":before,"after":after,"conflict":change.conflict,"truncated":truncated})
    }))?;
    Ok(
        json!({"id":id,"changes":changes,"total":total,"truncated":clipped || omitted,"applied":false}),
    )
}

pub(in crate::services::agent) async fn execute(
    call: &Call,
    context: &ContextData,
    token: &CancellationToken,
    root: PathBuf,
) -> Result<Value> {
    let scope = Scope {
        store: context.store.clone(),
        chat: context.chat,
        workspace: context.workspace.id.clone(),
        root,
    };
    match call.tool.as_str() {
        "inspect_workspace" => {
            arguments::<NoArgs>(call)?;
            super::super::runtime::blocking(move || {
                let files = project::list_files(&scope.root)?;
                let more_names = files.len() > MAX_FILES;
                let (files, omitted) = bounded_items(
                    files.into_iter().take(MAX_FILES).map(Value::String)
                )?;
                Ok(json!({"files":files,"truncated":more_names || omitted}))
            }).await
        }
        "create_execution" => {
            let params = start_arguments(call)?;
            approve(context, token, "Запуск в песочнице", format!(
                "Проект: {}\nТочка входа: {}\nФайлы снимка: {}\nАргументы: {}",
                scope.root.display(), params.entry,
                serde_json::to_string(&params.files)?, serde_json::to_string(&params.args)?,
            ), true).await?;
            context.control.checkpoint(token).await?;
            let session =
                execution::create(scope, params).await?;
            Ok(session_receipt(&session))
        }
        "get_execution_status" => {
            let ById { id } = arguments(call)?;
            let session =
                execution::get(&scope, id).await?;
            Ok(status_receipt(session_receipt(&session)))
        }
        "read_execution_output" => {
            let OutputArgs { id, after } = arguments(call)?;
            let (events, more) =
                execution::output_page(&scope, id, after)
                    .await?;
            let mut receipt =
                output_receipt(id, after, events)?;
            if more {
                receipt["has_more"] = true.into();
            }
            Ok(receipt)
        }
        "write_execution_input" => {
            let InputArgs { id, data, eof } =
                input_arguments(call)?;
            execution::get(&scope, id).await?;
            approve(context, token, "Ввод в песочницу", format!(
                "Проект: {}\nЗапуск: {id}\nВвод: {}\nЗакрыть stdin: {eof}",
                scope.root.display(), serde_json::to_string(&data)?,
            ), true).await?;
            context.control.checkpoint(token).await?;
            execution::input(
                &scope,
                id,
                data.into_bytes(),
                eof,
            )?;
            Ok(
                json!({"id":id,"input_accepted":true,"eof":eof}),
            )
        }
        "stop_execution" => {
            let ById { id } = arguments(call)?;
            execution::get(&scope, id).await?;
            approve(
                context,
                token,
                "Остановка запуска",
                format!(
                    "Проект: {}\nЗапуск: {id}",
                    scope.root.display(),
                ),
                true,
            )
            .await?;
            context.control.checkpoint(token).await?;
            execution::stop(&scope, id)?;
            Ok(json!({"id":id,"stop_requested":true}))
        }
        "list_executions" => {
            arguments::<NoArgs>(call)?;
            let sessions: Vec<Session> =
                execution::list(&scope).await?;
            let total = sessions.len();
            let (sessions, truncated) = bounded_items(
                sessions.iter().map(session_receipt),
            )?;
            Ok(
                json!({"sessions":sessions,"total":total,"truncated":truncated}),
            )
        }
        "collect_workspace_changes" => {
            let ById { id } = arguments(call)?;
            changes_receipt(
                id,
                execution::changes(&scope, id).await?,
            )
        }
        _ => bail!(
            "Нет реализации инструмента {}",
            call.tool
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::{
        agent::{
            Settings,
            events::Event,
            executor::execute,
            tools::{available_tools, read_only_tool},
        },
        db::Store,
        workspaces::Workspace,
    };
    use std::collections::HashMap;
    use tokio::sync::mpsc;

    fn call(tool: &str, arguments: Value) -> Call {
        Call {
            tool: tool.into(),
            arguments,
        }
    }

    #[test]
    fn arguments_reject_overrides_and_invalid_values()
    -> Result<()> {
        let start = json!({"entry":"src/main.py", "files":["src/main.py"], "args":["two words"]});
        assert_eq!(
            start_arguments(&call(
                "create_execution",
                start.clone()
            ))?
            .args,
            ["two words"]
        );
        for (key, value) in [
            ("root", json!("/tmp")),
            ("workspace", json!("other")),
            ("chat", json!(42)),
            ("apply", json!(true)),
            ("entry", json!("other.py")),
            (
                "files",
                json!(["src/main.py", "src/main.py"]),
            ),
            (
                "files",
                json!(["src/main.py", "/etc/passwd"]),
            ),
            (
                "files",
                json!(["src/main.py", "src/../other.py"]),
            ),
            ("args", json!(["nul\0arg"])),
            ("args", json!(["x".repeat(32 * 1024)])),
        ] {
            let mut invalid = start.clone();
            invalid[key] = value;
            assert!(
                start_arguments(&call(
                    "create_execution",
                    invalid
                ))
                .is_err(),
                "{key}"
            );
        }
        for invalid in
            [json!([]), Value::Null, json!({"root":"/tmp"})]
        {
            assert!(
                arguments::<NoArgs>(&call(
                    "inspect_workspace",
                    invalid
                ))
                .is_err()
            );
        }
        let id = Uuid::nil();
        assert!(
            arguments::<ById>(&call(
                "stop_execution",
                json!({"id":"bad"})
            ))
            .is_err()
        );
        assert!(
            arguments::<ById>(&call(
                "collect_workspace_changes",
                json!({"id":id,"apply":true})
            ))
            .is_err()
        );
        assert_eq!(
            arguments::<OutputArgs>(&call(
                "read_execution_output",
                json!({"id":id})
            ))?
            .after,
            0
        );
        assert!(
            arguments::<OutputArgs>(&call(
                "read_execution_output",
                json!({"id":id,"after":-1})
            ))
            .is_err()
        );
        assert!(
            input_arguments(&call(
                "write_execution_input",
                json!({"id":id})
            ))
            .is_err()
        );
        assert!(input_arguments(&call("write_execution_input", json!({"id":id,"data":"x".repeat(execution::INPUT_CHUNK + 1)}))).is_err());
        assert!(
            input_arguments(&call(
                "write_execution_input",
                json!({"id":id,"eof":true})
            ))?
            .eof
        );
        Ok(())
    }

    #[test]
    fn catalog_requires_workspace_identity_and_folder_and_respects_research()
     {
        let read = [
            "inspect_workspace",
            "get_execution_status",
            "read_execution_output",
            "list_executions",
            "collect_workspace_changes",
        ];
        let action = [
            "create_execution",
            "write_execution_input",
            "stop_execution",
        ];
        for (name, read_only) in
            read.into_iter().map(|name| (name, true)).chain(
                action
                    .into_iter()
                    .map(|name| (name, false)),
            )
        {
            assert_eq!(
                read_only_tool(name),
                read_only,
                "{name}"
            );
            for (id, folder) in [
                ("", ""),
                ("", "/project"),
                ("ws", ""),
                ("ws", "/project"),
            ] {
                let workspace = Workspace {
                    id: id.into(),
                    folder: folder.into(),
                    ..Default::default()
                };
                for research in [true, false] {
                    let settings = Settings {
                        read_only: research,
                        ..Default::default()
                    };
                    let tools = available_tools(
                        &workspace, &settings, false,
                    );
                    assert_eq!(
                        tools.lines().any(|line| line
                            .split_whitespace()
                            .nth(1)
                            == Some(name)),
                        !id.is_empty()
                            && !folder.is_empty()
                            && (!research || read_only),
                        "{name}"
                    );
                    assert!(
                        !tools.contains(
                            "run_project_command"
                        )
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn validates_before_approval_and_never_uses_automatic_for_create()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        std::fs::write(
            root.path().join("main.py"),
            "print(1)",
        )?;
        let store = Store::new(
            advanced_xopilot::db::Database::open(
                ":memory:",
                &"a".repeat(64),
            )?,
        );
        let chat =
            store.with(|db| Ok(db.create_chat("Тест")?))?;
        let (events, mut rx) = mpsc::unbounded_channel();
        let context = ContextData {
            store,
            chat,
            events,
            control: Default::default(),
            workspace: Workspace {
                id: "ws".into(),
                folder: root.path().display().to_string(),
                ..Default::default()
            },
            settings: Settings {
                automatic: true,
                ..Default::default()
            },
        };
        let token = CancellationToken::new();
        let mut revisions = HashMap::new();
        let bad = call(
            "create_execution",
            json!({"entry":"main.py","files":["main.py"],"args":[],"root":"/tmp"}),
        );
        let valid = call(
            "create_execution",
            json!({"entry":"main.py","files":["main.py"],"args":[]}),
        );
        assert!(
            execute(&bad, &context, &token, &mut revisions)
                .await
                .is_err()
        );
        assert!(matches!(
            rx.try_recv(),
            Err(mpsc::error::TryRecvError::Empty)
        ));
        let (result, ()) =
            tokio::time::timeout(
                std::time::Duration::from_secs(2),
                async {
                    tokio::join!(
                        execute(
                            &valid,
                            &context,
                            &token,
                            &mut revisions
                        ),
                        async {
                            let Some(Event::Approval(
                                approval,
                            )) = rx.recv().await
                            else {
                                panic!("expected approval")
                            };
                            assert!(
                                approval
                                    .details
                                    .contains("main.py")
                            );
                            approval.answer(false);
                        }
                    )
                },
            )
            .await?;
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("не подтвердил")
        );

        for i in 0..MAX_FILES {
            std::fs::write(
                root.path()
                    .join(format!("file-{i:03}.txt")),
                "",
            )?;
        }
        let receipt = execute(
            &call("inspect_workspace", json!({})),
            &context,
            &token,
            &mut revisions,
        )
        .await?;
        assert_eq!(
            receipt["files"].as_array().unwrap().len(),
            MAX_FILES
        );
        assert_eq!(receipt["truncated"], true);
        Ok(())
    }

    #[test]
    fn only_normal_zero_exit_verifies_success() {
        for (status, exit_code, expected) in [
            ("starting", None, false),
            ("running", Some(0), false),
            ("cancelled", Some(0), false),
            ("timed_out", Some(0), false),
            ("failed", Some(0), false),
            ("unknown", Some(0), false),
            ("exited", Some(2), false),
            ("exited", None, false),
            ("exited", Some(0), true),
        ] {
            let session = json!({"id":Uuid::nil(),"status":status,"exit_code":exit_code,"reason":null});
            let receipt = status_receipt(session.clone());
            assert_eq!(
                receipt["execution_succeeded"], expected,
                "{status}/{exit_code:?}"
            );
            assert_eq!(
                receipt["status"],
                session["status"]
            );
            assert_eq!(
                receipt["exit_code"],
                session["exit_code"]
            );
        }
    }

    #[test]
    fn preview_bounds_serialized_changes_and_output_without_claiming_completion()
    -> Result<()> {
        let id = Uuid::nil();
        let changes = (0..256)
            .map(|i| Change {
                path: format!("file-{i}.txt"),
                before: Some("\"\\\r\nя".repeat(1024)),
                after: None,
                conflict: true,
            })
            .collect();
        let receipt = changes_receipt(id, changes)?;
        assert!(
            serde_json::to_string(&receipt)?.len()
                <= MAX_PREVIEW_BYTES
        );
        assert_eq!(receipt["applied"], false);
        assert_eq!(receipt["truncated"], true);
        assert_eq!(receipt["total"], 256);
        assert_eq!(receipt["changes"][0]["conflict"], true);
        assert_eq!(
            receipt["changes"][0]["truncated"],
            true
        );
        assert!(receipt["changes"][0]["after"].is_null());
        assert!(
            receipt["changes"].as_array().unwrap().len()
                < 256
        );

        let receipt = output_receipt(
            id,
            4,
            [7, 4, 5, 6, 5]
                .into_iter()
                .map(|seq| OutputEvent {
                    seq,
                    stream: Stream::Stderr,
                    bytes: vec![0; 3000],
                })
                .collect(),
        )?;
        assert_eq!(
            receipt["events"][0]["stream"],
            "stderr"
        );
        assert_eq!(receipt["events"][0]["truncated"], true);
        assert_eq!(receipt["next_after"], 5);
        assert_eq!(receipt["has_more"], true);
        assert_eq!(
            output_receipt(id, 5, vec![])?["next_after"],
            5
        );
        Ok(())
    }
}
