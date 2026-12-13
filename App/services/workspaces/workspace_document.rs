//! Файлы Workbench. Текст — исходник, а не HTML для вставки в WebView.
use anyhow::Result;
use std::path::Path;

#[derive(Debug, PartialEq, Eq)]
pub enum Document {
    Text {
        text: String,
        revision: String,
        markdown: bool,
    },
    Metadata {
        bytes: u64,
    },
}

#[cfg(not(target_os = "linux"))]
pub fn list(_root: &Path) -> Result<Vec<String>> {
    anyhow::bail!(
        "Безопасный доступ к файлам Workbench доступен только на Linux"
    )
}

#[cfg(not(target_os = "linux"))]
pub fn open(_root: &Path, _path: &str) -> Result<Document> {
    anyhow::bail!(
        "Безопасный доступ к файлам Workbench доступен только на Linux"
    )
}

#[cfg(not(target_os = "linux"))]
pub fn save(
    _root: &Path,
    _path: &str,
    _draft: &str,
    _expected: &str,
) -> Result<String> {
    anyhow::bail!(
        "Безопасный доступ к файлам Workbench доступен только на Linux"
    )
}

#[cfg(target_os = "linux")]
pub(super) use linux::valid_path;
#[cfg(target_os = "linux")]
pub(crate) use linux::{
    FileChange, change, list_tree, preview_html,
};
#[cfg(target_os = "linux")]
pub use linux::{list, open, save};

#[cfg(target_os = "linux")]
mod linux {
    use super::{Document, Path, Result};
    use crate::services::{
        project_inspection::MAX_FILE,
        project_snapshot::{
            ProjectRoot, fstat, is_single_regular,
            same_inode, same_version, validate_path,
        },
        project_tools::fingerprint,
    };
    use anyhow::{Context, ensure};
    use sha2::{Digest, Sha256};
    use std::{
        ffi::{CStr, CString},
        fs::{self, File, Permissions},
        io::{self, Write},
        mem::MaybeUninit,
        os::{
            fd::{AsRawFd, FromRawFd, IntoRawFd},
            unix::fs::{FileExt, PermissionsExt},
        },
        ptr::NonNull,
    };

    const MAX_PATH: usize = 1024;
    const MAX_DEPTH: usize = 16;
    const MAX_FILES: usize = 10_000;
    const MAX_ENTRIES: usize = 50_000;

    pub(in crate::services) fn valid_path(
        path: &str,
    ) -> bool {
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

    fn scan(
        root: &Path,
        folders: bool,
    ) -> Result<Vec<String>> {
        let project = ProjectRoot::new(root)?;
        let dir =
            project.resolve(".", libc::O_DIRECTORY)?;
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
        let mut entries = Directory::new(
            project.open_pinned(dir, libc::O_DIRECTORY)?,
        )?;
        while *remaining > 0 && files.len() < MAX_FILES {
            let Some(name) = entries.next_name()? else {
                break;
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
            let Ok(child) = project.resolve(&path, 0)
            else {
                continue;
            };
            let Ok(stat) = fstat(&child) else { continue };
            if is_single_regular(&stat) {
                files.push(path);
            } else if depth < MAX_DEPTH
                && stat.st_mode & libc::S_IFMT
                    == libc::S_IFDIR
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
        ensure!(
            valid_path(path),
            "Некорректный путь проекта"
        );
        let project = ProjectRoot::new(root)?;
        let (parent, name) =
            path.rsplit_once('/').unwrap_or((".", path));
        let directory =
            project.resolve(parent, libc::O_DIRECTORY)?;
        let fd = directory.as_raw_fd();
        let name = CString::new(name)?;
        let is_folder = match &change {
            FileChange::Rename(_) | FileChange::Delete => {
                let stat =
                    fstat(&project.resolve(path, 0)?)?;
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
            same_inode(
                &fstat(&directory)?,
                &fstat(&current)?
            ),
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
                        .context(
                            "Не удалось создать файл",
                        );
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
                .context(
                    "Не удалось изменить запись проекта",
                );
        }
        Ok(())
    }

    struct Directory(NonNull<libc::DIR>);

    impl Directory {
        fn new(file: File) -> io::Result<Self> {
            // SAFETY: fd жив; при успехе владение переходит к DIR.
            let dir = unsafe {
                libc::fdopendir(file.as_raw_fd())
            };
            let dir = NonNull::new(dir)
                .ok_or_else(io::Error::last_os_error)?;
            let _ = file.into_raw_fd();
            Ok(Self(dir))
        }

        fn next_name(
            &mut self,
        ) -> io::Result<Option<&CStr>> {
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
        let (target, version) =
            project.regular_file(path)?;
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

    pub fn open(
        root: &Path,
        path: &str,
    ) -> Result<Document> {
        ensure!(
            valid_path(path),
            "Некорректный путь Workbench"
        );
        let project = ProjectRoot::new(root)?;
        let (document, _, _) =
            read_document(&project, path)?;
        project.verify_root(root)?;
        Ok(document)
    }

    fn read_document(
        project: &ProjectRoot,
        path: &str,
    ) -> Result<(Document, File, libc::stat)> {
        let (target, stat) = project.regular_file(path)?;
        let size = u64::try_from(stat.st_size)?;
        let mut document =
            Document::Metadata { bytes: size };
        if let Some(markdown) = text_kind(path)
            && size <= MAX_FILE
            && stat.st_mode
                & (0o111 | libc::S_ISUID | libc::S_ISGID)
                == 0
        {
            let bytes = project.read_bytes(
                path,
                &target,
                &stat,
                MAX_FILE as usize,
            )?;
            if let Ok(text) = String::from_utf8(bytes)
                && editable_text(&text)
            {
                document = Document::Text {
                    revision: revision(&text, &stat),
                    text,
                    markdown,
                };
            }
        }
        if matches!(document, Document::Metadata { .. }) {
            ensure!(
                same_version(
                    &stat,
                    &fstat(&project.resolve(path, 0)?)?
                ),
                "Файл изменился при открытии"
            );
        }
        Ok((document, target, stat))
    }

    /// `Some(true)` — Markdown; остальные разрешённые форматы только как исходный текст.
    fn text_kind(path: &str) -> Option<bool> {
        let name =
            path.rsplit('/').next()?.to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "makefile"
                | "gnumakefile"
                | "dockerfile"
                | "license"
                | "copying"
                | "readme"
                | "changelog"
                | ".gitignore"
                | ".env.example"
                | "cargo.lock"
        ) {
            return Some(false);
        }
        match name.rsplit_once('.')?.1 {
            "md" | "markdown" | "mdown" => Some(true),
            "txt" | "text" | "log" | "rst" | "adoc"
            | "csv" | "tsv" | "rs" | "c" | "h" | "cc"
            | "cpp" | "hpp" | "cs" | "java" | "kt"
            | "swift" | "go" | "py" | "rb" | "lua"
            | "sh" | "bash" | "zsh" | "fish" | "ps1"
            | "js" | "mjs" | "cjs" | "jsx" | "ts"
            | "tsx" | "css" | "scss" | "toml" | "yaml"
            | "yml" | "json" | "jsonc" | "ini" | "cfg"
            | "conf" | "properties" | "sql" | "diff"
            | "patch" => Some(false),
            _ => None,
        }
    }

    fn editable_text(text: &str) -> bool {
        if text.chars().any(|c| {
            c.is_control()
                && !matches!(c, '\t' | '\r' | '\n')
        }) {
            return false;
        }
        let mut prefix =
            text.trim_start_matches(|c: char| {
                c == '\u{feff}' || c.is_whitespace()
            });
        if (prefix.starts_with("#!")
            && !prefix.starts_with("#!["))
            || [
                "%PDF-", "%!PS", "{\\rtf", "GIF87a",
                "GIF89a",
            ]
            .iter()
            .any(|magic| prefix.starts_with(magic))
        {
            return false;
        }
        // Проверяем также распространённые сигнатуры документов с неверным расширением.
        while let Some(comment) =
            prefix.strip_prefix("<!--")
        {
            let Some((_, rest)) = comment.split_once("-->")
            else {
                break;
            };
            prefix = rest.trim_start();
        }
        let head = prefix[..prefix.floor_char_boundary(16)]
            .to_ascii_lowercase();
        ![
            "<!doctype",
            "<?xml",
            "<html",
            "<head",
            "<body",
            "<script",
            "<iframe",
            "<svg",
            "<object",
            "<embed",
        ]
        .iter()
        .any(|magic| head.starts_with(magic))
    }

    fn revision(text: &str, stat: &libc::stat) -> String {
        let mut hash = Sha256::new();
        hash.update(fingerprint(text));
        hash.update(stat.st_dev.to_le_bytes());
        hash.update(stat.st_ino.to_le_bytes());
        hash.update(stat.st_mode.to_le_bytes());
        hash.update(stat.st_mtime.to_le_bytes());
        hash.update(stat.st_mtime_nsec.to_le_bytes());
        hash.update(stat.st_ctime.to_le_bytes());
        hash.update(stat.st_ctime_nsec.to_le_bytes());
        hex::encode(hash.finalize())
    }

    /// Обмен сохраняет вытесненную запись для проверки, но это не CAS:
    /// черновик становится виден до результата проверки. Блокировка
    /// координирует только писателей W1, а не внешние открытые fd.
    pub fn save(
        root: &Path,
        path: &str,
        draft: &str,
        expected: &str,
    ) -> Result<String> {
        save_with_before_exchange(
            root,
            path,
            draft,
            expected,
            || {},
        )
    }

    fn save_with_before_exchange(
        root: &Path,
        path: &str,
        draft: &str,
        expected: &str,
        before_exchange: impl FnOnce(),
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
        let (parent, name) = parent_and_name(path);
        let name = CString::new(name)?;
        let dir = project.open_pinned(
            &project.resolve(parent, libc::O_DIRECTORY)?,
            libc::O_DIRECTORY,
        )?;
        let (document, target, initial) =
            read_document(&project, path)?;
        let Document::Text { revision, text, .. } =
            document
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
        ensure!(
            same_version(
                &initial,
                &entry_stat(&dir, &name)?
            ),
            "Файл изменился перед записью"
        );
        // Права на запись в каталог не заменяют проверку прав на сам исходник.
        let original =
            project.open_pinned(&target, libc::O_WRONLY)?;
        fs2::FileExt::try_lock_exclusive(&original)
            .context(
                "Не удалось заблокировать файл для записи",
            )?;
        ensure_no_xattrs(&original)?;
        let mut staged =
            StagedFile::new(&project, parent, &dir)?;
        let sealed =
            staged.seal(&initial, draft.as_bytes())?;
        check_before_exchange(
            root, &project, path, &staged, &sealed,
            &initial, expected,
        )?;
        before_exchange();
        staged.exchange(&name)?;

        let result = (|| {
            // Синхронизируем оба каталога даже при конфликте.
            let recovery_sync = staged.recovery.sync_all();
            let parent_sync = dir.sync_all();
            recovery_sync.and(parent_sync).context(
                "Не удалось синхронизировать каталоги после обмена",
            )?;
            let displaced = staged.check_displaced(
                &project,
                &target,
                &initial,
                text.as_bytes(),
            )?;
            let (saved, _, stat) =
                read_document(&project, path)?;
            let unconfirmed = "Не удалось подтвердить сохранённую версию файла";
            let Document::Text { text, revision, .. } =
                saved
            else {
                anyhow::bail!("{unconfirmed}");
            };
            project.verify_root(root)?;
            ensure_no_xattrs(&staged.file)?;
            ensure!(
                same_after_exchange(&sealed, &stat)
                    && same_version(
                        &stat,
                        &entry_stat(&dir, &name)?
                    )
                    && same_version(
                        &stat,
                        &fstat(&staged.file)?
                    )
                    && staged.recovery_is_named()
                    && text == draft,
                "{unconfirmed}"
            );
            staged.remove_verified_displaced(&displaced)?;
            Ok(revision)
        })();
        result.with_context(|| {
            let recovery = staged.recovery_path(&root.join(parent));
            format!(
                "Обмен выполнен, сохранение не подтверждено. Вытесненная запись не удалялась: {recovery:?}. Автоматического отката не было; проверьте текущий файл"
            )
        })
    }

    fn parent_and_name(path: &str) -> (&str, &str) {
        path.rsplit_once('/').unwrap_or((".", path))
    }

    fn check_before_exchange(
        root: &Path,
        project: &ProjectRoot,
        path: &str,
        staged: &StagedFile<'_>,
        sealed: &libc::stat,
        initial: &libc::stat,
        expected: &str,
    ) -> Result<()> {
        let (parent, name) = parent_and_name(path);
        let name = CString::new(name)?;
        let (latest, _, stat) =
            read_document(project, path)?;
        project.verify_root(root)?;
        ensure!(
            same_inode(
                &fstat(staged.dir)?,
                &fstat(
                    &project.resolve(
                        parent,
                        libc::O_DIRECTORY
                    )?
                )?
            ),
            "Родительский каталог изменился во время сохранения"
        );
        ensure!(
            staged.recovery_is_named()
                && same_version(
                    sealed,
                    &entry_stat(
                        &staged.recovery,
                        RECOVERY_ENTRY
                    )?
                ),
            "Временный файл изменился перед публикацией"
        );
        ensure!(
            matches!(latest, Document::Text { revision, .. } if revision == expected)
                && same_version(initial, &stat)
                && same_version(
                    initial,
                    &entry_stat(staged.dir, &name)?
                ),
            "Файл изменился во время сохранения"
        );
        Ok(())
    }

    fn same_after_exchange(
        before: &libc::stat,
        after: &libc::stat,
    ) -> bool {
        // rename меняет ctime. Проверяем остальные поля и отдельно — байты
        // и xattrs; изменение только ctime этим способом не отличить.
        let mut before = *before;
        before.st_ctime = after.st_ctime;
        before.st_ctime_nsec = after.st_ctime_nsec;
        same_version(&before, after)
            && before.st_uid == after.st_uid
            && before.st_gid == after.st_gid
    }

    fn entry_stat(
        dir: &File,
        name: &CStr,
    ) -> io::Result<libc::stat> {
        let mut stat = MaybeUninit::uninit();
        // SAFETY: fd жив, имя NUL-terminated, stat — буфер результата. Конечную ссылку не раскрываем.
        if unsafe {
            libc::fstatat(
                dir.as_raw_fd(),
                name.as_ptr(),
                stat.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: успешный fstatat заполнил stat.
        Ok(unsafe { stat.assume_init() })
    }

    fn ensure_no_xattrs(file: &File) -> Result<()> {
        // SAFETY: fd жив, нулевой размер запрашивает только размер списка атрибутов.
        let len = unsafe {
            libc::flistxattr(
                file.as_raw_fd(),
                std::ptr::null_mut(),
                0,
            )
        };
        if len < 0 {
            return Err(io::Error::last_os_error())
                .context("Не удалось проверить расширенные атрибуты файла");
        }
        // ACL и метки безопасности не должны исчезать при замене inode.
        ensure!(
            len == 0,
            "Безопасная замена файла с расширенными атрибутами не поддерживается"
        );
        Ok(())
    }

    const RECOVERY_ENTRY: &CStr = c"displaced";

    struct StagedFile<'a> {
        dir: &'a File,
        name: CString,
        recovery: File,
        file: File,
        exchanged: bool,
    }

    impl<'a> StagedFile<'a> {
        fn new(
            project: &ProjectRoot,
            parent: &str,
            dir: &'a File,
        ) -> Result<Self> {
            let basename = format!(
                ".xopilot-{}.recovery",
                uuid::Uuid::new_v4()
            );
            let name = CString::new(basename.as_str())?;
            // Закрепляем приватный подкаталог: право записи в родителя
            // само по себе не даёт подменить запись внутри recovery.
            // SAFETY: fd жив, имя — один NUL-terminated компонент.
            if unsafe {
                libc::mkdirat(
                    dir.as_raw_fd(),
                    name.as_ptr(),
                    0o700,
                )
            } != 0
            {
                return Err(io::Error::last_os_error()).context("Не удалось создать каталог восстановления");
            }
            let pinned = project.resolve(
                &format!("{parent}/{basename}"),
                libc::O_DIRECTORY,
            )?;
            let recovery = project
                .open_pinned(&pinned, libc::O_DIRECTORY)?;
            let stat = fstat(&recovery)?;
            // SAFETY: geteuid не принимает аргументов.
            let uid = unsafe { libc::geteuid() };
            ensure!(
                same_inode(&stat, &entry_stat(dir, &name)?)
                    && stat.st_mode & 0o777 == 0o700
                    && stat.st_uid == uid,
                "Не удалось закрепить приватный каталог восстановления"
            );
            // SAFETY: fd жив; O_EXCL исключает открытие существующей записи.
            let raw = unsafe {
                libc::openat(
                    recovery.as_raw_fd(),
                    RECOVERY_ENTRY.as_ptr(),
                    libc::O_CREAT
                        | libc::O_EXCL
                        | libc::O_NOFOLLOW
                        | libc::O_CLOEXEC
                        | libc::O_RDWR,
                    0o600 as libc::mode_t,
                )
            };
            if raw < 0 {
                return Err(io::Error::last_os_error())
                    .context(
                        "Не удалось создать временный файл",
                    );
            }
            // SAFETY: успешный openat передаёт новый fd во владение File.
            let file = unsafe { File::from_raw_fd(raw) };
            Ok(Self {
                dir,
                name,
                recovery,
                file,
                exchanged: false,
            })
        }

        fn seal(
            &mut self,
            original: &libc::stat,
            draft: &[u8],
        ) -> Result<libc::stat> {
            // Не расширяем маску возможного ACL, унаследованного от каталога.
            ensure_no_xattrs(&self.file)?;
            self.file.write_all(draft)?;
            let stat = fstat(&self.file)?;
            if stat.st_uid != original.st_uid
                || stat.st_gid != original.st_gid
            {
                // SAFETY: fd временного файла жив, uid и gid получены из проверенного исходника.
                if unsafe {
                    libc::fchown(
                        self.file.as_raw_fd(),
                        original.st_uid,
                        original.st_gid,
                    )
                } != 0
                {
                    return Err(io::Error::last_os_error()).context("Не удалось сохранить владельца и группу файла");
                }
            }
            self.file.set_permissions(
                Permissions::from_mode(
                    original.st_mode & 0o7777,
                ),
            )?;
            self.file.sync_all()?;
            let sealed = fstat(&self.file)?;
            ensure_no_xattrs(&self.file)?;
            ensure!(
                is_single_regular(&sealed)
                    && sealed.st_size
                        == draft.len() as libc::off_t
                    && sealed.st_mode == original.st_mode
                    && sealed.st_uid == original.st_uid
                    && sealed.st_gid == original.st_gid,
                "Не удалось подтвердить права и размер временного файла"
            );
            let mut bytes = vec![0; draft.len()];
            self.file.read_exact_at(&mut bytes, 0)?;
            ensure!(
                bytes == draft
                    && same_version(
                        &sealed,
                        &fstat(&self.file)?
                    ),
                "Временный файл изменился при записи"
            );
            Ok(sealed)
        }

        fn exchange(&mut self, name: &CStr) -> Result<()> {
            // SAFETY: оба fd живы; имена — одиночные NUL-terminated компоненты.
            if unsafe {
                libc::syscall(
                    libc::SYS_renameat2,
                    self.recovery.as_raw_fd(),
                    RECOVERY_ENTRY.as_ptr(),
                    self.dir.as_raw_fd(),
                    name.as_ptr(),
                    libc::RENAME_EXCHANGE,
                )
            } != 0
            {
                return Err(io::Error::last_os_error()).context("Не удалось обменять файлы (требуется поддержка RENAME_EXCHANGE)");
            }
            self.exchanged = true;
            Ok(())
        }

        fn check_displaced(
            &self,
            project: &ProjectRoot,
            target: &File,
            initial: &libc::stat,
            text: &[u8],
        ) -> Result<libc::stat> {
            let displaced =
                entry_stat(&self.recovery, RECOVERY_ENTRY)?;
            let conflict =
                "Вытесненная версия отличается от исходной";
            ensure!(
                same_after_exchange(initial, &displaced),
                "{conflict}"
            );
            // Открываем уже проверенный исходный inode, не новую запись по имени.
            let old = project.open_pinned(
                target,
                libc::O_RDONLY | libc::O_NOATIME,
            )?;
            ensure!(
                same_version(&displaced, &fstat(&old)?),
                "{conflict}"
            );
            let mut bytes = vec![0; text.len()];
            old.read_exact_at(&mut bytes, 0)?;
            ensure_no_xattrs(&old)?;
            ensure!(
                bytes == text
                    && same_version(
                        &displaced,
                        &fstat(&old)?
                    ),
                "{conflict}"
            );
            Ok(displaced)
        }

        fn recovery_is_named(&self) -> bool {
            fstat(&self.recovery).is_ok_and(|own| {
                entry_stat(self.dir, &self.name).is_ok_and(
                    |named| same_inode(&own, &named),
                )
            })
        }

        fn recovery_path(
            &self,
            parent: &Path,
        ) -> std::path::PathBuf {
            // Только для сообщения: закреплённый каталог могли переименовать.
            fs::read_link(format!(
                "/proc/self/fd/{}",
                self.recovery.as_raw_fd()
            ))
            .unwrap_or_else(|_| {
                parent.join(
                    self.name.to_string_lossy().as_ref(),
                )
            })
            .join(RECOVERY_ENTRY.to_string_lossy().as_ref())
        }

        fn remove_verified_displaced(
            &self,
            displaced: &libc::stat,
        ) -> Result<()> {
            // В приватном каталоге повторно проверяем запись прямо перед unlink.
            // Это не ограждает от процессов с тем же uid или открытым fd исходника.
            ensure!(
                same_version(
                    displaced,
                    &entry_stat(
                        &self.recovery,
                        RECOVERY_ENTRY
                    )?
                ),
                "Вытесненная версия изменилась после проверки"
            );
            self.unlink_recovery_entry().context("Не удалось удалить проверенную исходную версию")?;
            self.remove_empty_recovery();
            Ok(())
        }

        fn unlink_recovery_entry(&self) -> io::Result<()> {
            // SAFETY: fd жив; unlinkat не раскрывает конечную ссылку.
            if unsafe {
                libc::unlinkat(
                    self.recovery.as_raw_fd(),
                    RECOVERY_ENTRY.as_ptr(),
                    0,
                )
            } != 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }

        fn remove_empty_recovery(&self) {
            if self.recovery_is_named() {
                // SAFETY: fd жив; AT_REMOVEDIR удаляет только пустой каталог.
                unsafe {
                    libc::unlinkat(
                        self.dir.as_raw_fd(),
                        self.name.as_ptr(),
                        libc::AT_REMOVEDIR,
                    )
                };
            }
        }
    }

    impl Drop for StagedFile<'_> {
        fn drop(&mut self) {
            // После обмена здесь никогда не трогаем вытесненную запись.
            if !self.exchanged
                && fstat(&self.file).is_ok_and(|own| {
                    entry_stat(
                        &self.recovery,
                        RECOVERY_ENTRY,
                    )
                    .is_ok_and(
                        |named| same_inode(&own, &named),
                    )
                })
                && self.unlink_recovery_entry().is_ok()
            {
                self.remove_empty_recovery();
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{
            fs,
            io::Read,
            os::unix::{
                fs::{MetadataExt, symlink},
                net::UnixListener,
            },
        };

        fn text_revision(
            root: &Path,
            path: &str,
        ) -> String {
            let Document::Text { revision, .. } =
                open(root, path).unwrap()
            else {
                panic!("expected text")
            };
            revision
        }

        #[test]
        fn workbench_paths_reject_links_traversal_and_special_files()
         {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("project");
            fs::create_dir_all(root.join("src")).unwrap();
            fs::write(
                root.join("src/main.rs"),
                "fn main() {}\n",
            )
            .unwrap();
            fs::write(root.join(".env"), "token=private")
                .unwrap();
            fs::write(
                dir.path().join("outside.txt"),
                "private",
            )
            .unwrap();
            symlink(
                dir.path().join("outside.txt"),
                root.join("link.txt"),
            )
            .unwrap();
            symlink(root.join("src"), root.join("alias"))
                .unwrap();
            fs::write(root.join("linked.txt"), "shared")
                .unwrap();
            fs::hard_link(
                root.join("linked.txt"),
                dir.path().join("hard.txt"),
            )
            .unwrap();
            let _socket =
                UnixListener::bind(root.join("socket.txt"))
                    .unwrap();
            let cwd =
                ProjectRoot::open_root(&root).unwrap();
            // SAFETY: cwd is a live directory fd, and the name is NUL-terminated.
            assert_eq!(
                unsafe {
                    libc::mkfifoat(
                        cwd.as_raw_fd(),
                        c"pipe.txt".as_ptr(),
                        0o600,
                    )
                },
                0
            );
            let root_alias = dir.path().join("root-alias");
            symlink(&root, &root_alias).unwrap();

            assert_eq!(
                list(&root).unwrap(),
                ["src/main.rs"]
            );
            assert!(list(&root_alias).is_err());
            assert!(
                open(&root_alias, "src/main.rs").is_err()
            );
            for path in [
                "../outside.txt",
                "/etc/passwd",
                "src//main.rs",
                "src/./main.rs",
                "src/../linked.txt",
                "C:/outside.txt",
                "src\\main.rs",
                "src\0.txt",
                ".env",
                "link.txt",
                "alias/main.rs",
                "linked.txt",
                "pipe.txt",
                "socket.txt",
                "src",
            ] {
                assert!(
                    open(&root, path).is_err(),
                    "opened {path:?}"
                );
                assert!(
                    save(&root, path, "new", "").is_err(),
                    "wrote {path:?}"
                );
            }
        }

        #[test]
        fn tree_mutations_do_not_overwrite_or_follow_links()
        {
            use std::os::unix::fs::symlink;
            let root = tempfile::tempdir().unwrap();
            change(
                root.path(),
                "empty",
                FileChange::CreateFolder,
            )
            .unwrap();
            assert!(
                list_tree(root.path())
                    .unwrap()
                    .contains(&"empty/".into())
            );
            change(
                root.path(),
                "empty/a.txt",
                FileChange::CreateFile,
            )
            .unwrap();
            assert!(
                change(
                    root.path(),
                    "empty",
                    FileChange::Delete
                )
                .is_err()
            );
            assert!(
                change(
                    root.path(),
                    "empty/a.txt",
                    FileChange::CreateFile
                )
                .is_err()
            );
            change(
                root.path(),
                "empty/a.txt",
                FileChange::Rename("b.txt".into()),
            )
            .unwrap();
            symlink("/tmp", root.path().join("link"))
                .unwrap();
            assert!(
                change(
                    root.path(),
                    "link/no-access.txt",
                    FileChange::CreateFile
                )
                .is_err()
            );
            assert!(
                change(
                    root.path(),
                    "../bad",
                    FileChange::CreateFolder
                )
                .is_err()
            );
            change(
                root.path(),
                "empty/b.txt",
                FileChange::Delete,
            )
            .unwrap();
            change(
                root.path(),
                "empty",
                FileChange::Delete,
            )
            .unwrap();
            assert!(!root.path().join("empty").exists());
        }

        #[test]
        fn static_preview_reads_html_but_drops_active_content()
         {
            let root = tempfile::tempdir().unwrap();
            fs::write(root.path().join("index.html"), "<!doctype html><meta http-equiv=refresh content=0><h1>Preview</h1><script>alert(1)</script>").unwrap();
            let html =
                preview_html(root.path(), "index.html")
                    .unwrap();
            assert!(
                html.contains("Preview")
                    && !html.contains("script")
                    && !html.contains("refresh")
            );
            assert!(
                preview_html(root.path(), "../index.html")
                    .is_err()
            );
        }

        #[test]
        fn workbench_documents_only_expose_known_non_executable_utf8()
         {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let markdown = "# Заголовок\n\n**текст**\n";
            fs::write(root.join("README.MD"), markdown)
                .unwrap();
            assert_eq!(
                open(root, "README.MD").unwrap(),
                Document::Text {
                    text: markdown.into(),
                    revision: text_revision(
                        root,
                        "README.MD"
                    ),
                    markdown: true,
                }
            );
            fs::write(root.join("main.rs"), "#![no_std]\n")
                .unwrap();
            assert!(matches!(
                open(root, "main.rs").unwrap(),
                Document::Text {
                    markdown: false,
                    ..
                }
            ));
            for (name, bytes) in [
                ("not-markdown.md", b"\x7fELF\0abc".as_slice()), ("invalid.md", b"\xff"),
                ("manual.txt", b"%PDF-1.6"), ("manual.pdf", b"%PDF-1.6"),
                ("page.html", b"<b>hi</b>"), ("renamed.md", b"<!-- comment --><SCRIPT>unsafe</SCRIPT>"),
                ("unknown.bin", b"looks like UTF-8"), ("script.txt", b"#!/bin/sh\necho hello\n"),
            ] {
                fs::write(root.join(name), bytes).unwrap();
                assert_eq!(open(root, name).unwrap(), Document::Metadata { bytes: bytes.len() as u64 }, "{name}");
                assert!(save(root, name, "new", "").is_err());
            }
            fs::write(root.join("executable.md"), "text")
                .unwrap();
            fs::set_permissions(
                root.join("executable.md"),
                fs::Permissions::from_mode(0o700),
            )
            .unwrap();
            assert_eq!(
                open(root, "executable.md").unwrap(),
                Document::Metadata { bytes: 4 }
            );
            File::create(root.join("long.txt"))
                .unwrap()
                .set_len(MAX_FILE + 1)
                .unwrap();
            assert_eq!(
                open(root, "long.txt").unwrap(),
                Document::Metadata {
                    bytes: MAX_FILE + 1
                }
            );
            assert!(
                list(root)
                    .unwrap()
                    .contains(&"long.txt".to_owned())
            );
        }

        #[test]
        fn workbench_save_checks_revision_and_preserves_external_changes()
         {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let file = root.join("note.md");
            fs::write(&file, "old text").unwrap();
            let old = text_revision(root, "note.md");
            assert_eq!(
                save(root, "note.md", "old text", &old)
                    .unwrap(),
                old
            );
            let new =
                save(root, "note.md", "new", &old).unwrap();
            assert_ne!(old, new);
            assert_eq!(
                fs::read_to_string(&file).unwrap(),
                "new"
            );
            assert_eq!(text_revision(root, "note.md"), new);
            assert!(
                save(root, "note.md", "unsafe\0", &new)
                    .is_err()
            );
            fs::write(&file, "external edit").unwrap();
            assert!(
                save(root, "note.md", "mine", &new)
                    .is_err()
            );
            assert_eq!(
                fs::read_to_string(&file).unwrap(),
                "external edit"
            );

            let expected = text_revision(root, "note.md");
            fs::rename(&file, root.join("original.md"))
                .unwrap();
            fs::write(&file, "external edit").unwrap();
            assert!(
                save(root, "note.md", "mine", &expected)
                    .is_err()
            );
            assert_eq!(
                fs::read_to_string(&file).unwrap(),
                "external edit"
            );
        }

        #[test]
        fn workbench_save_replaces_inode_and_preserves_permissions()
         {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let path = "note.txt";
            let file = root.join(path);
            fs::write(&file, "original text").unwrap();
            fs::set_permissions(
                &file,
                Permissions::from_mode(0o640),
            )
            .unwrap();
            let mut original = File::open(&file).unwrap();
            let before = original.metadata().unwrap();
            let expected = text_revision(root, path);

            let saved =
                save(root, path, "new", &expected).unwrap();
            assert_eq!(saved, text_revision(root, path));
            let after = fs::metadata(&file).unwrap();
            assert_ne!(before.ino(), after.ino());
            assert_eq!(
                (before.uid(), before.gid(), before.mode()),
                (after.uid(), after.gid(), after.mode())
            );
            assert_eq!(
                fs::read_to_string(&file).unwrap(),
                "new"
            );
            let mut text = String::new();
            original.read_to_string(&mut text).unwrap();
            assert_eq!(text, "original text");
            assert_eq!(
                fs::read_dir(root).unwrap().count(),
                1
            );
        }

        #[test]
        fn workbench_save_rechecks_after_staging_temp() {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let path = "note.txt";
            let file = root.join(path);
            fs::write(&file, "original").unwrap();
            let project = ProjectRoot::new(root).unwrap();
            let expected = text_revision(root, path);
            let (_, initial) =
                project.regular_file(path).unwrap();
            let fd = project
                .resolve(".", libc::O_DIRECTORY)
                .unwrap();
            let mut staged =
                StagedFile::new(&project, ".", &fd)
                    .unwrap();
            let sealed =
                staged.seal(&initial, b"mine").unwrap();

            fs::write(&file, "external edit").unwrap();
            assert!(
                check_before_exchange(
                    root, &project, path, &staged, &sealed,
                    &initial, &expected
                )
                .is_err()
            );
            drop(staged);
            assert_eq!(
                fs::read_to_string(&file).unwrap(),
                "external edit"
            );
            assert_eq!(
                fs::read_dir(root).unwrap().count(),
                1
            );
        }

        fn recovery_entry(
            parent: &Path,
        ) -> std::path::PathBuf {
            let mut entries = fs::read_dir(parent)
                .unwrap()
                .map(|entry| entry.unwrap())
                .filter(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .ends_with(".recovery")
                });
            let recovery = entries.next().unwrap();
            assert!(entries.next().is_none());
            assert_eq!(
                recovery.metadata().unwrap().mode() & 0o777,
                0o700
            );
            recovery.path().join("displaced")
        }

        #[test]
        fn workbench_save_recovers_in_place_edit_after_last_check()
         {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let parent = root.join("src");
            fs::create_dir(&parent).unwrap();
            let path = "src/note.txt";
            let file = root.join(path);
            fs::write(&file, "original").unwrap();
            let external = File::options()
                .write(true)
                .open(&file)
                .unwrap();
            let before = external.metadata().unwrap();
            let expected = text_revision(root, path);

            let error = save_with_before_exchange(
                root,
                path,
                "mine",
                &expected,
                || {
                    // Не полагаемся на изменение размера, mtime или inode.
                    external
                        .write_all_at(b"external", 0)
                        .unwrap();
                    external
                        .set_modified(
                            before.modified().unwrap(),
                        )
                        .unwrap();
                },
            )
            .unwrap_err();
            let recovery = recovery_entry(&parent);
            assert!(
                error
                    .to_string()
                    .contains(&format!("{recovery:?}"))
            );
            assert!(
                format!("{error:#}").contains(
                    "Вытесненная версия отличается"
                )
            );
            assert_eq!(
                fs::read_to_string(&file).unwrap(),
                "mine"
            );
            let displaced =
                fs::metadata(&recovery).unwrap();
            assert_eq!(displaced.ino(), before.ino());
            assert_eq!(
                displaced.modified().unwrap(),
                before.modified().unwrap()
            );
            assert_eq!(
                fs::read_to_string(recovery).unwrap(),
                "external"
            );
        }

        #[test]
        fn workbench_save_preserves_substituted_symlink_without_following_it()
         {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("project");
            fs::create_dir(&root).unwrap();
            let path = "note.txt";
            let file = root.join(path);
            let outside = dir.path().join("outside.txt");
            fs::write(&file, "original").unwrap();
            fs::write(&outside, "untouched").unwrap();
            let expected = text_revision(&root, path);

            assert!(
                save_with_before_exchange(
                    &root,
                    path,
                    "mine",
                    &expected,
                    || {
                        fs::rename(
                            &file,
                            root.join("original.txt"),
                        )
                        .unwrap();
                        symlink(&outside, &file).unwrap();
                    }
                )
                .is_err()
            );
            assert_eq!(
                fs::read_to_string(&file).unwrap(),
                "mine"
            );
            assert_eq!(
                fs::read_link(recovery_entry(&root))
                    .unwrap(),
                outside
            );
            assert_eq!(
                fs::read_to_string(&outside).unwrap(),
                "untouched"
            );
            assert_eq!(
                fs::read_to_string(
                    root.join("original.txt")
                )
                .unwrap(),
                "original"
            );
        }

        #[test]
        fn workbench_save_retains_recovery_when_parent_moves_after_last_check()
         {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let parent = root.join("src");
            let moved = root.join("moved");
            fs::create_dir(&parent).unwrap();
            let path = "src/note.txt";
            let file = root.join(path);
            fs::write(&file, "original").unwrap();
            let expected = text_revision(root, path);

            let error = save_with_before_exchange(
                root,
                path,
                "mine",
                &expected,
                || {
                    fs::rename(&parent, &moved).unwrap();
                    fs::create_dir(&parent).unwrap();
                    fs::write(&file, "replacement")
                        .unwrap();
                },
            )
            .unwrap_err();
            let recovery = recovery_entry(&moved);
            assert!(
                error
                    .to_string()
                    .contains(&format!("{recovery:?}"))
            );
            assert_eq!(
                fs::read_to_string(recovery).unwrap(),
                "original"
            );
            assert_eq!(
                fs::read_to_string(moved.join("note.txt"))
                    .unwrap(),
                "mine"
            );
            assert_eq!(
                fs::read_to_string(&file).unwrap(),
                "replacement"
            );
        }

        #[test]
        fn workbench_save_does_not_recreate_destination_removed_after_last_check()
         {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let path = "note.txt";
            let file = root.join(path);
            fs::write(&file, "original").unwrap();
            let expected = text_revision(root, path);
            let error = save_with_before_exchange(
                root,
                path,
                "mine",
                &expected,
                || {
                    fs::remove_file(&file).unwrap();
                },
            )
            .unwrap_err();
            assert_eq!(
                error
                    .downcast_ref::<io::Error>()
                    .unwrap()
                    .kind(),
                io::ErrorKind::NotFound
            );
            assert_eq!(
                fs::read_dir(root).unwrap().count(),
                0
            );
        }

        #[test]
        fn workbench_save_rejects_replaced_parent_after_staging()
         {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let parent = root.join("nested");
            let moved = root.join("moved");
            let path = "nested/note.txt";
            fs::create_dir(&parent).unwrap();
            fs::write(root.join(path), "original").unwrap();
            let project = ProjectRoot::new(root).unwrap();
            let expected = text_revision(root, path);
            let (_, initial) =
                project.regular_file(path).unwrap();
            let fd = project
                .resolve("nested", libc::O_DIRECTORY)
                .unwrap();
            let mut staged =
                StagedFile::new(&project, "nested", &fd)
                    .unwrap();
            let sealed =
                staged.seal(&initial, b"mine").unwrap();

            fs::rename(&parent, &moved).unwrap();
            symlink(&moved, &parent).unwrap();
            assert!(
                check_before_exchange(
                    root, &project, path, &staged, &sealed,
                    &initial, &expected
                )
                .is_err()
            );
            fs::remove_file(&parent).unwrap();
            fs::create_dir(&parent).unwrap();
            fs::write(root.join(path), "replacement")
                .unwrap();
            let error = check_before_exchange(
                root, &project, path, &staged, &sealed,
                &initial, &expected,
            )
            .unwrap_err();
            assert!(error.to_string().contains(
                "Родительский каталог изменился"
            ));
            drop(staged);
            assert_eq!(
                fs::read_to_string(root.join(path))
                    .unwrap(),
                "replacement"
            );
            assert_eq!(
                fs::read_to_string(moved.join("note.txt"))
                    .unwrap(),
                "original"
            );
            assert_eq!(
                fs::read_dir(&moved).unwrap().count(),
                1
            );
        }
    }
}
