// Файл: App/services/chat/chat_store.rs
// Описание: Навигация и сообщения; прежние таблицы и идентификаторы чатов.
use super::{
    db::Store,
    drafts::{Draft, read_draft},
};
use advanced_xopilot::db::{Database, StoredMessage};
use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(
    Clone, Debug, PartialEq, Serialize, Deserialize,
)]
pub struct Chat {
    pub id: i64,
    pub title: String,
    pub count: i64,
    #[serde(default)]
    pub workspace_name: Option<String>,
}

pub struct Snapshot {
    pub chats: Vec<Chat>,
    pub active: i64,
    pub messages: Vec<StoredMessage>,
    pub draft: Draft,
    pub theme: String,
    pub workspace_name: String,
    pub workspace: Option<super::workspaces::Workspace>,
    pub bookmarks: std::collections::HashSet<i64>,
    pub requests: super::task_history::Requests,
}

/// Собирает элементы истории с названиями и привязками к проектам.
pub fn list_chat_items(db: &Database) -> Result<Vec<Chat>> {
    let spaces =
        super::workspaces::read_workspaces(db).ok();
    Ok(db
        .list_chat_summaries()?
        .into_iter()
        .map(|(id, title, count)| {
            let workspace_name = spaces
                .as_ref()
                .and_then(|s| s.for_chat(id))
                .map(|w| w.name.clone())
                .filter(|n| !n.trim().is_empty());
            Chat {
                id,
                title,
                count,
                workspace_name,
            }
        })
        .collect())
}

/// Восстанавливает нужный снимок данных из хранилища.
pub fn load(
    db: &Database,
    requested: Option<i64>,
) -> Result<Snapshot> {
    let mut chats = list_chat_items(db)?;
    if chats.is_empty() {
        db.create_chat("Новый чат")?;
        chats = list_chat_items(db)?;
    }
    let saved = db
        .get_setting("active_chat_id")?
        .and_then(|s| s.parse().ok());
    let active = requested
        .or(saved)
        .filter(|id| chats.iter().any(|c| c.id == *id))
        .unwrap_or(chats[0].id);
    db.set_setting("active_chat_id", &active.to_string())?;
    let spaces = super::workspaces::read_workspaces(db)?;
    let workspace = spaces.for_chat(active).cloned();
    let workspace_name = workspace
        .as_ref()
        .map(|w| w.name.clone())
        .unwrap_or_else(|| "Все чаты".into());
    let messages = db.get_messages(active)?;
    let requests =
        super::task_history::RequestStatus::load(
            db, &messages,
        )?;
    Ok(Snapshot {
        chats,
        active,
        messages,
        requests,
        draft: read_draft(db, active)?,
        theme: db
            .get_setting("theme")?
            .unwrap_or_else(|| "light".into()),
        workspace_name,
        workspace,
        bookmarks: super::message_navigation::marked_in(
            db, active,
        )?,
    })
}

/// Получает снимок чата в фоновой задаче.
pub async fn snapshot(
    store: &Store,
    requested: Option<i64>,
) -> Result<Snapshot> {
    store.run(move |db| load(db, requested)).await
}

/// Находит пустой чат, который можно открыть вместо создания нового.
/// Не меняем назначение чатов с проектом, черновиком или ожидающим таймером.
pub(crate) fn reusable_empty_chat(
    db: &Database,
    reserved: &[i64],
) -> Result<Option<i64>> {
    let spaces = super::workspaces::read_workspaces(db)?;
    for (id, title, _) in db.list_chats()? {
        if !reserved.contains(&id)
            && title == "Новый чат"
            && spaces.for_chat(id).is_none()
            && read_draft(db, id).is_ok_and(|saved| {
                saved == Draft::default()
            })
            && db.get_messages(id)?.is_empty()
        {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::drafts::write_draft;

    #[test]
    fn only_an_empty_chat_without_a_draft_is_reused() {
        let db =
            Database::open(":memory:", "test-key").unwrap();
        let chat = db.create_chat("Новый чат").unwrap();
        assert_eq!(
            reusable_empty_chat(&db, &[]).unwrap(),
            Some(chat)
        );
        assert_eq!(
            reusable_empty_chat(&db, &[chat]).unwrap(),
            None
        );
        let draft = Draft {
            text: "длинный текст".into(),
            ..Draft::default()
        };
        write_draft(&db, chat, &draft).unwrap();
        assert_eq!(
            reusable_empty_chat(&db, &[]).unwrap(),
            None
        );
    }

    #[test]
    fn empty_project_chat_is_not_reused() {
        let db =
            Database::open(":memory:", "test-key").unwrap();
        let chat = db.create_chat("Новый чат").unwrap();
        db.set_setting(
            crate::services::workspaces::KEY,
            &serde_json::json!({
                "items": [{"id": "w", "name": "Проект"}],
                "chats": {chat.to_string(): "w"}
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(
            reusable_empty_chat(&db, &[]).unwrap(),
            None
        );
    }
}
