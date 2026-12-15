// Описание: Обход дерева проекта на Windows, проверка путей, изменения и предпросмотр HTML.
use super::super::shared::{
    MAX_DEPTH, MAX_ENTRIES, MAX_FILES, MAX_PATH,
};
use crate::services::{
    project_inspection::MAX_FILE,
    project_snapshot::{
        ProjectRoot, fstat, is_single_regular, same_inode,
        validate_path,
    },
};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, OpenOptions},
    os::windows::ffi::OsStrExt,
    path::Path,
};
use windows::{
    Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_DIRECTORY, MOVE_FILE_FLAGS,
        MoveFileExW,
    },
    core::PCWSTR,
};

pub(in crate::services) fn valid_path(path: &str) -> bool {
    path.len() <= MAX_PATH
        && !path.contains(':')
        && validate_path(path).is_ok()
}

pub fn list(root: &Path) -> Result<Vec<String>> {
    scan(root, false)
}

pub(crate) fn list_tree(
    root: &Path,
) -> Result<Vec<String>> {
    scan(root, true)
}

fn scan(root: &Path, folders: bool) -> Result<Vec<String>> {
    let project = ProjectRoot::new(root)?;
    let mut files = Vec::new();
    let mut remaining = MAX_ENTRIES;
    walk(
        &project,
        "",
        0,
        &mut remaining,
        &mut files,
        folders,
    )?;
    project.verify_root(root)?;
    files.sort_unstable();
    Ok(files)
}

fn walk(
    project: &ProjectRoot,
    parent: &str,
    depth: usize,
    remaining: &mut usize,
    files: &mut Vec<String>,
    folders: bool,
) -> Result<()> {
    let dir_path = project.path_for(parent);
    let Ok(entries) = fs::read_dir(&dir_path) else {
        return Ok(());
    };
    for entry in entries {
        if *remaining == 0 || files.len() >= MAX_FILES {
            break;
        }
        *remaining -= 1;
        let Ok(entry) = entry else { continue };
        let Ok(name) = entry.file_name().into_string()
        else {
            continue;
        };
        let path = if parent.is_empty() {
            name.clone()
        } else {
            format!("{parent}/{name}")
        };
        if !valid_path(&path) {
            continue;
        }
        let Ok(child) = project.resolve(&path, false)
        else {
            continue;
        };
        let Ok(stat) = fstat(&child) else { continue };
        if is_single_regular(&stat) {
            files.push(path);
        } else if depth < MAX_DEPTH
            && (stat.attributes
                & FILE_ATTRIBUTE_DIRECTORY.0)
                != 0
            && !matches!(
                name.as_str(),
                "target"
                    | "node_modules"
                    | "build"
                    | "venv"
                    | "__pycache__"
            )
        {
            if folders {
                files.push(format!("{path}/"));
            }
            walk(
                project,
                &path,
                depth + 1,
                remaining,
                files,
                folders,
            )?;
        }
    }
    Ok(())
}

pub(crate) enum FileChange {
    CreateFile,
    CreateFolder,
    Rename(String),
    Delete,
}

pub(crate) fn change(
    root: &Path,
    path: &str,
    change: FileChange,
) -> Result<()> {
    ensure!(valid_path(path), "Некорректный путь проекта");
    let project = ProjectRoot::new(root)?;
    let (parent, name) =
        path.rsplit_once('/').unwrap_or((".", path));
    let directory = project.resolve(parent, true)?;
    let is_folder = match &change {
        FileChange::Rename(_) | FileChange::Delete => {
            let stat =
                fstat(&project.resolve(path, false)?)?;
            let folder = (stat.attributes
                & FILE_ATTRIBUTE_DIRECTORY.0)
                != 0;
            ensure!(
                folder || is_single_regular(&stat),
                "Нужен обычный файл или папка без ссылок"
            );
            folder
        }
        _ => false,
    };
    let current = project.resolve(parent, true)?;
    ensure!(
        same_inode(&fstat(&directory)?, &fstat(&current)?),
        "Родительская папка изменилась"
    );
    project.verify_root(root)?;
    let target = project.path_for(path);
    match change {
        FileChange::CreateFile => {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)
                .context("Не удалось создать файл")?;
        }
        FileChange::CreateFolder => {
            fs::create_dir(&target)
                .context("Не удалось создать папку")?;
        }
        FileChange::Rename(new) => {
            ensure!(
                !new.contains('/') && valid_path(&new),
                "Введите новое имя без пути"
            );
            let new_rel = if parent == "." {
                new
            } else {
                format!("{parent}/{new}")
            };
            let dest = project.path_for(&new_rel);
            let src_w = wide_null(&target);
            let dst_w = wide_null(&dest);
            unsafe {
                MoveFileExW(
                    PCWSTR(src_w.as_ptr()),
                    PCWSTR(dst_w.as_ptr()),
                    MOVE_FILE_FLAGS(0),
                )
            }
            .context(
                "Не удалось переименовать запись проекта",
            )?;
        }
        FileChange::Delete => {
            if is_folder {
                fs::remove_dir(&target)
                    .context("Не удалось удалить папку")?;
            } else {
                fs::remove_file(&target)
                    .context("Не удалось удалить файл")?;
            }
        }
    }
    let _ = name;
    Ok(())
}

pub(super) fn wide_null(path: &Path) -> Vec<u16> {
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub(crate) fn preview_html(
    root: &Path,
    path: &str,
) -> Result<String> {
    let ext = Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    ensure!(
        valid_path(path)
            && (ext.eq_ignore_ascii_case("html")
                || ext.eq_ignore_ascii_case("htm")),
        "Выберите HTML-файл проекта"
    );
    let project = ProjectRoot::new(root)?;
    let (target, version) = project.regular_file(path)?;
    let bytes = project.read_bytes(
        path,
        &target,
        &version,
        MAX_FILE as usize,
    )?;
    project.verify_root(root)?;
    let html = String::from_utf8(bytes)
        .context("HTML должен быть в UTF-8")?;
    Ok(ammonia::Builder::default()
        .rm_clean_content_tags(["style"])
        .add_tags(["style"])
        .add_generic_attributes(["style"])
        .clean(&html)
        .to_string())
}
