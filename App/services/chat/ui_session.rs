// Описание: Минимальный снимок навигации хранится в SQLCipher, а не в открытом файле.
// Android вправе удалить фоновый процесс. Поэтому одного Signal или WebView history недостаточно.
// Не восстанавливаем разрешения агента и не продолжаем незавершённые команды автоматически:
// они остаются в журнале действий и после прерывания требуют нового решения пользователя.
use super::db::{Store, read_json};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const STORAGE_SETTINGS_SECTION: usize = 6;
pub const PRIVACY_SETTINGS_SECTION: usize = 7;
pub const INTEGRATIONS_SETTINGS_SECTION: usize = 8;

#[derive(
    Clone,
    Copy,
    PartialEq,
    Default,
    Debug,
    Serialize,
    Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Screen {
    #[default]
    Chat,
    Settings,
    Workspaces,
    Canvas,
    Templates,
    Chats,
    Materials,
    Private,
    Model,
    Api,
    Account,
    Memory,
}

#[derive(
    Clone, Default, PartialEq, Serialize, Deserialize,
)]
#[serde(default)]
pub struct Session {
    pub screen: Screen,
    pub settings_section: Option<usize>,
    pub sidebar: bool,
    pub panel_docked: bool,
    pub workspace_view: bool,
    pub history: Vec<Screen>,
    #[serde(serialize_with = "serialize_scrolls")]
    pub scrolls: HashMap<String, f64>,
    pub chat_scroll: f64,
}

// Один снимок должен давать одинаковый JSON, даже если WebView прислал позиции в другом порядке.
fn serialize_scrolls<S>(
    scrolls: &HashMap<String, f64>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    let sorted: std::collections::BTreeMap<_, _> =
        scrolls.iter().collect();
    sorted.serialize(serializer)
}

/// Восстанавливает только ограниченный снимок; ошибки старого UI не блокируют саму историю.
pub fn load(store: &Store) -> Result<Session> {
    store.with(|db| {
        let mut value: Session =
            read_json(db, "ui_session_v1")
                .unwrap_or_default();
        value.settings_section =
            value.settings_section.filter(|section| {
                *section <= INTEGRATIONS_SETTINGS_SECTION
            });
        value.history.truncate(16);
        value.scrolls.retain(|key, value| {
            key.len() < 100 && value.is_finite()
        });
        if !value.chat_scroll.is_finite() {
            value.chat_scroll = 0.0;
        }
        Ok(value)
    })
}

/// Записывает навигацию вместе с черновиком в одной транзакции перед сворачиванием.
/// Используем существующую атомарную запись settings, не меняя схему и ключи прежней истории.
/// Если приложение прервётся посреди записи, SQLite оставит целым предыдущий снимок.
pub fn save(
    store: &Store,
    session: &Session,
    active: Option<i64>,
    draft: &super::drafts::Draft,
) -> Result<()> {
    store.with(|db| {
        let mut updates = Vec::new();
        let session_changed =
            match db.get_setting("ui_session_v1")? {
                Some(raw) => {
                    serde_json::from_str::<Session>(&raw)
                        .map(|saved| saved != *session)
                        .unwrap_or(false)
                }
                None => *session != Session::default(),
            };
        if session_changed {
            updates.push((
                "ui_session_v1".into(),
                serde_json::to_string(session)?,
            ));
        }
        if let Some(id) = active {
            let key = format!("draft:{id}");
            let draft_changed = match db
                .get_setting(&key)?
            {
                Some(raw) => serde_json::from_str::<
                    super::drafts::Draft,
                >(&raw)
                .map(|saved| saved != *draft)
                .unwrap_or(false),
                None => {
                    *draft
                        != super::drafts::Draft::default()
                }
            };
            if draft_changed {
                updates.push((
                    key,
                    serde_json::to_string(draft)?,
                ));
            }
        }
        if !updates.is_empty() {
            db.apply_sync_settings(&[], &updates)?;
        }
        Ok(())
    })
}
