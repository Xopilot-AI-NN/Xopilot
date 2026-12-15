// Описание: Статистика автоматически созданного профиля, без регистрации и паролей.
use super::{db::Store, paths};
use anyhow::Result;
use std::path::Path;
#[derive(Clone, Default, PartialEq)]
pub struct Usage {
    pub chats: usize,
    pub messages: i64,
    pub bytes: u64,
    pub cached_cloud: bool,
    pub storage: StorageUsage,
}

#[derive(Clone, Default, PartialEq)]
pub struct StorageUsage {
    pub database: u64,
    pub materials: u64,
    pub exports: u64,
    pub media_cache: u64,
    pub other: u64,
}

#[derive(Clone, Copy)]
enum Category {
    Database,
    Materials,
    Exports,
    MediaCache,
    Other,
}

impl Category {
    fn from_root(name: &str) -> Self {
        match name {
            "xopilot.db" | "xopilot.db-wal"
            | "xopilot.db-shm" | "xopilot.db-journal" => {
                Self::Database
            }
            "materials" => Self::Materials,
            "exports" => Self::Exports,
            "media-cache-v1" => Self::MediaCache,
            _ => Self::Other,
        }
    }
}

impl StorageUsage {
    fn add(&mut self, category: Category, bytes: u64) {
        let count = match category {
            Category::Database => &mut self.database,
            Category::Materials => &mut self.materials,
            Category::Exports => &mut self.exports,
            Category::MediaCache => &mut self.media_cache,
            Category::Other => &mut self.other,
        };
        *count = count.saturating_add(bytes);
    }

    fn total(&self) -> u64 {
        [
            self.database,
            self.materials,
            self.exports,
            self.media_cache,
            self.other,
        ]
        .into_iter()
        .fold(0, u64::saturating_add)
    }
}
/// Подсчитывает чаты, сообщения и размер данных профиля без весов моделей и runtime.
pub fn usage(store: &Store, root: &Path) -> Result<Usage> {
    let (chats, messages, cached_cloud) =
        store.with(|db| {
            let _ = db.checkpoint_wal();
            Ok((
                db.list_chats()?.len(),
                db.total_message_count()?,
                db.get_setting("cloud_account_v1")?
                    .is_some(),
            ))
        })?;
    let storage = scan_storage(
        root,
        root == paths::base_data_dir()?.as_path(),
    )?;
    Ok(Usage {
        chats,
        messages,
        bytes: storage.total(),
        cached_cloud,
        storage,
    })
}

fn scan_storage(
    root: &Path,
    is_base: bool,
) -> Result<StorageUsage> {
    let mut storage = StorageUsage::default();
    let mut pending = vec![(root.to_path_buf(), None)];
    let mut count = 0;
    'scan: while let Some((dir, parent_category)) =
        pending.pop()
    {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                count += 1;
                if count > 100_000 {
                    break 'scan;
                }
                let category = match parent_category {
                    Some(category) => category,
                    None => {
                        let name = entry.file_name();
                        let name = name.to_string_lossy();
                        if is_base
                            && [
                                "accounts", "models",
                                "runtime",
                            ]
                            .contains(&name.as_ref())
                        {
                            continue;
                        }
                        Category::from_root(&name)
                    }
                };
                let kind = entry.file_type()?;
                if kind.is_dir() {
                    pending.push((
                        entry.path(),
                        Some(category),
                    ));
                } else if kind.is_file() {
                    storage.add(
                        category,
                        entry.metadata()?.len(),
                    );
                }
            }
        }
    }
    Ok(storage)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breakdown_counts_nested_files_without_models_and_runtime()
     {
        let dir = tempfile::tempdir().unwrap();
        for (path, size) in [
            ("xopilot.db", 3),
            ("xopilot.db-wal", 5),
            ("materials/chat/photo", 7),
            ("exports/note", 11),
            ("media-cache-v1/audio", 13),
            ("other", 17),
            ("models/model", 19),
            ("runtime/engine", 23),
            ("accounts/person/db", 29),
        ] {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap())
                .unwrap();
            std::fs::write(path, vec![0; size]).unwrap();
        }
        let storage =
            scan_storage(dir.path(), true).unwrap();
        assert_eq!(
            (
                storage.database,
                storage.materials,
                storage.exports,
                storage.media_cache,
                storage.other
            ),
            (8, 7, 11, 13, 17)
        );
        assert_eq!(storage.total(), 56);
    }

    #[test]
    fn usage_checkpoints_wal_so_repeated_navigation_does_not_grow_database()
     {
        let dir = tempfile::tempdir().unwrap();
        let db = advanced_xopilot::db::Database::open(
            dir.path().join("xopilot.db"),
            "00".repeat(32).as_str(),
        )
        .unwrap();
        let store = Store::new(db);
        store
            .with(|db| {
                db.set_setting(
                    "ui_session_v1",
                    r#"{"settings_section":6}"#,
                )?;
                Ok(())
            })
            .unwrap();
        let first = usage(&store, dir.path()).unwrap();
        for section in
            [None, Some(6), None, Some(6), None, Some(6)]
        {
            store
                .with(|db| {
                    let raw = serde_json::json!({ "settings_section": section }).to_string();
                    db.apply_sync_settings(&[], &[("ui_session_v1".into(), raw)])?;
                    Ok(())
                })
                .unwrap();
        }
        let second = usage(&store, dir.path()).unwrap();
        assert_eq!(
            first.storage.database,
            second.storage.database
        );
    }
}
