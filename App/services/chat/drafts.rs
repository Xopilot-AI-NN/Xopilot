// Файл: App/services/chat/drafts.rs
// Описание: Черновики и вложения хранятся вместе с историей.
use super::db::{read_json, write_json};
use advanced_xopilot::db::Database;
use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(
    Clone, Default, Debug, PartialEq, Serialize, Deserialize,
)]
pub struct Draft {
    #[serde(default)]
    pub text: String,
    #[serde(default, deserialize_with = "read_files")]
    pub files: Vec<(String, String)>,
    #[serde(default)]
    pub reply_to: Option<i64>,
}

fn read_files<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Vec<(String, String)>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Attachment {
        Named((String, String)),
        LegacyPath(String),
    }
    let entries =
        Vec::<Attachment>::deserialize(deserializer)?;
    Ok(entries
        .into_iter()
        .map(|entry| match entry {
            Attachment::Named(entry) => entry,
            Attachment::LegacyPath(path) => {
                let name = path
                    .rsplit(['/', '\\'])
                    .find(|part| !part.is_empty())
                    .unwrap_or("Вложение")
                    .to_owned();
                (name, path)
            }
        })
        .collect())
}

/// Восстанавливает текст и пути вложений черновика выбранного чата.
pub fn read_draft(
    db: &Database,
    chat_id: i64,
) -> Result<Draft> {
    read_json(db, &format!("draft:{chat_id}"))
}

/// Сохраняет черновик по ID чата, не затрагивая соседние разговоры.
pub fn write_draft(
    db: &Database,
    chat_id: i64,
    draft: &Draft,
) -> Result<()> {
    write_json(db, &format!("draft:{chat_id}"), draft)
}

/// Сохраняет черновик только если он отличается от уже записанного.
/// Не перезаписывает повреждённый JSON и не создаёт лишних транзакций при простое.
pub fn write_draft_if_changed(
    db: &Database,
    chat_id: i64,
    draft: &Draft,
) -> Result<bool> {
    let key = format!("draft:{chat_id}");
    match db.get_setting(&key)? {
        Some(raw) => {
            let Ok(existing) =
                serde_json::from_str::<Draft>(&raw)
            else {
                return Ok(false);
            };
            if existing == *draft {
                return Ok(false);
            }
        }
        None if *draft == Draft::default() => {
            return Ok(false);
        }
        None => {}
    }
    write_draft(db, chat_id, draft)?;
    Ok(true)
}
