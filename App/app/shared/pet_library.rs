use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{self as atlas, Layout, Manifest, PngLayout};

const MAX_RECORD: usize = 16 * 1024;
const MAX_SETTINGS: usize = 4 * 1024;
const MAX_NAME_CHARS: usize = 80;

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Deserialize,
    Serialize,
)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Mode {
    #[default]
    Disabled,
    Hidden,
    Visible,
}

#[derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    Deserialize,
    Serialize,
)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Settings {
    pub mode: Mode,
    pub active_pet: Option<Uuid>,
    pub desktop: bool,
    pub monitor: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct PetRecord {
    pub id: Uuid,
    pub name: String,
    pub png_path: PathBuf,
    pub layout: Layout,
}

#[derive(Debug, Default)]
pub(crate) struct Load {
    pub settings: Settings,
    pub pets: Vec<PetRecord>,
    pub warnings: Vec<String>,
}

pub(crate) enum Import<'a> {
    Json(&'a Path),
    Png(PngLayout),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RecordFile {
    name: String,
    manifest: Manifest,
}

fn root() -> Result<PathBuf> {
    Ok(crate::services::paths::app_data_dir()?
        .join("pets-v1"))
}

/// Пропускает повреждённые атласы с предупреждениями, но возвращает ошибку, если настройки не читаются.
pub(crate) fn load() -> Result<Load> {
    let root = root()?;
    if !directory_exists(&root)? {
        return Ok(Load::default());
    }
    let path = root.join("settings.json");
    let mut result = Load {
        settings: if file_exists(&path)? {
            read_json(&path, MAX_SETTINGS)?
        } else {
            Settings::default()
        },
        ..Load::default()
    };
    for entry in fs::read_dir(&root)? {
        let entry = entry?;
        let Some(id) = entry
            .file_name()
            .to_str()
            .and_then(canonical_id)
        else {
            continue;
        };
        match load_record(id, &entry.path()) {
            Ok(pet) => result.pets.push(pet),
            Err(error) => result
                .warnings
                .push(format!("Питомец {id}: {error:#}")),
        }
    }
    result.pets.sort_by(|a, b| {
        a.name.cmp(&b.name).then(a.id.cmp(&b.id))
    });
    result.warnings.sort();
    // Удалённая или повреждённая запись не должна мешать показать встроенного питомца.
    if result.settings.active_pet.is_some_and(|id| {
        !result.pets.iter().any(|pet| pet.id == id)
    }) {
        result.settings.active_pet = None;
    }
    Ok(result)
}

/// Копирует проверенный атлас в каталог, не меняя активного питомца.
pub(crate) fn import(
    png: &Path,
    name: Option<&str>,
    source: Import<'_>,
) -> Result<PetRecord> {
    let name = match name {
        Some(name) => valid_name(name)?.to_owned(),
        None if matches!(
            source,
            Import::Png(PngLayout::Grid8x11)
        ) =>
        {
            "Новый питомец".to_owned()
        }
        None => png
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| valid_name(stem).ok())
            .unwrap_or("Питомец")
            .to_owned(),
    };
    let (bytes, layout) = match source {
        Import::Json(json) => atlas::import(png, json)?,
        Import::Png(png_layout) => {
            atlas::import_png(png, png_layout)?
        }
    };
    let root = writable_root()?;
    let id = Uuid::new_v4();
    let dir = root.join(id.to_string());
    let stage = tempfile::tempdir_in(&root)?;
    write_file(&stage.path().join("atlas.png"), &bytes)?;
    let record = RecordFile {
        name: name.clone(),
        manifest: layout.manifest.clone(),
    };
    write_file(
        &stage.path().join("record.json"),
        &serde_json::to_vec_pretty(&record)?,
    )?;
    // Публикуем запись только после того, как оба файла готовы.
    fs::rename(stage.path(), &dir)
        .context("Не удалось сохранить атлас питомца")?;
    Ok(PetRecord {
        id,
        name,
        png_path: dir.join("atlas.png"),
        layout,
    })
}

pub(crate) fn rename(id: Uuid, name: &str) -> Result<()> {
    let name = valid_name(name)?;
    let dir = writable_root()?.join(id.to_string());
    ensure!(
        directory_exists(&dir)?,
        "Питомца нет в каталоге"
    );
    let path = dir.join("record.json");
    let mut record: RecordFile =
        read_json(&path, MAX_RECORD)?;
    record.name = name.to_owned();
    let mut staged = tempfile::NamedTempFile::new_in(&dir)?;
    serde_json::to_writer_pretty(&mut staged, &record)?;
    staged.as_file().sync_all()?;
    staged
        .persist(path)
        .context("Не удалось изменить имя питомца")?;
    Ok(())
}

/// Повторное удаление безопасно. Если удалён активный питомец, `load` вернёт встроенного.
pub(crate) fn remove(id: Uuid) -> Result<()> {
    let root = root()?;
    if directory_exists(&root)? {
        let dir = root.join(id.to_string());
        if directory_exists(&dir)? {
            let trash = tempfile::tempdir_in(&root)?;
            fs::rename(dir, trash.path().join("pet"))?;
            trash.close()?;
        }
    }
    Ok(())
}

pub(crate) fn save_settings(
    settings: &Settings,
) -> Result<()> {
    let root = writable_root()?;
    if let Some(id) = settings.active_pet {
        ensure!(
            directory_exists(&root.join(id.to_string()))?,
            "Питомца {id} нет в каталоге"
        );
    }
    let path = root.join("settings.json");
    file_exists(&path)?;
    let mut staged =
        tempfile::NamedTempFile::new_in(&root)?;
    serde_json::to_writer_pretty(&mut staged, settings)?;
    staged.as_file().sync_all()?;
    staged.persist(&path).context(
        "Не удалось сохранить настройки питомца",
    )?;
    Ok(())
}

fn load_record(id: Uuid, dir: &Path) -> Result<PetRecord> {
    ensure!(
        directory_exists(dir)?,
        "Папка атласа не найдена"
    );
    let record: RecordFile =
        read_json(&dir.join("record.json"), MAX_RECORD)?;
    let name = valid_name(&record.name)?.to_owned();
    let png_path = dir.join("atlas.png");
    ensure!(
        file_exists(&png_path)?,
        "PNG атласа не найден"
    );
    let layout = atlas::validate_stored(
        &atlas::read_png(&png_path)?,
        record.manifest,
    )?;
    Ok(PetRecord {
        id,
        name,
        png_path,
        layout,
    })
}

fn valid_name(name: &str) -> Result<&str> {
    let name = name.trim();
    ensure!(
        !name.is_empty()
            && name.chars().count() <= MAX_NAME_CHARS
            && !name.chars().any(char::is_control),
        "Имя питомца должно содержать от 1 до {MAX_NAME_CHARS} символов без управляющих символов"
    );
    Ok(name)
}

fn canonical_id(name: &str) -> Option<Uuid> {
    let id = Uuid::parse_str(name).ok()?;
    (id.to_string() == name).then_some(id)
}

fn writable_root() -> Result<PathBuf> {
    let root = root()?;
    fs::create_dir_all(&root)?;
    ensure!(
        directory_exists(&root)?,
        "Каталог питомцев не найден"
    );
    Ok(root)
}

fn directory_exists(path: &Path) -> Result<bool> {
    entry_exists(path, |kind| kind.is_dir())
}

fn file_exists(path: &Path) -> Result<bool> {
    entry_exists(path, |kind| kind.is_file())
}

fn entry_exists(
    path: &Path,
    allowed: impl FnOnce(fs::FileType) -> bool,
) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            ensure!(
                allowed(meta.file_type()),
                "Недопустимый тип файла: {}",
                path.display()
            );
            Ok(true)
        }
        Err(error)
            if error.kind() == ErrorKind::NotFound =>
        {
            Ok(false)
        }
        Err(error) => Err(error).with_context(|| {
            format!(
                "Не удалось проверить {}",
                path.display()
            )
        }),
    }
}

fn read_json<T: serde::de::DeserializeOwned>(
    path: &Path,
    limit: usize,
) -> Result<T> {
    let read = || -> Result<T> {
        ensure!(file_exists(path)?, "Файл не найден");
        Ok(serde_json::from_slice(&atlas::read_limited(
            path, limit,
        )?)?)
    };
    read().with_context(|| {
        format!("Не удалось прочитать {}", path.display())
    })
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = File::create_new(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}
