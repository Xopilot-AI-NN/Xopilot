// Описание: Атомарная запись документов Workbench на Windows с проверкой ревизии.
use super::super::{Document, shared::editable_text};
use super::read::read_document;
use super::tree::{valid_path, wide_null};
use crate::services::{
    project_inspection::MAX_FILE,
    project_snapshot::{ProjectRoot, fstat, same_version},
};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
};
use windows::{
    Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        MoveFileExW,
    },
    core::PCWSTR,
};

pub fn save(
    root: &Path,
    path: &str,
    draft: &str,
    expected: &str,
) -> Result<String> {
    ensure!(
        valid_path(path),
        "Некорректный путь Workbench"
    );
    ensure!(
        draft.len() as u64 <= MAX_FILE
            && editable_text(draft),
        "Черновик не является поддерживаемым текстом до 1 МиБ"
    );
    let project = ProjectRoot::new(root)?;
    let (parent, _) =
        path.rsplit_once('/').unwrap_or((".", path));
    let _dir = project.resolve(parent, true)?;
    let (document, target, initial) =
        read_document(&project, path)?;
    let Document::Text { revision, text, .. } = document
    else {
        anyhow::bail!(
            "Файл недоступен для текстового редактирования"
        );
    };
    ensure!(
        revision == expected,
        "Файл изменён извне. Откройте его заново перед сохранением"
    );
    project.verify_root(root)?;
    if text == draft {
        return Ok(revision);
    }

    let original = project.open_pinned(&target, true)?;
    fs2::FileExt::try_lock_exclusive(&original).context(
        "Не удалось заблокировать файл для записи",
    )?;
    ensure!(
        same_version(
            &initial,
            &fstat(&project.resolve(path, false)?)?
        ),
        "Файл изменился перед записью"
    );

    let parent_dir = project.path_for(parent);
    let tmp_path = parent_dir.join(format!(
        ".xopilot-save-{}.tmp",
        uuid::Uuid::new_v4()
    ));
    let mut tmp = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)
        .context("Не удалось создать временный файл")?;
    let write_res = (|| -> Result<()> {
        tmp.write_all(draft.as_bytes())?;
        tmp.sync_all()?;
        Ok(())
    })();
    drop(tmp);
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    ensure!(
        same_version(
            &initial,
            &fstat(&project.resolve(path, false)?)?
        ),
        "Файл изменился во время подготовки сохранения"
    );
    project.verify_root(root)?;
    drop(original);
    drop(target);

    let dest = project.path_for(path);
    let src_w = wide_null(&tmp_path);
    let dst_w = wide_null(&dest);
    let replace_res = unsafe {
        MoveFileExW(
            PCWSTR(src_w.as_ptr()),
            PCWSTR(dst_w.as_ptr()),
            MOVEFILE_REPLACE_EXISTING
                | MOVEFILE_WRITE_THROUGH,
        )
    };
    if let Err(err) = replace_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err)
            .context("Не удалось заменить файл");
    }

    let (saved, _, _) = read_document(&project, path)?;
    let Document::Text {
        text: saved_text,
        revision: new_revision,
        ..
    } = saved
    else {
        anyhow::bail!(
            "Не удалось подтвердить сохранённую версию файла"
        );
    };
    ensure!(
        saved_text == draft,
        "Не удалось подтвердить сохранённую версию файла"
    );
    project.verify_root(root)?;
    Ok(new_revision)
}
