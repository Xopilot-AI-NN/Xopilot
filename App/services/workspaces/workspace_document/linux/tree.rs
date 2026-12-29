// Описание: Обход дерева проекта, проверка путей, отслеживание изменений и предпросмотр HTML.
use crate::services::{
    project_inspection::MAX_FILE,
    project_snapshot::{
        ProjectRoot, fstat, is_single_regular, same_inode,
        validate_path,
    },
};
use anyhow::{Context, Result, ensure};
use std::{
    ffi::{CStr, CString},
    fs::File,
    io,
    os::fd::{AsRawFd, FromRawFd, IntoRawFd},
    path::Path,
    ptr::NonNull,
};

use super::super::shared::{
    MAX_DEPTH, MAX_ENTRIES, MAX_FILES, MAX_PATH,
};

pub(in crate::services) fn valid_path(path: &str) -> bool {
    path.len() <= MAX_PATH
        && !path.contains(':')
        && validate_path(path).is_ok()
}

/// Список ограничен по глубине и числу просмотренных записей, включая отсеянные.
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
    let dir = project.resolve(".", libc::O_DIRECTORY)?;
    let mut files = Vec::new();
    let mut remaining = MAX_ENTRIES;
    walk(
        &project,
        &dir,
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
    dir: &File,
    parent: &str,
    depth: usize,
    remaining: &mut usize,
    files: &mut Vec<String>,
    folders: bool,
) -> Result<()> {
    let pinned =
        match project.open_pinned(dir, libc::O_DIRECTORY) {
            Ok(file) => file,
            Err(err)
                if depth > 0
                    && err.kind()
                        == io::ErrorKind::PermissionDenied =>
            {
                return Ok(());
            }
            Err(err) => return Err(err.into()),
        };
    let mut entries = match Directory::new(pinned) {
        Ok(entries) => entries,
        Err(err)
            if depth > 0
                && err.kind()
                    == io::ErrorKind::PermissionDenied =>
        {
            return Ok(());
        }
        Err(err) => return Err(err.into()),
    };
    while *remaining > 0 && files.len() < MAX_FILES {
        let name = match entries.next_name() {
            Ok(Some(name)) => name,
            Ok(None) => break,
            Err(err)
                if depth > 0
                    && err.kind()
                        == io::ErrorKind::PermissionDenied =>
            {
                return Ok(());
            }
            Err(err) => return Err(err.into()),
        };
        *remaining -= 1;
        let Ok(name) = name.to_str() else { continue };
        let path = if parent.is_empty() {
            name.to_owned()
        } else {
            format!("{parent}/{name}")
        };
        if !valid_path(&path) {
            continue;
        }
        // readdir даёт только имя; тип и границы проверяем от закреплённого корня.
        let Ok(child) = project.resolve(&path, 0) else {
            continue;
        };
        let Ok(stat) = fstat(&child) else { continue };
        if is_single_regular(&stat) {
            files.push(path);
        } else if depth < MAX_DEPTH
            && stat.st_mode & libc::S_IFMT == libc::S_IFDIR
            && !matches!(
                name,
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
                &child,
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

/// Mutate a single directory entry; renames never replace files and removal isn't recursive.
pub(crate) fn change(
    root: &Path,
    path: &str,
    change: FileChange,
) -> Result<()> {
    ensure!(valid_path(path), "Некорректный путь проекта");
    let project = ProjectRoot::new(root)?;
    let (parent, name) =
        path.rsplit_once('/').unwrap_or((".", path));
    let directory =
        project.resolve(parent, libc::O_DIRECTORY)?;
    let fd = directory.as_raw_fd();
    let name = CString::new(name)?;
    let is_folder = match &change {
        FileChange::Rename(_) | FileChange::Delete => {
            let stat = fstat(&project.resolve(path, 0)?)?;
            let folder = stat.st_mode & libc::S_IFMT
                == libc::S_IFDIR;
            ensure!(
                folder || is_single_regular(&stat),
                "Нужен обычный файл или папка без ссылок"
            );
            folder
        }
        _ => false,
    };
    let current =
        project.resolve(parent, libc::O_DIRECTORY)?;
    ensure!(
        same_inode(&fstat(&directory)?, &fstat(&current)?),
        "Родительская папка изменилась"
    );
    project.verify_root(root)?;
    let result = match change {
        FileChange::CreateFile => {
            // SAFETY: fd and C string are valid; no symlinks are followed or files replaced.
            let raw = unsafe {
                libc::openat(
                    fd,
                    name.as_ptr(),
                    libc::O_WRONLY
                        | libc::O_CREAT
                        | libc::O_EXCL
                        | libc::O_NOFOLLOW
                        | libc::O_CLOEXEC,
                    0o644,
                )
            };
            if raw < 0 {
                return Err(io::Error::last_os_error())
                    .context("Не удалось создать файл");
            }
            drop(unsafe { File::from_raw_fd(raw) });
            0
        }
        FileChange::CreateFolder => unsafe {
            libc::mkdirat(fd, name.as_ptr(), 0o755)
        },
        FileChange::Rename(new) => {
            ensure!(
                !new.contains('/') && valid_path(&new),
                "Введите новое имя без пути"
            );
            let new = CString::new(new)?;
            unsafe {
                libc::renameat2(
                    fd,
                    name.as_ptr(),
                    fd,
                    new.as_ptr(),
                    libc::RENAME_NOREPLACE,
                )
            }
        }
        FileChange::Delete => unsafe {
            libc::unlinkat(
                fd,
                name.as_ptr(),
                if is_folder {
                    libc::AT_REMOVEDIR
                } else {
                    0
                },
            )
        },
    };
    if result != 0 {
        return Err(io::Error::last_os_error())
            .context("Не удалось изменить запись проекта");
    }
    Ok(())
}

pub(super) struct Directory(NonNull<libc::DIR>);

impl Directory {
    fn new(file: File) -> io::Result<Self> {
        // SAFETY: fd жив; при успехе владение переходит к DIR.
        let dir =
            unsafe { libc::fdopendir(file.as_raw_fd()) };
        let dir = NonNull::new(dir)
            .ok_or_else(io::Error::last_os_error)?;
        let _ = file.into_raw_fd();
        Ok(Self(dir))
    }

    fn next_name(&mut self) -> io::Result<Option<&CStr>> {
        // SAFETY: DIR жив, errno относится к этому потоку; имя живо до следующего readdir.
        unsafe {
            let errno = libc::__errno_location();
            *errno = 0;
            let entry = libc::readdir(self.0.as_ptr());
            if entry.is_null() {
                return if *errno == 0 {
                    Ok(None)
                } else {
                    Err(io::Error::from_raw_os_error(
                        *errno,
                    ))
                };
            }
            Ok(Some(CStr::from_ptr(
                (*entry).d_name.as_ptr(),
            )))
        }
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        // SAFETY: DIR и его fd принадлежат только этому объекту.
        unsafe { libc::closedir(self.0.as_ptr()) };
    }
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
    // Static preview never executes project scripts, forms, redirects, or embeds.
    Ok(ammonia::Builder::default()
        .rm_clean_content_tags(["style"])
        .add_tags(["style"])
        .add_generic_attributes(["style"])
        .clean(&html)
        .to_string())
}
