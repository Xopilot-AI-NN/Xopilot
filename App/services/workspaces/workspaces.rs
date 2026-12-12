// Файл: App/services/workspaces/workspaces.rs
// Описание: Пространства с инструкциями, папкой и привязкой чатов.
use super::db::{Store, read_json, write_json};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

pub const KEY: &str = "workspaces_v1";

#[derive(
    Clone, Default, Debug, PartialEq, Serialize, Deserialize,
)]
#[serde(default)]
pub struct Workspace {
    pub id: String,
    pub name: String,
    pub instructions: String,
    #[serde(alias = "folder_path")]
    pub folder: String,
    pub icon: String,
    pub materials: Vec<serde_json::Value>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Workspaces {
    pub items: Vec<Workspace>,
    pub chats: HashMap<String, String>,
    pub selected: String,
    folders_migrated: bool,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for Workspaces {
    /// Задаёт исходное состояние без запущенных действий.
    fn default() -> Self {
        Self {
            items: vec![],
            chats: HashMap::new(),
            selected: "all".into(),
            folders_migrated: false,
            extra: BTreeMap::new(),
        }
    }
}

impl Workspaces {
    pub(crate) fn for_chat(
        &self,
        chat: i64,
    ) -> Option<&Workspace> {
        let id = self.chats.get(&chat.to_string())?;
        self.items
            .iter()
            .find(|workspace| &workspace.id == id)
    }
}

/// Читает проекты, сохраняя поля прежних записей.
pub fn list_workspaces(
    store: &Store,
) -> Result<Workspaces> {
    store.with(read_workspaces)
}

pub(crate) fn read_workspaces(
    db: &advanced_xopilot::db::Database,
) -> Result<Workspaces> {
    let mut state: Workspaces = read_json(db, KEY)?;
    if !state.folders_migrated {
        for item in state
            .items
            .iter_mut()
            .filter(|item| item.folder.is_empty())
        {
            let key = format!("project_access:{}", item.id);
            let Some(raw) = db.get_setting(&key)? else {
                continue;
            };
            let Ok(access) = serde_json::from_str::<
                serde_json::Value,
            >(&raw) else {
                continue;
            };
            if access["enabled"].as_bool() == Some(true)
                && let Some(root) = access["root"].as_str()
            {
                item.folder = root.into();
            }
        }
    }
    Ok(state)
}

fn update_workspaces(
    db: &advanced_xopilot::db::Database,
    update: impl FnOnce(&mut Workspaces) -> Result<()>,
) -> Result<Workspaces> {
    let mut state = read_workspaces(db)?;
    update(&mut state)?;
    // После импорта пустая папка означает явное отключение доступа.
    state.folders_migrated = true;
    write_json(db, KEY, &state)?;
    Ok(state)
}

/// Проверяет и сохраняет проект вместе с инструкциями и папкой.
pub fn save_workspace(
    store: &Store,
    mut item: Workspace,
) -> Result<Workspaces> {
    item.name = item.name.trim().into();
    ensure!(
        !item.name.is_empty(),
        "Введите название пространства"
    );
    if !item.folder.is_empty() {
        ensure!(
            std::path::Path::new(&item.folder).is_dir(),
            "Папка проекта не найдена"
        );
    }
    if item.id.is_empty() {
        item.id = uuid::Uuid::new_v4().to_string();
    }
    store.with(|db| {
        update_workspaces(db, |state| {
            state.items.retain(|w| w.id != item.id);
            state.items.push(item);
            Ok(())
        })
    })
}

/// Удаляет пространство, сохраняя его файлы и переписку.
pub fn delete_workspace(
    store: &Store,
    id: &str,
) -> Result<Workspaces> {
    store.with(|db| {
        update_workspaces(db, |state| {
            state.items.retain(|w| w.id != id);
            state.chats.retain(|_, w| w != id);
            if state.selected == id {
                state.selected = "all".into();
            }
            Ok(())
        })
    })
}

/// Меняет привязку чата к проекту.
pub fn assign_chat(
    store: &Store,
    chat_id: i64,
    workspace_id: &str,
) -> Result<Workspaces> {
    store.with(|db| {
        assign_chat_in(db, chat_id, workspace_id)
    })
}

pub(crate) fn assign_chat_in(
    db: &advanced_xopilot::db::Database,
    chat_id: i64,
    workspace_id: &str,
) -> Result<Workspaces> {
    update_workspaces(db, |state| {
        ensure!(
            workspace_id == "all"
                || state
                    .items
                    .iter()
                    .any(|w| w.id == workspace_id),
            "Пространство удалено"
        );
        state.chats.insert(
            chat_id.to_string(),
            workspace_id.into(),
        );
        Ok(())
    })
}

/// Возвращает инструкции и папку проекта выбранного разговора.
pub fn chat_workspace(
    store: &Store,
    chat_id: i64,
) -> Result<Workspace> {
    let state = list_workspaces(store)?;
    Ok(state.for_chat(chat_id).cloned().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use advanced_xopilot::db::Database;
    use serde_json::json;

    #[test]
    fn save_returns_the_committed_catalog_with_malformed_legacy_access()
     {
        let store = Store::new(
            Database::open(":memory:", &"a".repeat(64))
                .unwrap(),
        );
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_str().unwrap();
        store.write(KEY, &json!({"items": [
            {"id": "broken", "name": "Broken"},
            {"id": "legacy", "name": "Legacy", "future_field": true}
        ]})).unwrap();
        store
            .with(|db| {
                db.set_setting(
                    "project_access:broken",
                    "not JSON",
                )?;
                Ok(())
            })
            .unwrap();
        store
            .write(
                "project_access:legacy",
                &json!({"enabled": true, "root": folder}),
            )
            .unwrap();

        let before = list_workspaces(&store).unwrap();
        assert!(before.items[0].folder.is_empty());
        assert_eq!(before.items[1].folder, folder);

        let saved = save_workspace(
            &store,
            Workspace {
                name: " New project ".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let mut new = saved
            .items
            .iter()
            .find(|item| item.name == "New project")
            .unwrap()
            .clone();
        assert!(!new.id.is_empty());
        assert_eq!(
            list_workspaces(&store).unwrap().items,
            saved.items
        );
        assert_eq!(
            saved.items[1].extra["future_field"],
            true
        );

        new.name = "Renamed".into();
        assert_eq!(
            save_workspace(&store, new)
                .unwrap()
                .items
                .len(),
            3
        );

        let mut legacy = before.items[1].clone();
        legacy.folder.clear();
        let saved = save_workspace(&store, legacy).unwrap();
        assert_eq!(
            saved.items,
            list_workspaces(&store).unwrap().items
        );
        assert!(
            saved
                .items
                .iter()
                .find(|item| item.id == "legacy")
                .unwrap()
                .folder
                .is_empty()
        );
        assert_eq!(
            store
                .with(|db| Ok(db.get_setting(
                    "project_access:broken"
                )?))
                .unwrap()
                .as_deref(),
            Some("not JSON")
        );
    }
}
