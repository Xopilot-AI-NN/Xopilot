//! Состояние панелей Workbench без тел документов, ревизий и черновиков.
use super::{db::Store, workspaces::Workspace};
use anyhow::Result;

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(
    any(target_os = "linux", target_os = "windows"),
    derive(serde::Serialize, serde::Deserialize),
    serde(default)
)]
pub struct Layout {
    pub files_open: bool,
    pub editor_open: bool,
    pub files_width: u16,
    pub editor_width: u16,
    pub tabs: Vec<String>,
    pub active: Option<String>,
    pub secondary: Option<String>,
    pub recent: Vec<String>,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            files_open: true,
            editor_open: false,
            files_width: 240,
            editor_width: 420,
            tabs: Vec::new(),
            active: None,
            secondary: None,
            recent: Vec::new(),
        }
    }
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "windows"
)))]
pub fn load(
    _store: &Store,
    _workspace: &Workspace,
) -> Result<Layout> {
    anyhow::bail!(
        "Раскладка Workbench доступна только на Desktop (Linux и Windows)"
    )
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "windows"
)))]
pub fn save(
    _store: &Store,
    _workspace: &Workspace,
    _layout: &Layout,
) -> Result<()> {
    anyhow::bail!(
        "Раскладка Workbench доступна только на Desktop (Linux и Windows)"
    )
}

#[cfg(any(
    target_os = "linux",
    target_os = "windows"
))]
pub use linux::{load, save};

#[cfg(any(target_os = "linux", target_os = "windows"))]
mod linux {
    use super::{Layout, Result, Store, Workspace};
    use crate::services::{
        project_snapshot::{
            ProjectRoot, file_id_bytes, fstat,
        },
        workspace_document::valid_path,
    };
    use anyhow::{Context, ensure};
    use serde_json::{Map, Value};
    use sha2::{Digest, Sha256};
    use std::{
        collections::HashSet, path::Path, time::UNIX_EPOCH,
    };

    const MAX_TABS: usize = 32;
    const MAX_RECENT: usize = 16;
    const MAX_RECORD: usize = 128 * 1024;

    fn key(
        workspace: &Workspace,
    ) -> Result<Option<String>> {
        if workspace.id.is_empty()
            || workspace.folder.is_empty()
        {
            return Ok(None);
        }
        let dir = ProjectRoot::open_root(Path::new(
            &workspace.folder,
        ))?;
        let stat = fstat(&dir)?;
        let meta = dir.metadata()?;
        let mut hash = Sha256::new();
        hash.update(
            (workspace.id.len() as u64).to_le_bytes(),
        );
        hash.update(workspace.id.as_bytes());
        hash.update(file_id_bytes(&stat));
        // ctime меняется при работе с папкой; время создания, если доступно, отсеивает переиспользованный inode.
        if let Ok(created) = meta.created()
            && let Ok(age) =
                created.duration_since(UNIX_EPOCH)
        {
            hash.update(age.as_secs().to_le_bytes());
            hash.update(age.subsec_nanos().to_le_bytes());
        }
        Ok(Some(format!(
            "workspace_layout_v1:{}",
            hex::encode(hash.finalize())
        )))
    }

    fn normalize_paths(
        paths: &[String],
        limit: usize,
    ) -> Vec<String> {
        let mut seen = HashSet::with_capacity(limit);
        paths
            .iter()
            .filter(|path| {
                valid_path(path)
                    && seen.insert(path.as_str())
            })
            .take(limit)
            .cloned()
            .collect()
    }

    impl Layout {
        fn normalized(&self) -> Self {
            let tabs =
                normalize_paths(&self.tabs, MAX_TABS);
            let active = self
                .active
                .as_ref()
                .filter(|path| tabs.contains(path))
                .cloned()
                .or_else(|| tabs.first().cloned());
            let secondary = self
                .secondary
                .as_ref()
                .filter(|path| {
                    Some(*path) != active.as_ref()
                        && tabs.contains(path)
                })
                .cloned();
            Self {
                files_open: self.files_open,
                editor_open: self.editor_open,
                files_width: self
                    .files_width
                    .clamp(160, 360),
                editor_width: self
                    .editor_width
                    .clamp(260, 720),
                tabs,
                active,
                secondary,
                recent: normalize_paths(
                    &self.recent,
                    MAX_RECENT,
                ),
            }
        }
    }

    fn parse(raw: &str) -> Result<Map<String, Value>> {
        ensure!(
            raw.len() <= MAX_RECORD,
            "Превышен лимит размера раскладки Workbench"
        );
        serde_json::from_str(raw).context("Не удалось прочитать раскладку Workbench; исходная запись сохранена")
    }

    pub fn load(
        store: &Store,
        workspace: &Workspace,
    ) -> Result<Layout> {
        let Some(key) = key(workspace)? else {
            return Ok(Layout::default());
        };
        store.with(|db| {
            let Some(raw) = db.get_setting(&key)? else {
                return Ok(Layout::default());
            };
            let layout: Layout = serde_json::from_value(
                Value::Object(parse(&raw)?),
            )?;
            Ok(layout.normalized())
        })
    }

    pub fn save(
        store: &Store,
        workspace: &Workspace,
        layout: &Layout,
    ) -> Result<()> {
        let Some(key) = key(workspace)? else {
            return Ok(());
        };
        let fields =
            serde_json::to_value(layout.normalized())?;
        let Value::Object(fields) = fields else {
            unreachable!("Layout is a JSON object")
        };
        store.with(|db| {
            let mut record = db
                .get_setting(&key)?
                .as_deref()
                .map(parse)
                .transpose()?
                .unwrap_or_default();
            // Обновляем только поля W1, сохраняя неизвестные поля той же записи.
            record.extend(fields);
            let raw = serde_json::to_string(&record)?;
            ensure!(
                raw.len() <= MAX_RECORD,
                "Превышен лимит размера раскладки Workbench"
            );
            db.set_setting(&key, &raw)?;
            Ok(())
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use advanced_xopilot::db::Database;
        use serde_json::json;
        use std::fs;
        #[cfg(unix)]
        use std::os::unix::fs::symlink;

        fn workspace(id: &str, folder: &Path) -> Workspace {
            Workspace {
                id: id.into(),
                folder: folder.to_str().unwrap().into(),
                ..Workspace::default()
            }
        }

        #[test]
        fn workbench_layout_round_trips_sqlcipher_and_isolates_id_and_folder()
         {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("profile.db");
            let root = dir.path().join("project");
            fs::create_dir(&root).unwrap();
            let other = dir.path().join("other");
            fs::create_dir(&other).unwrap();
            let project = workspace("alpha", &root);
            let layout = Layout {
                files_open: true,
                editor_open: true,
                tabs: vec![
                    "src/main.rs".into(),
                    "README.md".into(),
                ],
                active: Some("src/main.rs".into()),
                secondary: Some("README.md".into()),
                recent: vec![
                    "README.md".into(),
                    "src/main.rs".into(),
                ],
                ..Layout::default()
            };
            let password = "a".repeat(64);
            {
                let store = Store::new(
                    Database::open(&db, &password).unwrap(),
                );
                assert_eq!(
                    load(&store, &project).unwrap(),
                    Layout::default()
                );
                save(&store, &project, &layout).unwrap();
            }
            assert!(
                !fs::read(&db)
                    .unwrap()
                    .starts_with(b"SQLite format 3\0")
            );
            let store = Store::new(
                Database::open(&db, &password).unwrap(),
            );
            fs::write(
                root.join("README.md"),
                "different folder mtime",
            )
            .unwrap();
            assert_eq!(
                load(&store, &project).unwrap(),
                layout
            );
            assert_eq!(
                load(&store, &workspace("beta", &root))
                    .unwrap(),
                Layout::default()
            );
            assert_eq!(
                load(&store, &workspace("alpha", &other))
                    .unwrap(),
                Layout::default()
            );
            #[cfg(unix)]
            {
                let alias = dir.path().join("alias");
                symlink(&root, &alias).unwrap();
                assert!(
                    load(
                        &store,
                        &workspace("alpha", &alias)
                    )
                    .is_err()
                );
            }
            fs::rename(&root, dir.path().join("retired"))
                .unwrap();
            fs::create_dir(&root).unwrap();
            assert_eq!(
                load(&store, &project).unwrap(),
                Layout::default()
            );
        }

        #[test]
        fn workbench_layout_normalizes_paths_and_preserves_unknown_fields()
         {
            let dir = tempfile::tempdir().unwrap();
            let store = Store::new(
                Database::open(":memory:", &"b".repeat(64))
                    .unwrap(),
            );
            let project = workspace("alpha", dir.path());
            let storage_key =
                key(&project).unwrap().unwrap();
            let legacy = json!({"items": [{"id": "alpha", "unknown": true}]});
            store
                .write(
                    crate::services::workspaces::KEY,
                    &legacy,
                )
                .unwrap();
            let future = json!({"values": [1, null], "enabled": true});
            let original = json!({"future": future, "tabs": ["README.md", "../outside.txt", "README.md"]});
            store.write(&storage_key, &original).unwrap();
            assert_eq!(
                load(&store, &project).unwrap().tabs,
                ["README.md"]
            );
            assert_eq!(
                store.read::<Value>(&storage_key).unwrap(),
                original
            );

            let mut paths: Vec<String> = [
                "",
                "/absolute",
                "../escape",
                "a/../b",
                "a//b",
                "./a",
                "a/",
                "C:/x",
                "a\\b",
                "x\0y",
                ".env",
                "a/secret.txt",
                "README.md",
                "README.md",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect();
            paths.push(vec!["a".repeat(250); 5].join("/"));
            paths.push("b".repeat(256));
            paths.extend(
                (0..100).map(|i| format!("src/{i}.rs")),
            );
            let layout = Layout {
                files_width: 1,
                editor_width: u16::MAX,
                tabs: paths.clone(),
                recent: paths,
                active: Some("../escape".into()),
                secondary: Some("README.md".into()),
                ..Layout::default()
            };
            save(&store, &project, &layout).unwrap();
            let restored = load(&store, &project).unwrap();
            assert_eq!(restored.tabs.len(), MAX_TABS);
            assert_eq!(restored.recent.len(), MAX_RECENT);
            assert_eq!(
                restored.tabs[..2],
                ["README.md", "src/0.rs"]
            );
            assert_eq!(
                restored.active.as_deref(),
                Some("README.md")
            );
            assert!(restored.secondary.is_none());
            assert_eq!(
                (
                    restored.files_width,
                    restored.editor_width
                ),
                (160, 720)
            );
            let record =
                store.read::<Value>(&storage_key).unwrap();
            assert_eq!(record["future"], future);
            assert_eq!(
                record.as_object().unwrap().len(),
                9
            );
            assert_eq!(
                store
                    .read::<Value>(
                        crate::services::workspaces::KEY
                    )
                    .unwrap(),
                legacy
            );
        }

        #[test]
        fn workbench_layout_does_not_replace_malformed_records()
         {
            let dir = tempfile::tempdir().unwrap();
            let store = Store::new(
                Database::open(":memory:", &"c".repeat(64))
                    .unwrap(),
            );
            let project = workspace("alpha", dir.path());
            let storage_key =
                key(&project).unwrap().unwrap();
            let oversized = " ".repeat(MAX_RECORD + 1);
            for raw in ["{broken", "[]", &oversized] {
                store
                    .with(|db| {
                        Ok(db.set_setting(
                            &storage_key,
                            raw,
                        )?)
                    })
                    .unwrap();
                assert!(load(&store, &project).is_err());
                assert!(
                    save(
                        &store,
                        &project,
                        &Layout::default()
                    )
                    .is_err()
                );
                assert_eq!(
                    store
                        .with(|db| Ok(
                            db.get_setting(&storage_key)?
                        ))
                        .unwrap()
                        .as_deref(),
                    Some(raw)
                );
            }
        }
    }
}
