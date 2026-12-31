// Описание: Создание, переключение, ветвление, редактирование, удаление и экспорт чатов.
use super::session::{
    ChatChange, persist_draft, refresh, store,
};
use super::types::{AppState, Screen};
use crate::services::{self, db::Store, drafts::Draft};
use anyhow::{Context, Result};
use dioxus::prelude::*;
use tokio_util::sync::CancellationToken;

pub async fn switch_chat(
    state: Signal<AppState>,
    id: i64,
) -> Result<()> {
    anyhow::ensure!(
        !state.read().live_active,
        "Остановите Live перед сменой или удалением чата"
    );
    anyhow::ensure!(
        !state.read().uploading,
        "Дождитесь чтения вложений"
    );
    anyhow::ensure!(
        !state.read().unsaved,
        "Сохраните или закройте редактор перед сменой чата"
    );
    let _change = ChatChange::begin(state)?;
    persist_draft(state).await?;
    if !state.read().any_busy() {
        services::runtime::blocking(
            services::litert::reset_context,
        )
        .await?;
    }
    open_changed_chat(state, id).await
}

/// Создаёт и открывает ветку истории до выбранной реплики.
pub async fn branch_chat(
    state: Signal<AppState>,
    source: i64,
    message: i64,
) -> Result<()> {
    {
        let value = state.peek();
        anyhow::ensure!(
            value.active == Some(source),
            "Исходный чат уже закрыт"
        );
        anyhow::ensure!(
            !value.live_active,
            "Остановите Live перед ветвлением"
        );
        anyhow::ensure!(
            !value.uploading,
            "Дождитесь чтения вложений"
        );
        anyhow::ensure!(
            value.message_queue.is_empty(),
            "Дождитесь отправки сообщений"
        );
        ensure_chat_editor_clean(&value)?;
    }
    let _change = ChatChange::begin(state)?;
    persist_draft(state).await?;
    if !state.read().any_busy() {
        services::runtime::blocking(
            services::litert::reset_context,
        )
        .await?;
    }
    ensure_chat_editor_clean(&state.peek())?;
    let store = store(state)?;
    let branch =
        services::runtime::background(async move {
            store
                .run(move |db| {
                    Ok(db.branch_chat(source, message)?)
                })
                .await
        })
        .await?;
    open_changed_chat(state, branch).await
}

/// Создаёт пустой чат, предварительно сохранив предыдущий черновик.
pub async fn new_chat(
    state: Signal<AppState>,
) -> Result<()> {
    create_chat(state, None).await
}

pub async fn new_project_chat(
    state: Signal<AppState>,
    workspace: String,
) -> Result<()> {
    create_chat(state, Some(workspace)).await
}

async fn create_chat(
    mut state: Signal<AppState>,
    workspace: Option<String>,
) -> Result<()> {
    {
        let mut value = state.write();
        if value.changing_chat {
            return Ok(());
        }
        let same_workspace =
            match (&workspace, &value.workspace) {
                (None, None) => true,
                (Some(target), Some(current)) => {
                    current.id == *target
                }
                _ => false,
            };
        if value.active.is_some()
            && !value
                .scheduled
                .iter()
                .any(|job| Some(job.chat) == value.active)
            && value.messages.is_empty()
            && value.draft == Draft::default()
            && same_workspace
        {
            value.screen = Screen::Chat;
            value.dialog_history.clear();
            value.set_sidebar(false);
            return Ok(());
        }
    }
    anyhow::ensure!(
        !state.read().live_active,
        "Остановите Live перед сменой или удалением чата"
    );
    anyhow::ensure!(
        !state.read().uploading,
        "Дождитесь чтения вложений"
    );
    anyhow::ensure!(
        !state.read().unsaved,
        "Сохраните или закройте редактор перед созданием чата"
    );
    let draft = if workspace.is_some() {
        Draft::default()
    } else {
        Draft {
            reply_to: None,
            ..state.read().draft.clone()
        }
    };
    let _change = ChatChange::begin(state)?;
    persist_draft(state).await?;
    if !state.read().any_busy() {
        services::runtime::blocking(
            services::litert::reset_context,
        )
        .await?;
    }
    ensure_chat_editor_clean(&state.peek())?;
    let store = store(state)?;
    let reserved = state.peek().scheduled_chats();
    let id = services::runtime::background(async move {
        store
            .run(move |db| {
                if workspace.is_none()
                    && let Some(existing_id) =
                        services::chat_store::reusable_empty_chat(
                            db, &reserved,
                        )?
                {
                    services::drafts::write_draft(
                        db,
                        existing_id,
                        &draft,
                    )?;
                    return Ok(existing_id);
                }
                db.create_chat_with("Новый чат", |id| {
                    services::drafts::write_draft(db, id, &draft)?;
                    if let Some(workspace) = workspace {
                        services::workspaces::assign_chat_in(db, id, &workspace)?;
                    }
                    Ok(())
                })
            })
            .await
    })
    .await?;
    open_changed_chat(state, id).await
}

fn ensure_chat_editor_clean(
    value: &AppState,
) -> Result<()> {
    anyhow::ensure!(
        !value.unsaved,
        "Сохраните или закройте редактор перед сменой чата"
    );
    Ok(())
}

async fn open_changed_chat(
    mut state: Signal<AppState>,
    id: i64,
) -> Result<()> {
    ensure_chat_editor_clean(&state.peek())?;
    refresh(state, Some(id)).await?;
    let mut value = state.write();
    ensure_chat_editor_clean(&value)?;
    value.screen = Screen::Chat;
    value.dialog_history.clear();
    value.set_sidebar(false);
    Ok(())
}

pub(crate) async fn edit_chat(
    mut state: Signal<AppState>,
    chat: i64,
    title: String,
    placement: services::workspaces::Placement,
) -> Result<()> {
    {
        let app = state.peek();
        anyhow::ensure!(
            !app.is_chat_busy(chat),
            "Остановите ответ перед переносом чата"
        );
        anyhow::ensure!(
            !app.workspace_unsaved && !app.unsaved,
            "Сохраните изменения в редакторе перед переносом"
        );
        anyhow::ensure!(
            !app.live_active && !app.uploading,
            "Дождитесь завершения Live или чтения вложений"
        );
    }
    let _change = ChatChange::begin(state)?;
    let store = store(state)?;
    let worker = store.clone();
    let new_title = title.trim().to_owned();
    let workspace =
        services::runtime::blocking(move || {
            services::workspaces::edit_chat(
                &worker, chat, &title, placement,
            )
        })
        .await?;
    let mut app = state.write();
    if !app
        .store
        .as_ref()
        .is_some_and(|active| active.same_database(&store))
    {
        return Ok(());
    }
    app.set_chat_title(chat, new_title);
    if app.active == Some(chat) {
        let moved = app.workspace.as_ref().map(|w| &w.id)
            != workspace.as_ref().map(|w| &w.id);
        app.workspace_name =
            workspace.as_ref().map_or_else(
                || "Все чаты".into(),
                |w| w.name.clone(),
            );
        if moved {
            app.workspace_file = None;
            app.workspace_view = workspace
                .as_ref()
                .is_some_and(|w| !w.folder.is_empty());
            app.workspace_files_revision = app
                .workspace_files_revision
                .wrapping_add(1);
        }
        app.workspace = workspace;
    }
    if app.chat_edit == Some(chat) {
        app.chat_edit = None;
    }
    Ok(())
}

/// Удаляет выбранный чат и обновляет доступную историю.
pub async fn delete_chat(
    state: Signal<AppState>,
    id: i64,
) -> Result<()> {
    anyhow::ensure!(
        !state.read().live_active,
        "Остановите Live перед сменой или удалением чата"
    );
    anyhow::ensure!(
        !state.read().uploading,
        "Дождитесь чтения вложений"
    );
    if state.read().is_chat_busy(id) {
        anyhow::bail!(
            "Остановите текущий ответ перед удалением чата"
        );
    }
    let was_active = state.peek().active == Some(id);
    let _change = ChatChange::begin(state)?;
    let store = store(state)?;
    let (next_chat, cleanup) = services::runtime::background(async move {
        store
            .run(move |db| {
                let candidates =
                    services::attachments::collect_chat_paths(
                        db, id,
                    )?;
                let deleted = db.delete_chat(id)?;
                let next_chat = if deleted && was_active {
                    Some(db.create_chat("Новый чат")?)
                } else {
                    None
                };
                if !deleted || candidates.is_empty() {
                    return Ok((next_chat, None));
                }
                let still_referenced =
                    services::attachments::collect_referenced_paths(
                        db,
                    )?;
                Ok((next_chat, Some((candidates, still_referenced))))
            })
            .await
    })
    .await?;
    if let Some((candidates, still_referenced)) = cleanup {
        services::runtime::blocking(move || {
            let root = services::paths::app_data_dir()?;
            services::attachments::cleanup_unreferenced_chat_files(
                &root,
                &candidates,
                &still_referenced,
            );
            Ok(())
        })
        .await?;
    }
    if !state.read().any_busy() {
        services::runtime::blocking(
            services::litert::reset_context,
        )
        .await?;
    }
    refresh(state, next_chat).await
}

pub async fn export_chat(
    mut state: Signal<AppState>,
) -> Result<()> {
    let store = store(state)?;
    let id =
        state.read().active.context("Чат не выбран")?;
    let path = services::runtime::blocking(move || {
        store.with(|db| {
            let title = db
                .list_chats()?
                .into_iter()
                .find(|c| c.0 == id)
                .map(|c| c.1)
                .unwrap_or_default();
            services::exports::save_markdown(
                &title,
                &db.get_messages(id)?,
            )
        })
    })
    .await?;
    state.write().notice = Some(format!(
        "Экспорт сохранён: {}",
        path.display()
    ));
    Ok(())
}

/// Импортирует переписку из Markdown-файла в новый чат и открывает его.
pub async fn import_chat(
    mut state: Signal<AppState>,
    file_name: String,
    bytes: Vec<u8>,
) -> Result<()> {
    let text = String::from_utf8(bytes).context(
        "Файл чата должен быть в кодировке UTF-8",
    )?;
    let (parsed_title, messages) =
        services::exports::parse_markdown(&text);
    anyhow::ensure!(
        !messages.is_empty(),
        "В файле не найдены сообщения в формате Xopilot (## Вы / ## Xopilot)"
    );
    let title = if parsed_title.is_empty() {
        std::path::Path::new(&file_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Импортированный чат")
            .to_owned()
    } else {
        parsed_title
    };
    let count = messages.len();
    let _change = ChatChange::begin(state)?;
    let reserved = state.peek().scheduled_chats();
    persist_draft(state).await?;
    let store = store(state)?;
    let chat_id = services::runtime::blocking(move || {
        store.with(|db| {
            let id = if let Some(existing_id) =
                services::chat_store::reusable_empty_chat(
                    db, &reserved,
                )? {
                db.rename_chat(existing_id, &title)?;
                existing_id
            } else {
                db.create_chat(&title)?
            };
            let mut imported: Vec<(i64, String)> =
                Vec::with_capacity(messages.len());
            for (role, raw_content) in messages {
                let mut reply_to: Option<i64> = None;
                let mut content = raw_content;
                if role == "user" {
                    let first_line = content
                        .lines()
                        .next()
                        .unwrap_or("")
                        .trim();
                    let quote = first_line
                        .strip_prefix("> Re:")
                        .or_else(|| {
                            first_line.strip_prefix(">Re:")
                        })
                        .or_else(|| {
                            first_line.strip_prefix("Re:")
                        })
                        .map(|s| {
                            s.trim()
                                .trim_end_matches("...")
                                .trim_end_matches('…')
                                .trim()
                        })
                        .filter(|s| s.chars().count() >= 6);
                    if let Some(needle) = quote {
                        let needle_lower =
                            needle.to_lowercase();
                        let prefix: String = needle_lower
                            .chars()
                            .take(40)
                            .collect();
                        if let Some((orig_id, _)) = imported
                            .iter()
                            .rev()
                            .find(|(_, prev)| {
                                prev.to_lowercase()
                                    .contains(&prefix)
                            })
                        {
                            reply_to = Some(*orig_id);
                            if let Some((_, rest)) =
                                content.split_once('\n')
                            {
                                let cleaned = rest.trim();
                                if !cleaned.is_empty() {
                                    content =
                                        cleaned.to_owned();
                                }
                            }
                        }
                    }
                }
                let saved = db.append_chat_message(
                    id,
                    &role,
                    &content,
                    reply_to,
                    &[],
                    None,
                    false,
                )?;
                imported.push((saved.id, content));
            }
            Ok(id)
        })
    })
    .await?;
    state.write().notice =
        Some(format!("Чат импортирован ({count})"));
    refresh(state, Some(chat_id)).await
}

pub(super) fn apply_chat_title(
    mut state: Signal<AppState>,
    chat_id: i64,
    title: String,
) {
    state.write().set_chat_title(chat_id, title);
}

pub(super) async fn spawn_chat_title_generation(
    state: Signal<AppState>,
    store: Store,
    chat_id: i64,
    config: services::generation::Configuration,
    history: Vec<advanced_xopilot::db::StoredMessage>,
    answer: String,
) {
    let Some(expected) = state
        .peek()
        .chats
        .iter()
        .find(|item| item.id == chat_id)
        .map(|item| item.title.clone())
    else {
        return;
    };
    let token = CancellationToken::new();
    match services::api_chat::REQUEST_STORE
        .scope(
            store.clone(),
            services::chat_title::generate_title(
                config,
                &history,
                Some(&answer),
                token,
            ),
        )
        .await
    {
        Ok(title) => {
            let save_store = store.clone();
            let saved_title = title.clone();
            let previous = expected.clone();
            match services::runtime::blocking(move || {
                save_store.with(|db| {
                    Ok(db.rename_chat_if(
                        chat_id,
                        &previous,
                        &saved_title,
                    )?)
                })
            })
            .await
            {
                Ok(true)
                    if state
                        .peek()
                        .store
                        .as_ref()
                        .is_some_and(|active| {
                            active.same_database(&store)
                        })
                        && state
                            .peek()
                            .chats
                            .iter()
                            .any(|chat| {
                                chat.id == chat_id
                                    && chat.title
                                        == expected
                            }) =>
                {
                    apply_chat_title(state, chat_id, title)
                }
                Ok(_) => {}
                Err(error) => tracing::warn!(
                    "Не удалось сохранить название чата: {error:#}"
                ),
            }
        }
        Err(error) => {
            tracing::warn!(
                "Не удалось сгенерировать название чата: {error:#}"
            );
        }
    }
}
