// Файл: App/services/documents/canvases.rs
// Описание: Canvas в зашифрованном хранилище; сохраняем неизвестные поля документов.
use super::db::{Store, read_json, write_json};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const KEY: &str = "canvases_v1";

#[derive(
    Clone, Default, Debug, PartialEq, Serialize, Deserialize,
)]
#[serde(default)]
pub struct Document {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub content: String,
    pub chat_id: Option<i64>,
    pub workspace_id: Option<String>,
    pub updated_at: f64,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

// Keep history in the same encrypted write, outside Document (including agent responses).
#[derive(Deserialize, Serialize)]
struct Stored {
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    xopilot_text_versions_v1: Vec<String>,
    #[serde(flatten)]
    document: Document,
}

pub fn text_versions(
    store: &Store,
    id: &str,
) -> Result<Vec<String>> {
    let records: Vec<Stored> = store.read(KEY)?;
    Ok(records
        .into_iter()
        .find(|row| row.document.id == id)
        .map(|row| row.xopilot_text_versions_v1)
        .unwrap_or_default())
}

/// Возвращает текущее время для метаданных записей.
pub fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

/// Восстанавливает документы Canvas, включая неизвестные поля прежних версий.
pub fn list_documents(
    store: &Store,
) -> Result<Vec<Document>> {
    let records: Vec<Stored> = store.read(KEY)?;
    Ok(records
        .into_iter()
        .map(|record| record.document)
        .collect())
}

/// Адрес для открытия в Canvas или системном браузере.
/// Не принимает относительные адреса, credentials и альтернативные схемы.
pub fn site_url(input: &str) -> Result<reqwest::Url> {
    let input = input.trim();
    ensure!(
        !input.chars().any(|c| c.is_control() || c == '\\')
            && input.get(..8).is_some_and(
                |s| s.eq_ignore_ascii_case("https://")
            ),
        "Введите полный HTTPS-адрес сайта"
    );
    let url = reqwest::Url::parse(input).map_err(|_| {
        anyhow::anyhow!("Некорректный HTTPS-адрес")
    })?;
    ensure!(
        url.has_host()
            && url.username().is_empty()
            && url.password().is_none(),
        "Укажите HTTPS-адрес без логина и пароля"
    );
    Ok(url)
}

/// Проверяет и сохраняет документ Canvas с постоянным ID.
pub fn save_document(
    store: &Store,
    mut document: Document,
) -> Result<Document> {
    ensure!(
        !document.title.trim().is_empty(),
        "Введите название Canvas"
    );
    ensure!(
        ["text", "code", "web", "site", "drawing"]
            .contains(&document.kind.as_str()),
        "Неизвестный вид Canvas"
    );
    if document.kind == "site"
        && !document.content.trim().is_empty()
    {
        site_url(&document.content)?;
    }
    store.with(|db| {
        let mut docs: Vec<Stored> = read_json(db, KEY)?;
        let mut versions = Vec::new();
        let mut timestamp = now();
        if document.id.is_empty() {
            document.id = uuid::Uuid::new_v4().to_string();
        } else {
            let Some(index) = docs.iter().position(|row|row.document.id==document.id) else {
                anyhow::bail!("Canvas удалён. Сохраните текст отдельно.");
            };
            let old = docs.remove(index);
            let previous = old.document;
            // JSON round trips may shift a Unix timestamp by a fraction of a microsecond.
            ensure!((previous.updated_at-document.updated_at).abs()<0.000001,
                "Canvas изменён в другом окне. Скопируйте правки перед повторным открытием.");
            timestamp = timestamp.max(previous.updated_at + 0.001);
            versions = old.xopilot_text_versions_v1;
            if previous.kind != "drawing" && previous.content != document.content {
                versions.insert(0,previous.content);
                let mut bytes=0;
                versions.truncate(10);
                versions.retain(|text| {
                    bytes += text.len();
                    bytes <= 1024 * 1024
                });
            }
        }
        document.updated_at = timestamp;
        docs.push(Stored{document:document.clone(), xopilot_text_versions_v1:versions});
        write_json(db, KEY, &docs)?;
        Ok(document)
    })
}

/// Удаляет документ по ID после решения пользователя в интерфейсе.
pub fn delete_document(
    store: &Store,
    id: &str,
) -> Result<()> {
    store.with(|db| {
        let mut docs: Vec<Stored> = read_json(db, KEY)?;
        docs.retain(|d| d.document.id != id);
        write_json(db, KEY, &docs)
    })
}
