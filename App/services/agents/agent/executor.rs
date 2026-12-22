// Описание: Подтверждение через единую политику разрешений и выполнение инструментов агента.
use super::events::{Approval, ContextData, Event};
#[cfg(target_os = "linux")]
use super::managed_tools;
use super::permissions::{self, PermissionDecision};
use super::tools::{Call, tool_scope};
use crate::services::{
    canvases, pc_session, platform_capabilities, profile,
    project_inspection as project, project_tools, runtime,
    snippet_runner::{self, Language},
    user_memory, web,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

/// Извлекает обязательный строковый аргумент инструмента.
pub(super) fn string<'a>(
    arguments: &'a Value,
    key: &str,
) -> Result<&'a str> {
    arguments[key].as_str().with_context(|| {
        format!("Нужен строковый параметр {key}")
    })
}

/// Запрашивает явное подтверждение пользователя; смена режима позже не одобряет текущий запрос.
#[cfg(target_os = "linux")]
pub(super) async fn approve(
    context: &ContextData,
    token: &CancellationToken,
    title: &str,
    details: String,
) -> Result<()> {
    confirm(context, token, title, details, None).await
}

async fn confirm(
    context: &ContextData,
    token: &CancellationToken,
    title: &str,
    details: String,
    comparison: Option<Arc<(String, String)>>,
) -> Result<()> {
    ensure!(!token.is_cancelled(), "Задача остановлена");
    let (tx, rx) = oneshot::channel();
    context
        .events
        .send(Event::Approval(Approval {
            title: title.into(),
            details,
            comparison,
            response: Arc::new(Mutex::new(Some(tx))),
        }))
        .context("Окно задачи закрыто")?;
    let accepted = tokio::select! {
        _ = token.cancelled() => false,
        result = rx => result.unwrap_or(false),
    };
    ensure!(
        accepted && !token.is_cancelled(),
        "Пользователь не подтвердил действие"
    );
    Ok(())
}

pub(super) fn computer_granted(
    context: &ContextData,
) -> bool {
    context.settings.enabled
        && !context.settings.read_only
        && pc_session::allowed(&context.store)
            .unwrap_or(false)
        && (cfg!(target_os = "android")
            || platform_capabilities::capabilities()
                .computer_control
                .is_supported())
}

fn visible_canvas(
    context: &ContextData,
    doc: &canvases::Document,
) -> bool {
    doc.chat_id == Some(context.chat)
        || (!context.workspace.id.is_empty()
            && doc.workspace_id.as_deref()
                == Some(context.workspace.id.as_str()))
}

// NUL cannot occur in a project path. Keep file and Canvas reads separate.
pub(super) fn canvas_key(id: &str) -> String {
    format!("\0canvas:{id}")
}

fn canvas_fingerprint(doc: &canvases::Document) -> String {
    project_tools::fingerprint(&doc.content)
}

const CHAT_SANDBOX_LIMIT_BYTES: u64 = 128 * 1024 * 1024;

fn sandbox_root(chat: i64) -> Result<std::path::PathBuf> {
    let dir = crate::services::paths::app_data_dir()?
        .join("chat_sandbox")
        .join(chat.to_string());
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn sandbox_safe_path(
    root: &std::path::Path,
    rel: &str,
) -> Result<std::path::PathBuf> {
    let trimmed = rel.trim();
    ensure!(
        !trimmed.is_empty()
            && !trimmed.contains('\0')
            && !trimmed.starts_with('/')
            && !trimmed.starts_with('\\'),
        "Ожидается относительный путь внутри песочницы чата"
    );
    let candidate = std::path::Path::new(trimmed);
    for component in candidate.components() {
        ensure!(
            matches!(
                component,
                std::path::Component::Normal(_)
                    | std::path::Component::CurDir
            ),
            "Выход за пределы песочницы чата запрещён"
        );
    }
    Ok(root.join(candidate))
}

fn sandbox_dir_size(root: &std::path::Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                stack.push(entry.path());
            } else if meta.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

fn sandbox_list_files(
    root: &std::path::Path,
) -> Vec<String> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(rel) = path.strip_prefix(root)
            {
                files.push(
                    rel.to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    files.sort();
    files
}

/// Проверяет область доступа, единую политику разрешений и выполняет объявленный инструмент.
pub(super) async fn execute(
    call: &Call,
    context: &ContextData,
    token: &CancellationToken,
    revisions: &mut HashMap<String, String>,
) -> Result<Value> {
    ensure!(
        call.tool != "run_project_command",
        "Запуск команд проекта временно недоступен: изолированный доступ к рабочей папке ещё не реализован"
    );
    let scope = tool_scope(&call.tool).with_context(|| {
        format!(
            "Неизвестный инструмент {}. Используйте tool (или discover_tools)",
            call.tool
        )
    })?;
    let arguments = &call.arguments;
    let root = PathBuf::from(&context.workspace.folder);
    if scope.needs_folder() {
        ensure!(
            !context.workspace.folder.is_empty(),
            "Подключите папку проекта через рабочее пространство"
        );
    }
    if scope.needs_workspace_id() {
        ensure!(
            !context.workspace.id.is_empty(),
            "Нужно рабочее пространство с идентификатором"
        );
    }

    let decision = permissions::evaluate(
        &call.tool, arguments, context,
    );
    if let PermissionDecision::Deny(reason) = decision {
        bail!("{reason}");
    }

    ensure!(!token.is_cancelled(), "Задача остановлена");
    let mut previous = None;
    if call.tool == "update_canvas" {
        let id = string(arguments, "id")?;
        let expected=revisions.get(&canvas_key(id)).context("Сначала прочитайте Canvas через read_canvas")?;
        let doc = canvases::list_documents(&context.store)?
            .into_iter()
            .find(|doc| {
                doc.id == id && visible_canvas(context, doc)
            })
            .context(
                "Canvas не найден в этом чате/проекте",
            )?;
        ensure!(
            &canvas_fingerprint(&doc) == expected,
            "Canvas изменён после чтения. Повторите read_canvas и проверьте изменения."
        );
        previous = Some(doc.content);
    }

    // Предварительная проверка целостности write_project_file до запроса подтверждения.
    if call.tool == "write_project_file" {
        let path = string(arguments, "path")?.to_owned();
        let content =
            string(arguments, "content")?.to_owned();
        ensure!(
            content.len() <= project::MAX_FILE as usize,
            "Файл больше 1 МиБ"
        );
        let expected = revisions.get(&path).cloned();
        let check_root = root.clone();
        let check_path = path.clone();
        previous = runtime::blocking(move || {
            if let Some(expected)=expected {
                let text=project::read_text(&check_root,&check_path)?;
                ensure!(project_tools::fingerprint(&text)==expected,
                    "Файл изменён извне. Откройте его заново перед сохранением");
                return Ok(Some(text));
            }
            ensure!(project::resolve(&check_root,&check_path).is_err(),
                "Сначала прочитайте существующий файл");
            Ok(None)
        }).await?;
    }

    if let PermissionDecision::Confirm { title, details } =
        decision
        && !scope.needs_workspace_id()
    {
        let comparison = if let Some(before) = previous {
            Some(Arc::new((
                before,
                string(arguments, "content")?.to_owned(),
            )))
        } else {
            None
        };
        confirm(context, token, title, details, comparison)
            .await?;
        context.control.checkpoint(token).await?;
    }

    match call.tool.as_str() {
        #[cfg(target_os = "linux")]
        _ if scope.needs_workspace_id() => {
            managed_tools::execute(
                call, context, token, root,
            )
            .await
        }
        "tool" | "discover_tools" => {
            Ok(super::tools::filtered_tools_structured(
                &context.workspace,
                &context.settings,
                computer_granted(context),
                arguments
                    .get("query")
                    .and_then(Value::as_str),
                !crate::services::onefast_mcp::prompt(&context.store)?.is_empty(),
            ))
        }
        #[cfg(target_os = "android")]
        "phone_control" => {
            ensure!(
                !token.is_cancelled()
                    && pc_session::allowed(&context.store)?,
                "Доступ к устройству отозван"
            );
            let action = string(arguments, "action")?;
            let target = if action == "open_app" {
                let target =
                    string(arguments, "target")?.trim();
                ensure!(
                    !target.is_empty()
                        && target.chars().count() <= 150
                        && !target
                            .chars()
                            .any(char::is_control),
                    "Укажите точное имя или пакет приложения"
                );
                target
            } else {
                ensure!(
                    matches!(
                        action,
                        "play"
                            | "pause"
                            | "next"
                            | "previous"
                    ),
                    "Неизвестная команда телефона"
                );
                ""
            };
            let result =
                crate::services::android::control_phone(
                    action, target,
                )?;
            Ok(json!({"action":action,"result":result}))
        }
        #[cfg(not(target_os = "android"))]
        "open_app" => {
            ensure!(
                !token.is_cancelled()
                    && pc_session::allowed(&context.store)?,
                "Доступ к устройству отозван"
            );
            let target =
                string(arguments, "target")?.to_owned();
            runtime::blocking(move || {
                pc_session::open_app(&target)
            })
            .await
        }
        #[cfg(not(target_os = "android"))]
        "run_command" => {
            ensure!(
                !token.is_cancelled()
                    && pc_session::allowed(&context.store)?,
                "Доступ к устройству отозван"
            );
            let command = string(arguments, "command")?;
            let cwd = arguments
                .get("cwd")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .or_else(|| {
                    (!context.workspace.folder.is_empty())
                        .then(|| {
                            PathBuf::from(
                                &context.workspace.folder,
                            )
                        })
                });
            pc_session::run_command(
                command,
                cwd.as_deref(),
                token,
            )
            .await
        }
        "inspect_computer_folder" => {
            if pc_session::find(
                &context.store,
                context.chat,
            )
            .is_none()
            {
                let requested = arguments
                    .get("path")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        (!context.workspace.folder.is_empty())
                            .then_some(
                                context.workspace.folder.as_str(),
                            )
                    })
                    .context(
                        "Укажите путь к папке или подключите папку проекта в Рабочих пространствах",
                    )?;
                pc_session::Session::begin(
                    context.store.clone(),
                    context.chat,
                    Path::new(requested),
                )?;
            }
            let command = json!({
                "command": string(arguments, "command")?,
            });
            Ok(json!(
                pc_session::run_action(
                    &context.store,
                    context.chat,
                    &command,
                    token
                )
                .await?
            ))
        }
        "onefast_mcp" => crate::services::onefast_mcp::call(&context.store,string(arguments,"name")?,arguments["arguments"].clone(),token).await,
        "search_web" => Ok(json!(
            crate::services::onefast_mcp::search(&context.store,string(arguments, "query")?, token)
                .await?
        )),
        "search_web_advanced" => Ok(json!(
            web::search_advanced(
                &context.store,
                string(arguments, "query")?,
                arguments["site"].as_str(),
                arguments["period"].as_str(),
                token,
            )
            .await?
        )),
        "read_website" => Ok(json!(
            web::read(string(arguments, "url")?, token)
                .await?
        )),
        "list_project_files" => {
            runtime::blocking(move || {
                Ok(json!(project::list_files(&root)?))
            })
            .await
        }
        "read_project_file" => {
            let path =
                string(arguments, "path")?.to_owned();
            let file = path.clone();
            let text = runtime::blocking(move || {
                project::read_text(&root, &file)
            })
            .await?;
            revisions.insert(
                path,
                project_tools::fingerprint(&text),
            );
            Ok(json!(text))
        }
        "search_project" => {
            let query =
                string(arguments, "query")?.to_owned();
            runtime::blocking(move || {
                Ok(json!(project::search(&root, &query)?))
            })
            .await
        }
        "git_project" => {
            Ok(json!(project::git(&root, false).await?))
        }
        "write_project_file" => {
            let path =
                string(arguments, "path")?.to_owned();
            let content =
                string(arguments, "content")?.to_owned();
            let expected = revisions.get(&path).cloned();
            let write_path = path.clone();
            let fingerprint =
                project_tools::fingerprint(&content);
            runtime::blocking(move || match expected {
                Some(expected) => {
                    project_tools::save_existing(
                        &root,
                        &write_path,
                        &content,
                        &expected,
                    )
                    .map(|_| ())
                }
                None => project_tools::create_file(
                    &root,
                    &write_path,
                    &content,
                ),
            })
            .await?;
            revisions.insert(path, fingerprint);
            Ok(json!({"saved":true}))
        }
        "list_canvases" => Ok(json!(
            canvases::list_documents(&context.store)?
                .into_iter()
                .filter(|d| visible_canvas(context, d))
                .map(|d| json!({"id":d.id,"title":d.title,"kind":d.kind}))
                .collect::<Vec<_>>()
        )),
        "read_canvas" | "update_canvas" => {
            let id = string(arguments, "id")?;
            let mut document = canvases::list_documents(
                &context.store,
            )?
            .into_iter()
            .find(|d| {
                d.id == id && visible_canvas(context, d)
            })
            .context(
                "Canvas не найден в этом чате/проекте",
            )?;
            if call.tool == "update_canvas" {
                ensure!(
                    revisions.get(&canvas_key(id))
                        == Some(&canvas_fingerprint(
                            &document
                        )),
                    "Canvas изменён после чтения. Повторите read_canvas и проверьте изменения."
                );
                document.content =
                    string(arguments, "content")?.into();
                document = canvases::save_document(
                    &context.store,
                    document,
                )?;
            }
            revisions.insert(
                canvas_key(id),
                canvas_fingerprint(&document),
            );
            Ok(json!(document))
        }
        "create_canvas" => {
            let content =
                string(arguments, "content")?.to_owned();
            let title = arguments["title"]
                .as_str()
                .filter(|title| !title.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    content
                        .lines()
                        .map(str::trim)
                        .find(|line| !line.is_empty())
                        .unwrap_or("Новый Canvas")
                        .chars()
                        .take(50)
                        .collect()
                });
            let kind = match arguments["kind"].as_str().unwrap_or("text").trim().to_ascii_lowercase().as_str() {
                "text" | "markdown" | "md" | "document" => "text",
                "code" => "code",
                "web" | "html" => "web",
                _ => anyhow::bail!("create_canvas: kind = text, code или web"),
            }.to_owned();
            let document = canvases::save_document(
                &context.store,
                canvases::Document {
                    title,
                    content,
                    kind,
                    chat_id: Some(context.chat),
                    workspace_id: (!context
                        .workspace
                        .id
                        .is_empty())
                    .then(|| context.workspace.id.clone()),
                    ..Default::default()
                },
            )?;
            revisions.insert(
                canvas_key(&document.id),
                canvas_fingerprint(&document),
            );
            Ok(json!(document))
        }
        "search_memory" => {
            let query = arguments
                .get("query")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let matches = user_memory::search_items(
                &context.store,
                &context.workspace.id,
                query,
            )?;
            Ok(json!(matches))
        }
        "delete_memory" => {
            let id = string(arguments, "id")?;
            let id = id.trim();
            ensure!(!id.is_empty(), "Укажите id записи памяти");
            let current = user_memory::read(&context.store)?;
            let existing = current["items"]
                .as_array()
                .and_then(|items| {
                    items.iter().find(|item| item["id"] == id)
                })
                .context("Запись памяти с таким id не найдена")?;
            let original = arguments
                .get("original")
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| {
                    existing["text"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned()
                });
            user_memory::remove(
                &context.store,
                id,
                &original,
            )?;
            Ok(
                json!({"deleted": true, "id": id, "text": original}),
            )
        }
        "save_memory_batch" => {
            let raw_items =
                arguments["items"]
                    .as_array()
                    .context("Нужен массив items")?;
            ensure!(
                !raw_items.is_empty()
                    && raw_items.len() <= 50,
                "Нужно передать от 1 до 50 записей"
            );
            let mut entries =
                Vec::with_capacity(raw_items.len());
            for item in raw_items {
                let input = item["text"]
                    .as_str()
                    .context("У записи отсутствует text")?;
                let requested_category = item["category"]
                    .as_str()
                    .map(str::trim)
                    .filter(|category| {
                        user_memory::CATEGORIES.iter().any(
                            |(id, _, _)| id == category,
                        )
                    });
                let (inferred_category, text) =
                    user_memory::statement(input)
                        .unwrap_or((
                            "fact",
                            input.trim().to_owned(),
                        ));
                let category = requested_category
                    .unwrap_or(inferred_category);
                entries.push((text, category.to_owned()));
            }
            let saved = user_memory::save_many(
                &context.store,
                &entries,
            )?;
            Ok(
                json!({"saved": saved, "submitted": entries.len()}),
            )
        }
        "save_memory" => {
            let id = arguments
                .get("id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            let input = string(arguments, "text")?;
            let requested_category = arguments
                .get("category")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|c| {
                    user_memory::CATEGORIES
                        .iter()
                        .any(|(id, _, _)| id == c)
                });
            let (inferred_category, text) =
                user_memory::statement(input).unwrap_or((
                    "fact",
                    input.trim().to_owned(),
                ));
            let lower = text.to_lowercase();
            ensure!(
                ![
                    "парол",
                    "password",
                    "token",
                    "токен",
                    "secret",
                    "секрет",
                    "sk-",
                ]
                .iter()
                .any(|word| lower.contains(word)),
                "Секреты и токены не сохраняются в память"
            );
            ensure!(
                text.chars().count() <= 1000,
                "Факт слишком длинный"
            );
            if id.is_empty() {
                let category = requested_category
                    .unwrap_or(inferred_category);
                user_memory::save(
                    &context.store,
                    "",
                    "",
                    &text,
                    category,
                    false,
                )?;
                Ok(
                    json!({"saved": true, "updated": false, "category": category, "text": text}),
                )
            } else {
                let current = user_memory::read(&context.store)?;
                let existing = current["items"]
                    .as_array()
                    .and_then(|items| {
                        items.iter().find(|item| item["id"] == id)
                    })
                    .context("Запись памяти с таким id не найдена")?;
                let original = arguments
                    .get("original")
                    .and_then(|v| v.as_str())
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| {
                        existing["text"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned()
                    });
                let category = requested_category
                    .or_else(|| existing["category"].as_str())
                    .unwrap_or(inferred_category);
                user_memory::save(
                    &context.store,
                    id,
                    &original,
                    &text,
                    category,
                    false,
                )?;
                Ok(
                    json!({"saved": true, "updated": true, "id": id, "category": category, "text": text}),
                )
            }
        }
        "rename_chat" => {
            let raw = string(arguments, "title")?;
            let title = crate::services::chat_title::normalize_title(raw);
            ensure!(
                !title.is_empty(),
                "Название чата не должно быть пустым"
            );
            context.store.with(|db| {
                Ok(db.rename_chat(context.chat, &title)?)
            })?;
            Ok(json!({"ok": true, "title": title}))
        }
        "list_recent_chats" => context.store.with(|db| {
            Ok(json!(
                db.list_chat_summaries()?
                    .into_iter()
                    .filter(|c| c.0 != context.chat)
                    .take(20)
                    .collect::<Vec<_>>()
            ))
        }),
        "search_chats" => {
            let query=string(arguments,"query")?.trim().to_lowercase();
            ensure!(query.chars().count()<=120,"Сократите запрос до 120 символов");
            let other=arguments["include_other_chats"].as_bool()==Some(true);
            let target=arguments.get("chat_id").map(|id|id.as_i64().filter(|v|*v>0).context("Неверный номер чата")).transpose()?;
            ensure!(other||target.is_none_or(|id|id==context.chat),"Для другого чата нужно подтверждение");
            ensure!(!query.is_empty()||target.is_some(),"Укажите запрос или конкретный чат");
            let chat=if other {target} else {Some(context.chat)};
            let store=context.store.clone();
            let token=token.clone();
            runtime::blocking(move||store.with(|db|{
                let mut hits=Vec::new();
                db.visit_chat_text(chat,|id,title,mid,role,text|{
                    if token.is_cancelled(){return false;}
                    if let Some(pos)=text.to_lowercase().find(&query){
                        // A Unicode lowercase mapping can expand into multiple characters.
                        let mut bytes=0;
                        let start=text.chars().take_while(|c|{
                            if bytes>=pos{return false;}
                            bytes+=c.to_lowercase().map(char::len_utf8).sum::<usize>();true
                        }).count().saturating_sub(90);
                        let excerpt=text.chars().skip(start).take(320).collect::<String>();
                        hits.push(json!({"chat_id":id,"message_id":mid,"role":role,"title":title.chars().take(64).collect::<String>(),"excerpt":excerpt}));
                    }
                    hits.len()<6
                })?;
                ensure!(!token.is_cancelled(),"Задача остановлена");
                hits.reverse();
                Ok(json!(hits))
            })).await
        }
        "run_code" => {
            let code =
                string(arguments, "code")?.to_owned();
            ensure!(
                code.len() <= 32 * 1024,
                "Код не должен превышать 32 КиБ"
            );
            let language = arguments
                .get("language")
                .and_then(|v| v.as_str())
                .unwrap_or("rhai")
                .trim()
                .to_ascii_lowercase();
            match language.as_str() {
                "" | "rhai" => {
                    let stdout = std::sync::Arc::new(
                        std::sync::Mutex::new(
                            Vec::<String>::new(),
                        ),
                    );
                    let sink = stdout.clone();
                    let mut engine = rhai::Engine::new();
                    engine
                        .set_max_operations(500_000)
                        .set_max_string_size(64 * 1024)
                        .set_max_array_size(4096)
                        .set_max_map_size(1024)
                        .set_max_call_levels(32)
                        .set_max_expr_depths(64, 32)
                        .on_print(move |text| {
                            if let Ok(mut lines) = sink.lock()
                                && lines.iter().map(String::len).sum::<usize>() < 16 * 1024
                            {
                                lines.push(text.to_owned());
                            }
                        })
                        .register_fn("now_local", profile::local_datetime_string)
                        .register_fn("now_utc", profile::utc_datetime_string)
                        .register_fn("unix_timestamp", || -> i64 {
                            std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_secs() as i64)
                                .unwrap_or(0)
                        });
                    let root_dir =
                        sandbox_root(context.chat)?;
                    let limited =
                        context.workspace.folder.is_empty();
                    let r_read = root_dir.clone();
                    let r_write = root_dir.clone();
                    let r_list = root_dir.clone();
                    let r_rm = root_dir.clone();
                    engine
                        .register_fn("read_file", move |path: &str| -> std::result::Result<String, Box<rhai::EvalAltResult>> {
                            let target = sandbox_safe_path(&r_read, path).map_err(|e| e.to_string())?;
                            std::fs::read_to_string(&target).map_err(|e| format!("read_file: {e}").into())
                        })
                        .register_fn("write_file", move |path: &str, content: &str| -> std::result::Result<(), Box<rhai::EvalAltResult>> {
                            let target = sandbox_safe_path(&r_write, path).map_err(|e| e.to_string())?;
                            let old_size = std::fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
                            if limited {
                                let used = sandbox_dir_size(&r_write).saturating_sub(old_size);
                                if used.saturating_add(content.len() as u64) > CHAT_SANDBOX_LIMIT_BYTES {
                                    return Err("Превышен лимит песочницы чата (128 МБ)".into());
                                }
                            }
                            if let Some(parent) = target.parent() {
                                std::fs::create_dir_all(parent).map_err(|e| format!("write_file: {e}"))?;
                            }
                            std::fs::write(&target, content).map_err(|e| format!("write_file: {e}").into())
                        })
                        .register_fn("list_files", move || -> rhai::Array {
                            sandbox_list_files(&r_list)
                                .into_iter()
                                .map(rhai::Dynamic::from)
                                .collect()
                        })
                        .register_fn("remove_file", move |path: &str| -> std::result::Result<(), Box<rhai::EvalAltResult>> {
                            let target = sandbox_safe_path(&r_rm, path).map_err(|e| e.to_string())?;
                            std::fs::remove_file(&target).map_err(|e| format!("remove_file: {e}").into())
                        });
                    let value = engine
                        .eval::<rhai::Dynamic>(&code)
                        .map_err(|e| {
                            anyhow::anyhow!(
                                "Ошибка Rhai: {e}"
                            )
                        })?;
                    let printed = stdout
                        .lock()
                        .map(|lines| lines.join("\n"))
                        .unwrap_or_default();
                    let result = if value.is_unit() {
                        String::new()
                    } else {
                        value.to_string()
                    };
                    Ok(json!({
                        "language": "rhai",
                        "stdout": printed,
                        "result": result,
                    }))
                }
                label => {
                    let lang = Language::from_label(label).context(
                        "Используйте rhai, rust, python, javascript или typescript"
                    )?;
                    let output = snippet_runner::run(
                        lang,
                        code,
                        token.child_token(),
                    )
                    .await?;
                    ensure!(
                        output.status
                            == snippet_runner::Status::Done,
                        "Ошибка выполнения ({language}): {}",
                        output.text.trim()
                    );
                    Ok(json!({
                        "language": language,
                        "stdout": output.text.trim(),
                    }))
                }
            }
        }
        _ => bail!(
            "Нет реализации инструмента {}",
            call.tool
        ),
    }
}
