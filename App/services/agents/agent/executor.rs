// Описание: Подтверждение и выполнение отдельных вызовов инструментов агента.
use super::events::{Approval, ContextData, Event};
#[cfg(target_os = "linux")]
use super::managed_tools;
use super::tools::{Call, available_tools, tool_scope};
use crate::services::{
    canvases, pc_session, profile,
    project_inspection as project, project_tools, runtime,
    user_memory, web,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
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
/// Ожидает конкретного разрешения перед выполнением изменяющего действия.
pub(super) async fn approve(
    context: &ContextData,
    token: &CancellationToken,
    title: &str,
    details: String,
    always: bool,
) -> Result<()> {
    ensure!(!token.is_cancelled(), "Задача остановлена");
    if context.settings.automatic && !always {
        return Ok(());
    }
    let (tx, rx) = oneshot::channel();
    context
        .events
        .send(Event::Approval(Approval {
            title: title.into(),
            details,
            response: Arc::new(Mutex::new(Some(tx))),
        }))
        .context("Окно задачи закрыто")?;
    let accepted = tokio::select! {_=token.cancelled()=>false,result=rx=>result.unwrap_or(false)};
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
        && pc_session::find(&context.store, context.chat)
            .is_some()
}

/// Проверяет область доступа и выполняет только объявленный инструмент.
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
        format!("Неизвестный инструмент {}. Используйте discover_tools", call.tool)
    })?;
    if context.settings.read_only {
        ensure!(
            scope.research_allowed(),
            "Исследователь не может изменять данные или запускать команды"
        );
    }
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
    match call.tool.as_str() {
        #[cfg(target_os = "linux")]
        _ if scope.needs_workspace_id() => {
            managed_tools::execute(
                call, context, token, root,
            )
            .await
        }
        "discover_tools" => Ok(json!(available_tools(
            &context.workspace,
            &context.settings,
            computer_granted(context),
        ))),
        "inspect_computer_folder" => {
            ensure!(
                context.settings.enabled,
                "Включите адаптивный агент"
            );
            Ok(json!(
                pc_session::run_action(
                    &context.store,
                    context.chat,
                    arguments,
                    token
                )
                .await?
            ))
        }
        "search_web" => Ok(json!(
            web::search(string(arguments, "query")?, token)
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
            ensure!(
                content.len() <= project::MAX_FILE as usize,
                "Файл больше 1 МиБ"
            );
            let expected = revisions.get(&path).cloned();
            // Прежде чем спрашивать пользователя, проверяем путь и необходимость чтения.
            let check_root = root.clone();
            let check_path = path.clone();
            let exists = runtime::blocking(move || {
                Ok(project::resolve(
                    &check_root,
                    &check_path,
                )
                .is_ok())
            })
            .await?;
            ensure!(
                !exists || expected.is_some(),
                "Сначала прочитайте существующий файл"
            );
            approve(
                context,
                token,
                "Запись файла",
                format!(
                    "Проект: {}\nФайл: {}\n\n{}",
                    root.display(),
                    path,
                    content
                ),
                true,
            )
            .await?;
            context.control.checkpoint(token).await?;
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
                .filter(|d| d.chat_id == Some(context.chat)
                    || d.workspace_id.as_deref()
                        == Some(&context.workspace.id))
                .collect::<Vec<_>>()
        )),
        "read_canvas" | "update_canvas" => {
            let id = string(arguments, "id")?;
            let mut document = canvases::list_documents(
                &context.store,
            )?
            .into_iter()
            .find(|d| {
                d.id == id
                    && (d.chat_id == Some(context.chat)
                        || (!context
                            .workspace
                            .id
                            .is_empty()
                            && d.workspace_id.as_deref()
                                == Some(
                                    context
                                        .workspace
                                        .id
                                        .as_str(),
                                )))
            })
            .context(
                "Canvas не найден в этом чате/проекте",
            )?;
            if call.tool == "update_canvas" {
                document.content =
                    string(arguments, "content")?.into();
                approve(
                    context,
                    token,
                    "Изменение Canvas",
                    format!(
                        "{}\n\n{}",
                        document.title, document.content
                    ),
                    false,
                )
                .await?;
                document = canvases::save_document(
                    &context.store,
                    document,
                )?;
            }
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
                        .next()
                        .unwrap_or("Новый Canvas")
                        .chars()
                        .take(50)
                        .collect()
                });
            let kind = arguments["kind"]
                .as_str()
                .unwrap_or("text")
                .to_owned();
            approve(
                context,
                token,
                "Создание Canvas",
                format!("{title}\n\n{content}"),
                false,
            )
            .await?;
            Ok(json!(canvases::save_document(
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
                }
            )?))
        }
        "search_memory" => {
            let query =
                string(arguments, "query")?.to_lowercase();
            let text = profile::instructions_for_workspace(
                &context.store,
                &context.workspace.id,
            )?;
            Ok(json!(
                text.lines()
                    .filter(|line| line
                        .to_lowercase()
                        .contains(&query))
                    .collect::<Vec<_>>()
            ))
        }
        "save_memory" => {
            let input = string(arguments, "text")?;
            let (category, text) = user_memory::statement(
                input,
            )
            .unwrap_or(("fact", input.trim().to_owned()));
            ensure!(
                text.chars().count() <= 1000,
                "Факт слишком длинный"
            );
            approve(
                context,
                token,
                "Запомнить сведения о вас",
                text.clone(),
                true,
            )
            .await?;
            user_memory::save(
                &context.store,
                "",
                "",
                &text,
                category,
                false,
            )?;
            Ok(json!({"saved":true}))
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
        "list_recent_chats" => {
            ensure!(
                context.settings.enabled,
                "Включите адаптивный агент"
            );
            approve(
                context,
                token,
                "Доступ к списку других чатов",
                "Агент запрашивает названия и сводки других чатов. При использовании внешнего API эти данные могут быть переданы провайдеру.".into(),
                true,
            )
            .await?;
            context.store.with(|db| {
                Ok(json!(
                    db.list_chat_summaries()?
                        .into_iter()
                        .filter(|c| c.0 != context.chat)
                        .take(20)
                        .collect::<Vec<_>>()
                ))
            })
        }
        "search_chats" => {
            let query =
                string(arguments, "query")?.to_lowercase();
            let include_other = arguments
                .get("include_other_chats")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if include_other {
                ensure!(
                    !context.settings.read_only,
                    "Исследователь может искать только в текущем чате"
                );
                ensure!(
                    context.settings.enabled,
                    "Включите адаптивный агент"
                );
                approve(
                    context,
                    token,
                    "Поиск по другим чатам",
                    format!(
                        "Запрос: {query}\nАгент запрашивает доступ к истории других чатов. При использовании внешнего API найденные фрагменты могут быть переданы провайдеру."
                    ),
                    true,
                )
                .await?;
                context.store.with(|db| {
                    let mut hits = Vec::new();
                    for (id, title, _) in
                        db.list_chats()?.into_iter().take(200)
                    {
                        for message in db.get_messages(id)? {
                            if message.content.to_lowercase().contains(&query) {
                                hits.push(json!({"chat_id": id, "title": title, "excerpt": message.content.chars().take(400).collect::<String>()}));
                                if hits.len() >= 20 { return Ok(json!(hits)); }
                            }
                        }
                    }
                    Ok(json!(hits))
                })
            } else {
                context.store.with(|db| {
                    let title = db.list_chats()?.into_iter().find(|(id, _, _)| *id == context.chat).map(|(_, title, _)| title).unwrap_or_default();
                    let mut hits = Vec::new();
                    for message in db.get_messages(context.chat)? {
                        if message.content.to_lowercase().contains(&query) {
                            hits.push(json!({"chat_id": context.chat, "title": title, "excerpt": message.content.chars().take(400).collect::<String>()}));
                            if hits.len() >= 20 { return Ok(json!(hits)); }
                        }
                    }
                    Ok(json!(hits))
                })
            }
        }
        _ => bail!(
            "Нет реализации инструмента {}",
            call.tool
        ),
    }
}
