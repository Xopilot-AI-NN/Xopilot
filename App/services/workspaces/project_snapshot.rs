//! Снимок явно выбранных файлов проекта. Отчёт из песочницы недоверенный;
//! этот модуль ничего не применяет к проекту.
#![cfg(any(target_os = "linux", target_os = "windows"))]

#[cfg(any(target_os = "linux", test))]
use anyhow::Context;
use anyhow::{Result, ensure};
#[cfg(any(target_os = "linux", test))]
use serde::{Deserialize, Serialize};
#[cfg(any(target_os = "linux", test))]
use sha2::{Digest, Sha256};
#[cfg(any(target_os = "linux", test))]
use std::{
    collections::{HashMap, HashSet},
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
};

#[cfg(any(target_os = "linux", test))]
const MAX_FILE: usize = 1024 * 1024;
#[cfg(any(target_os = "linux", test))]
const MAX_TOTAL: usize = 8 * MAX_FILE;
#[cfg(any(target_os = "linux", test))]
const MAX_FILES: usize = 256;

pub(crate) use platform::{
    FileStat, ProjectRoot, file_id_bytes, fstat,
    is_single_regular, same_inode, same_version,
};

#[cfg(any(target_os = "linux", test))]
pub(crate) struct Snapshot {
    dir: tempfile::TempDir,
    root: ProjectRoot,
    files: Vec<String>,
    manifest: HashMap<String, Baseline>,
}

#[cfg(any(target_os = "linux", test))]
struct Baseline {
    text: String,
    fingerprint: [u8; 32],
    stat: FileStat,
}

/// `None` (явный JSON `null`) означает удаление.
#[derive(Deserialize, Serialize)]
#[cfg(any(target_os = "linux", test))]
pub(crate) struct Proposal {
    pub(crate) path: String,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub(crate) content: Option<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[cfg(any(target_os = "linux", test))]
pub(crate) struct Change {
    pub(crate) path: String,
    /// Доверенная версия снимка, не текущая версия и не копия из песочницы.
    pub(crate) before: Option<String>,
    pub(crate) after: Option<String>,
    /// Путь изменился, уже занят или не прошёл проверку в оригинале.
    pub(crate) conflict: bool,
}

#[cfg(any(target_os = "linux", test))]
impl Snapshot {
    /// Либо копирует весь выбранный набор, либо возвращает ошибку, не выдавая частичный снимок.
    /// Fallback без проверки ссылок не допускается.
    pub(crate) fn new(
        root: &Path,
        files: &[String],
    ) -> Result<Self> {
        validate_paths(
            files.iter().map(String::as_str),
            files.len(),
        )?;
        let root = ProjectRoot::new(root)?;
        let dir = create_private_tempdir()?;
        let mut manifest =
            HashMap::with_capacity(files.len());
        let mut remaining = MAX_TOTAL;
        for path in files {
            let (text, stat) = root
                .read_text(
                    path,
                    remaining.min(MAX_FILE),
                    None,
                )
                .with_context(|| {
                    format!(
                        "Не удалось включить {path:?} в снимок"
                    )
                })?;
            remaining -= text.len();
            let copy = dir.path().join(path);
            if let Some(parent) = copy.parent() {
                fs::create_dir_all(parent)?;
            }
            open_private_new(&copy)?
                .write_all(text.as_bytes())?;
            manifest.insert(
                path.clone(),
                Baseline {
                    fingerprint: fingerprint(&text),
                    text,
                    stat,
                },
            );
        }
        Ok(Self {
            dir,
            root,
            files: files.to_vec(),
            manifest,
        })
    }

    /// Каталог живёт до уничтожения снимка. Для исполнения копировать его, а не монтировать на запись.
    pub(crate) fn path(&self) -> &Path {
        self.dir.path()
    }

    /// Разрешённые исходные пути в порядке, переданном в `new`.
    pub(crate) fn files(&self) -> &[String] {
        &self.files
    }

    /// Возвращает изменения в порядке отчёта, пропуская совпадения со снимком.
    /// Вне списка возможно только создание в существующем безопасном каталоге;
    /// отсутствие определяем на момент сбора, не сканируя проект при создании снимка.
    /// Даже `conflict == false` не заменяет проверку при будущем применении.
    pub(crate) fn collect(
        &self,
        root: &Path,
        candidates: Vec<Proposal>,
    ) -> Result<Vec<Change>> {
        validate_paths(
            candidates.iter().map(|p| p.path.as_str()),
            candidates.len(),
        )?;
        let mut remaining = MAX_TOTAL;
        for proposal in &candidates {
            if let Some(text) = &proposal.content {
                ensure!(
                    text.len() <= remaining.min(MAX_FILE),
                    "Превышен лимит текста предложений"
                );
                validate_text(text).with_context(|| {
                    format!(
                        "Недопустимый текст для {:?}",
                        proposal.path
                    )
                })?;
                remaining -= text.len();
            } else {
                ensure!(
                    self.manifest
                        .contains_key(&proposal.path),
                    "Нельзя предложить удаление вне снимка: {:?}",
                    proposal.path
                );
            }
        }
        self.root.verify_root(root)?;

        let mut changes = Vec::new();
        for Proposal { path, content } in candidates {
            let (before, conflict) = if let Some(entry) =
                self.manifest.get(&path)
            {
                if content.as_deref()
                    == Some(entry.text.as_str())
                {
                    continue;
                }
                let unchanged = matches!(
                    self.root.read_text(&path, entry.text.len(), Some(&entry.stat)),
                    Ok((text, _)) if fingerprint(&text) == entry.fingerprint
                );
                (Some(entry.text.clone()), !unchanged)
            } else {
                (None, !self.root.can_create(&path))
            };
            changes.push(Change {
                path,
                before,
                after: content,
                conflict,
            });
        }
        Ok(changes)
    }
}

#[cfg(any(target_os = "linux", test))]
fn create_private_tempdir() -> Result<tempfile::TempDir> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        Ok(tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()?)
    }
    #[cfg(target_os = "windows")]
    {
        Ok(tempfile::Builder::new().tempdir()?)
    }
}

#[cfg(any(target_os = "linux", test))]
fn open_private_new(path: &Path) -> Result<fs::File> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    Ok(opts.open(path)?)
}

#[cfg(target_os = "linux")]
mod platform {
    use super::{Result, validate_text};
    use anyhow::{Context, ensure};
    use std::{
        ffi::{CStr, CString},
        fs::File,
        io::{self, Read},
        mem::{MaybeUninit, size_of},
        os::{
            fd::{AsRawFd, FromRawFd, RawFd},
            unix::ffi::OsStrExt,
        },
        path::Path,
    };

    const NO_LINKS: u64 = libc::RESOLVE_NO_SYMLINKS
        | libc::RESOLVE_NO_MAGICLINKS;
    const PROJECT_RESOLVE: u64 = NO_LINKS
        | libc::RESOLVE_BENEATH
        | libc::RESOLVE_NO_XDEV;

    pub(crate) type FileStat = libc::stat;

    pub(crate) struct ProjectRoot {
        dir: File,
        proc_fd: File,
    }

    impl ProjectRoot {
        pub(crate) fn new(root: &Path) -> Result<Self> {
            let dir = Self::open_root(root)?;
            let proc_fd = open_path(
                libc::AT_FDCWD,
                c"/proc/self/fd",
                libc::O_DIRECTORY,
                0,
            )
            .context("Недоступен /proc/self/fd")?;
            let mut fs =
                MaybeUninit::<libc::statfs>::uninit();
            // SAFETY: fd жив, указатель ведёт в буфер для результата fstatfs.
            if unsafe {
                libc::fstatfs(
                    proc_fd.as_raw_fd(),
                    fs.as_mut_ptr(),
                )
            } != 0
            {
                return Err(
                    io::Error::last_os_error().into()
                );
            }
            // SAFETY: успешный fstatfs инициализировал результат.
            ensure!(
                unsafe { fs.assume_init() }.f_type as u64
                    == libc::PROC_SUPER_MAGIC as u64,
                "/proc/self/fd не на procfs"
            );
            Ok(Self { dir, proc_fd })
        }

        pub(crate) fn open_root(
            root: &Path,
        ) -> Result<File> {
            // Сам доверенный корень может находиться на отдельном монтировании.
            let path =
                CString::new(root.as_os_str().as_bytes())?;
            open_path(
                libc::AT_FDCWD,
                &path,
                libc::O_DIRECTORY,
                NO_LINKS,
            )
            .context(
                "Нет доступа к корню проекта через openat2 без ссылок",
            )
        }

        pub(crate) fn verify_root(
            &self,
            root: &Path,
        ) -> Result<()> {
            let current = Self::open_root(root)?;
            ensure!(
                same_inode(
                    &fstat(&self.dir)?,
                    &fstat(&current)?
                ),
                "Корень проекта изменился"
            );
            Ok(())
        }

        pub(crate) fn resolve(
            &self,
            path: &str,
            flags: libc::c_int,
        ) -> io::Result<File> {
            open_path(
                self.dir.as_raw_fd(),
                &CString::new(path)?,
                flags,
                PROJECT_RESOLVE,
            )
        }

        pub(crate) fn regular_file(
            &self,
            path: &str,
        ) -> Result<(File, FileStat)> {
            let target = self.resolve(path, 0)?;
            let stat = fstat(&target)?;
            ensure!(
                is_single_regular(&stat),
                "Нужен обычный файл без жёстких ссылок"
            );
            Ok((target, stat))
        }

        /// Вызывать только после проверки типа закреплённого дескриптора.
        pub(crate) fn open_pinned(
            &self,
            target: &File,
            flags: libc::c_int,
        ) -> io::Result<File> {
            let name = CString::new(
                target.as_raw_fd().to_string(),
            )?;
            // Это намеренный переход по magic link procfs к уже проверенному inode,
            // а не повторное открытие имени в дереве проекта. target должен оставаться жив.
            // SAFETY: оба fd живы; name — NUL-terminated имя без пользовательского ввода.
            let raw = unsafe {
                libc::openat(
                    self.proc_fd.as_raw_fd(),
                    name.as_ptr(),
                    flags
                        | libc::O_CLOEXEC
                        | libc::O_NONBLOCK
                        | libc::O_NOCTTY,
                )
            };
            if raw < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: openat вернул новый fd, которым теперь владеет File.
            Ok(unsafe { File::from_raw_fd(raw) })
        }

        pub(crate) fn read_bytes(
            &self,
            path: &str,
            target: &File,
            initial: &FileStat,
            limit: usize,
        ) -> Result<Vec<u8>> {
            let len = usize::try_from(initial.st_size)?;
            ensure!(
                len <= limit,
                "Превышен лимит размера файла"
            );
            let data = self.open_pinned(
                target,
                libc::O_RDONLY | libc::O_NOATIME,
            )?;
            ensure!(
                same_version(initial, &fstat(&data)?),
                "Файл подменён до чтения"
            );
            let mut bytes = Vec::with_capacity(len);
            (&data)
                .take(len as u64 + 1)
                .read_to_end(&mut bytes)?;
            ensure!(
                bytes.len() == len
                    && same_version(
                        initial,
                        &fstat(&data)?
                    )
                    && same_version(
                        initial,
                        &fstat(&self.resolve(path, 0)?)?
                    ),
                "Файл изменился при чтении"
            );
            Ok(bytes)
        }

        pub(super) fn read_text(
            &self,
            path: &str,
            limit: usize,
            expected: Option<&FileStat>,
        ) -> Result<(String, FileStat)> {
            let (target, initial) =
                self.regular_file(path)?;
            ensure!(
                expected.is_none_or(|old| same_version(
                    old, &initial
                )),
                "Исходный файл изменился"
            );
            let bytes = self.read_bytes(
                path, &target, &initial, limit,
            )?;
            let text = String::from_utf8(bytes)
                .context("Файл не в UTF-8")?;
            validate_text(&text)?;
            Ok((text, initial))
        }

        pub(super) fn can_create(
            &self,
            path: &str,
        ) -> bool {
            let parent = path
                .rsplit_once('/')
                .map_or(".", |(parent, _)| parent);
            let check_parent =
                || {
                    fstat(&self.resolve(
                        parent,
                        libc::O_DIRECTORY,
                    )?)
                };
            // Только ENOENT для конечного имени при доступном родителе, а не ссылка,
            // запрет доступа, чужое монтирование или отсутствующая цепочка каталогов.
            let Ok(before) = check_parent() else {
                return false;
            };
            matches!(self.resolve(path, 0), Err(err) if err.raw_os_error() == Some(libc::ENOENT))
                && check_parent().is_ok_and(|after| {
                    same_version(&before, &after)
                })
        }
    }

    fn open_path(
        base: RawFd,
        path: &CStr,
        flags: libc::c_int,
        resolve: u64,
    ) -> io::Result<File> {
        // SAFETY: нули допустимы для всех полей структуры ABI openat2.
        let mut how: libc::open_how =
            unsafe { std::mem::zeroed() };
        how.flags =
            (libc::O_PATH | libc::O_CLOEXEC | flags) as u64;
        how.resolve = resolve;
        // SAFETY: путь NUL-terminated; указатель на how валиден на весь системный вызов.
        let raw = unsafe {
            libc::syscall(
                libc::SYS_openat2,
                base,
                path.as_ptr(),
                &how,
                size_of::<libc::open_how>(),
            )
        };
        if raw < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: syscall вернул новый файловый дескриптор.
        Ok(unsafe { File::from_raw_fd(raw as RawFd) })
    }

    pub(crate) fn fstat(
        file: &File,
    ) -> io::Result<FileStat> {
        let mut stat = MaybeUninit::uninit();
        // SAFETY: fd жив, указатель ведёт в буфер для результата fstat.
        if unsafe {
            libc::fstat(file.as_raw_fd(), stat.as_mut_ptr())
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: успешный fstat инициализировал результат.
        Ok(unsafe { stat.assume_init() })
    }

    pub(crate) fn is_single_regular(
        stat: &FileStat,
    ) -> bool {
        stat.st_mode & libc::S_IFMT == libc::S_IFREG
            && stat.st_nlink == 1
    }

    pub(crate) fn same_inode(
        a: &FileStat,
        b: &FileStat,
    ) -> bool {
        a.st_dev == b.st_dev && a.st_ino == b.st_ino
    }

    #[allow(clippy::unnecessary_cast)]
    pub(crate) fn file_id_bytes(
        stat: &FileStat,
    ) -> [u8; 16] {
        let mut out = [0u8; 16];
        out[..8].copy_from_slice(
            &(stat.st_dev as u64).to_le_bytes(),
        );
        out[8..].copy_from_slice(
            &(stat.st_ino as u64).to_le_bytes(),
        );
        out
    }

    pub(crate) fn same_version(
        a: &FileStat,
        b: &FileStat,
    ) -> bool {
        same_inode(a, b)
            && a.st_mode == b.st_mode
            && a.st_nlink == b.st_nlink
            && a.st_size == b.st_size
            && a.st_mtime == b.st_mtime
            && a.st_mtime_nsec == b.st_mtime_nsec
            && a.st_ctime == b.st_ctime
            && a.st_ctime_nsec == b.st_ctime_nsec
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::Result;
    #[cfg(test)]
    use super::validate_text;
    use anyhow::{Context, ensure};
    use std::{
        fs::{File, OpenOptions},
        io::{self, Read},
        os::windows::{
            fs::OpenOptionsExt,
            io::{AsRawHandle, FromRawHandle},
        },
        path::{Path, PathBuf},
    };
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION,
            FILE_ATTRIBUTE_DIRECTORY,
            FILE_ATTRIBUTE_REPARSE_POINT,
            FILE_FLAG_BACKUP_SEMANTICS,
            FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_GENERIC_READ, FILE_GENERIC_WRITE,
            FILE_SHARE_DELETE, FILE_SHARE_READ,
            FILE_SHARE_WRITE, FILE_TYPE_DISK,
            GetFileInformationByHandle, GetFileType,
            GetFinalPathNameByHandleW, ReOpenFile,
            VOLUME_NAME_DOS,
        },
    };

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) struct FileStat {
        pub(crate) volume_serial: u32,
        pub(crate) file_index_high: u32,
        pub(crate) file_index_low: u32,
        pub(crate) attributes: u32,
        pub(crate) n_links: u32,
        pub(crate) size: u64,
        pub(crate) last_write_high: u32,
        pub(crate) last_write_low: u32,
        pub(crate) creation_high: u32,
        pub(crate) creation_low: u32,
        pub(crate) is_disk_file: bool,
    }

    pub(crate) struct ProjectRoot {
        dir: File,
        root_path: PathBuf,
        final_prefix: String,
    }

    impl ProjectRoot {
        pub(crate) fn new(root: &Path) -> Result<Self> {
            let dir = Self::open_root(root)?;
            let final_prefix = final_path(&dir)?;
            Ok(Self {
                dir,
                root_path: root.to_path_buf(),
                final_prefix,
            })
        }

        pub(crate) fn open_root(
            root: &Path,
        ) -> Result<File> {
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(
                    FILE_FLAG_BACKUP_SEMANTICS.0
                        | FILE_FLAG_OPEN_REPARSE_POINT.0,
                )
                .share_mode(
                    FILE_SHARE_READ.0
                        | FILE_SHARE_WRITE.0
                        | FILE_SHARE_DELETE.0,
                )
                .open(root)
                .context(
                    "Нет доступа к корню проекта без перехода по ссылкам",
                )?;
            let stat = fstat(&file)?;
            ensure!(
                stat.is_disk_file
                    && (stat.attributes
                        & FILE_ATTRIBUTE_DIRECTORY.0)
                        != 0
                    && (stat.attributes
                        & FILE_ATTRIBUTE_REPARSE_POINT.0)
                        == 0,
                "Корень проекта должен быть обычным каталогом без reparse point"
            );
            Ok(file)
        }

        pub(crate) fn verify_root(
            &self,
            root: &Path,
        ) -> Result<()> {
            let current = Self::open_root(root)?;
            ensure!(
                same_inode(
                    &fstat(&self.dir)?,
                    &fstat(&current)?
                ),
                "Корень проекта изменился"
            );
            Ok(())
        }

        pub(crate) fn resolve(
            &self,
            path: &str,
            expect_dir: bool,
        ) -> io::Result<File> {
            if path == "." || path.is_empty() {
                return Self::open_root(&self.root_path)
                    .map_err(io::Error::other);
            }
            let parts: Vec<&str> =
                path.split('/').collect();
            let mut cursor = self.root_path.clone();
            for (idx, part) in parts.iter().enumerate() {
                cursor.push(part);
                let is_last = idx + 1 == parts.len();
                let dir_flag = if !is_last || expect_dir {
                    FILE_FLAG_BACKUP_SEMANTICS.0
                } else {
                    // Разрешаем открыть и каталог, и файл на последнем шаге.
                    FILE_FLAG_BACKUP_SEMANTICS.0
                };
                let file = OpenOptions::new()
                    .read(true)
                    .custom_flags(
                        dir_flag
                            | FILE_FLAG_OPEN_REPARSE_POINT
                                .0,
                    )
                    .share_mode(
                        FILE_SHARE_READ.0
                            | FILE_SHARE_WRITE.0
                            | FILE_SHARE_DELETE.0,
                    )
                    .open(&cursor)?;
                let stat = fstat(&file)?;
                if !stat.is_disk_file
                    || (stat.attributes
                        & FILE_ATTRIBUTE_REPARSE_POINT.0)
                        != 0
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Reparse point или недисковый объект запрещён",
                    ));
                }
                if (!is_last || expect_dir)
                    && (stat.attributes
                        & FILE_ATTRIBUTE_DIRECTORY.0)
                        == 0
                {
                    return Err(io::Error::new(
                        io::ErrorKind::NotADirectory,
                        "Ожидался каталог",
                    ));
                }
                let current_final = final_path(&file)
                    .map_err(|e| {
                        io::Error::new(
                            io::ErrorKind::PermissionDenied,
                            e,
                        )
                    })?;
                if !is_beneath_prefix(
                    &self.final_prefix,
                    &current_final,
                ) {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "Путь выходит за пределы корня проекта",
                    ));
                }
                if is_last {
                    return Ok(file);
                }
            }
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Пустой путь",
            ))
        }

        pub(crate) fn regular_file(
            &self,
            path: &str,
        ) -> Result<(File, FileStat)> {
            let target = self.resolve(path, false)?;
            let stat = fstat(&target)?;
            ensure!(
                is_single_regular(&stat),
                "Нужен обычный файл без жёстких ссылок"
            );
            Ok((target, stat))
        }

        pub(crate) fn open_pinned(
            &self,
            target: &File,
            write: bool,
        ) -> io::Result<File> {
            let access = if write {
                FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0
            } else {
                FILE_GENERIC_READ.0
            };
            let handle = unsafe {
                ReOpenFile(
                    HANDLE(target.as_raw_handle()),
                    access,
                    FILE_SHARE_READ
                        | FILE_SHARE_WRITE
                        | FILE_SHARE_DELETE,
                    FILE_FLAG_BACKUP_SEMANTICS
                        | FILE_FLAG_OPEN_REPARSE_POINT,
                )
            }
            .map_err(|e| {
                io::Error::from_raw_os_error(e.code().0)
            })?;
            Ok(unsafe { File::from_raw_handle(handle.0) })
        }

        pub(crate) fn read_bytes(
            &self,
            path: &str,
            target: &File,
            initial: &FileStat,
            limit: usize,
        ) -> Result<Vec<u8>> {
            let len = usize::try_from(initial.size)?;
            ensure!(
                len <= limit,
                "Превышен лимит размера файла"
            );
            let data = self.open_pinned(target, false)?;
            ensure!(
                same_version(initial, &fstat(&data)?),
                "Файл подменён до чтения"
            );
            let mut bytes = Vec::with_capacity(len);
            (&data)
                .take(len as u64 + 1)
                .read_to_end(&mut bytes)?;
            ensure!(
                bytes.len() == len
                    && same_version(
                        initial,
                        &fstat(&data)?
                    )
                    && same_version(
                        initial,
                        &fstat(
                            &self.resolve(path, false)?
                        )?
                    ),
                "Файл изменился при чтении"
            );
            Ok(bytes)
        }

        #[cfg(test)]
        pub(super) fn read_text(
            &self,
            path: &str,
            limit: usize,
            expected: Option<&FileStat>,
        ) -> Result<(String, FileStat)> {
            let (target, initial) =
                self.regular_file(path)?;
            ensure!(
                expected.is_none_or(|old| same_version(
                    old, &initial
                )),
                "Исходный файл изменился"
            );
            let bytes = self.read_bytes(
                path, &target, &initial, limit,
            )?;
            let text = String::from_utf8(bytes)
                .context("Файл не в UTF-8")?;
            validate_text(&text)?;
            Ok((text, initial))
        }

        #[cfg(test)]
        pub(super) fn can_create(
            &self,
            path: &str,
        ) -> bool {
            let parent = path
                .rsplit_once('/')
                .map_or(".", |(parent, _)| parent);
            let check_parent =
                || fstat(&self.resolve(parent, true)?);
            let Ok(before) = check_parent() else {
                return false;
            };
            matches!(
                self.resolve(path, false),
                Err(err) if err.kind() == io::ErrorKind::NotFound
            ) && check_parent().is_ok_and(|after| {
                same_version(&before, &after)
            })
        }

        pub(crate) fn path_for(
            &self,
            rel: &str,
        ) -> PathBuf {
            if rel == "." || rel.is_empty() {
                self.root_path.clone()
            } else {
                let mut out = self.root_path.clone();
                for part in rel.split('/') {
                    out.push(part);
                }
                out
            }
        }
    }

    fn final_path(file: &File) -> io::Result<String> {
        let handle = HANDLE(file.as_raw_handle());
        let mut buf = vec![0u16; 1024];
        let len = unsafe {
            GetFinalPathNameByHandleW(
                handle,
                &mut buf,
                VOLUME_NAME_DOS,
            )
        };
        if len == 0 {
            return Err(io::Error::last_os_error());
        }
        if len as usize > buf.len() {
            buf.resize(len as usize, 0);
            let len2 = unsafe {
                GetFinalPathNameByHandleW(
                    handle,
                    &mut buf,
                    VOLUME_NAME_DOS,
                )
            };
            if len2 == 0 {
                return Err(io::Error::last_os_error());
            }
            buf.truncate(len2 as usize);
        } else {
            buf.truncate(len as usize);
        }
        Ok(String::from_utf16_lossy(&buf)
            .to_ascii_lowercase())
    }

    fn is_beneath_prefix(prefix: &str, path: &str) -> bool {
        if path == prefix {
            return true;
        }
        let Some(rest) = path.strip_prefix(prefix) else {
            return false;
        };
        prefix.ends_with('\\') || rest.starts_with('\\')
    }

    pub(crate) fn fstat(
        file: &File,
    ) -> io::Result<FileStat> {
        let handle = HANDLE(file.as_raw_handle());
        let file_type = unsafe { GetFileType(handle) };
        let mut info =
            BY_HANDLE_FILE_INFORMATION::default();
        unsafe {
            GetFileInformationByHandle(handle, &mut info)
        }
        .map_err(|e| {
            io::Error::from_raw_os_error(e.code().0)
        })?;
        let size = ((info.nFileSizeHigh as u64) << 32)
            | (info.nFileSizeLow as u64);
        Ok(FileStat {
            volume_serial: info.dwVolumeSerialNumber,
            file_index_high: info.nFileIndexHigh,
            file_index_low: info.nFileIndexLow,
            attributes: info.dwFileAttributes,
            n_links: info.nNumberOfLinks,
            size,
            last_write_high: info
                .ftLastWriteTime
                .dwHighDateTime,
            last_write_low: info
                .ftLastWriteTime
                .dwLowDateTime,
            creation_high: info
                .ftCreationTime
                .dwHighDateTime,
            creation_low: info.ftCreationTime.dwLowDateTime,
            is_disk_file: file_type == FILE_TYPE_DISK,
        })
    }

    pub(crate) fn is_single_regular(
        stat: &FileStat,
    ) -> bool {
        stat.is_disk_file
            && (stat.attributes
                & (FILE_ATTRIBUTE_DIRECTORY.0
                    | FILE_ATTRIBUTE_REPARSE_POINT.0))
                == 0
            && stat.n_links == 1
    }

    pub(crate) fn same_inode(
        a: &FileStat,
        b: &FileStat,
    ) -> bool {
        a.volume_serial == b.volume_serial
            && a.file_index_high == b.file_index_high
            && a.file_index_low == b.file_index_low
    }

    pub(crate) fn file_id_bytes(
        stat: &FileStat,
    ) -> [u8; 16] {
        let mut out = [0u8; 16];
        out[..4].copy_from_slice(
            &stat.volume_serial.to_le_bytes(),
        );
        out[4..8].copy_from_slice(
            &stat.file_index_high.to_le_bytes(),
        );
        out[8..12].copy_from_slice(
            &stat.file_index_low.to_le_bytes(),
        );
        out
    }

    pub(crate) fn same_version(
        a: &FileStat,
        b: &FileStat,
    ) -> bool {
        same_inode(a, b)
            && a.attributes == b.attributes
            && a.n_links == b.n_links
            && a.size == b.size
            && a.last_write_high == b.last_write_high
            && a.last_write_low == b.last_write_low
            && a.creation_high == b.creation_high
            && a.creation_low == b.creation_low
    }
}

#[cfg(any(target_os = "linux", test))]
fn fingerprint(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

#[cfg(any(target_os = "linux", test))]
fn validate_paths<'a>(
    paths: impl Iterator<Item = &'a str>,
    count: usize,
) -> Result<()> {
    ensure!(
        count <= MAX_FILES,
        "Разрешено не больше 256 файлов"
    );
    let mut seen = HashSet::with_capacity(count);
    for path in paths {
        validate_path(path)?;
        ensure!(seen.insert(path), "Повтор пути: {path:?}");
    }
    Ok(())
}

pub(crate) fn validate_path(path: &str) -> Result<()> {
    ensure!(
        path.len() < 4096
            && !path.contains('\\')
            && !path.contains(':')
            && !path.chars().any(char::is_control),
        "Некорректный путь"
    );
    for part in path.split('/') {
        ensure!(
            !part.is_empty()
                && part != "."
                && part != ".."
                && part.len() <= 255
                && !part.ends_with('.')
                && !part.ends_with(' ')
                && !is_windows_reserved(part),
            "Некорректный путь: {path:?}"
        );
        ensure!(
            !sensitive_name(part),
            "Закрытое имя в пути: {path:?}"
        );
    }
    Ok(())
}

fn is_windows_reserved(part: &str) -> bool {
    let stem = part
        .split('.')
        .next()
        .unwrap_or(part)
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn sensitive_name(part: &str) -> bool {
    let name = part.to_ascii_lowercase();
    if name.starts_with('.') {
        return !matches!(
            name.as_str(),
            ".github" | ".gitignore" | ".env.example"
        );
    }
    let stem = name.split('.').next().unwrap_or(&name);
    matches!(
        stem,
        "env"
            | "credential"
            | "credentials"
            | "secret"
            | "secrets"
            | "passwd"
            | "shadow"
            | "kubeconfig"
            | "authorized_keys"
            | "known_hosts"
            | "service-account"
            | "service_account"
            | "private_key"
    ) || [
        "id_rsa",
        "id_ed25519",
        "id_ecdsa",
        "id_dsa",
        "client_secret_",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
        || [
            ".env",
            ".pem",
            ".key",
            ".p12",
            ".pfx",
            ".jks",
            ".keystore",
            ".kdbx",
        ]
        .iter()
        .any(|suffix| name.ends_with(suffix))
}

/// Эвристика, не DLP: произвольный, закодированный или разбитый секрет может пройти,
/// а пример ключа или присваивание-заглушка могут быть отклонены. Нужен ручной отбор.
#[cfg(any(target_os = "linux", test))]
fn validate_text(text: &str) -> Result<()> {
    ensure!(
        !text.chars().any(|c| c.is_control()
            && !matches!(c, '\t' | '\r' | '\n')),
        "Управляющие символы или двоичные данные"
    );
    let lower = text.to_ascii_lowercase();
    ensure!(
        !lower.lines().any(|line| {
            line.contains("putty-user-key-file-")
                || (line.contains("-----begin ")
                    && line.contains("private key")
                    && line.contains("-----"))
                || secret_assignment(line)
        }) && !lower
            .split(|c: char| !c.is_ascii_alphanumeric()
                && !matches!(c, '_' | '-'))
            .any(|token| [
                "ghp_",
                "gho_",
                "ghu_",
                "ghs_",
                "ghr_",
                "github_pat_",
                "glpat-",
                "xoxb-",
                "xoxp-",
                "sk-",
                "aiza"
            ]
            .iter()
            .any(|prefix| token.starts_with(prefix)
                && token.len() >= prefix.len() + 16)
                || (token.len() == 20
                    && (token.starts_with("akia")
                        || token.starts_with("asia")))),
        "Обнаружены признаки закрытого ключа или учётных данных"
    );
    Ok(())
}

#[cfg(any(target_os = "linux", test))]
fn secret_assignment(line: &str) -> bool {
    let Some((key, value)) = line.split_once(['=', ':'])
    else {
        return false;
    };
    let key = key.trim();
    let key = key
        .strip_prefix("export ")
        .unwrap_or(key)
        .trim_matches(['\'', '"']);
    if !key
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return false;
    }
    let value = value
        .trim()
        .trim_end_matches([',', ';'])
        .trim_end()
        .trim_matches(['\'', '"']);
    !value.is_empty()
        && (matches!(
            key,
            "password"
                | "passwd"
                | "api_key"
                | "apikey"
                | "private_key"
                | "access_token"
                | "auth_token"
                | "client_secret"
                | "secret_access_key"
        ) || [
            "_password",
            "_api_key",
            "_access_token",
            "_auth_token",
            "_client_secret",
            "_private_key",
            "_secret_access_key",
        ]
        .iter()
        .any(|suffix| key.ends_with(suffix)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;
    #[cfg(unix)]
    use std::{
        ffi::CString,
        io,
        os::unix::{
            ffi::OsStrExt,
            fs::{PermissionsExt, symlink},
            net::UnixListener,
        },
    };

    fn paths(files: &[&str]) -> Vec<String> {
        files.iter().map(|name| (*name).into()).collect()
    }

    fn proposal(
        path: &str,
        content: Option<&str>,
    ) -> Proposal {
        Proposal {
            path: path.into(),
            content: content.map(str::to_owned),
        }
    }

    #[test]
    fn copies_only_selected_files_and_never_applies_changes()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let base = root.path();
        fs::create_dir(base.join("src"))?;
        fs::write(
            base.join("src/selected.txt"),
            "исходник\n",
        )?;
        fs::write(base.join("remove.txt"), "keep me")?;
        fs::write(base.join("unchanged.txt"), "same")?;
        fs::write(base.join("ignored.txt"), "excluded")?;
        let file = fs::OpenOptions::new()
            .write(true)
            .open(base.join("src/selected.txt"))?;
        file.set_times(
            fs::FileTimes::new()
                .set_accessed(SystemTime::UNIX_EPOCH),
        )?;
        let allowed = paths(&[
            "src/selected.txt",
            "remove.txt",
            "unchanged.txt",
        ]);
        let snapshot = Snapshot::new(base, &allowed)?;
        #[cfg(unix)]
        assert_eq!(
            fs::metadata(snapshot.path())?
                .permissions()
                .mode()
                & 0o077,
            0
        );
        assert_eq!(snapshot.files(), allowed);
        assert_eq!(
            fs::read_to_string(
                snapshot.path().join("src/selected.txt")
            )?,
            "исходник\n"
        );
        assert!(
            !snapshot.path().join("ignored.txt").exists()
        );

        // Подмена копии не меняет доверенный before.
        fs::write(
            snapshot.path().join("src/selected.txt"),
            "untrusted",
        )?;
        let changes = snapshot.collect(
            base,
            vec![
                proposal(
                    "src/selected.txt",
                    Some("edited"),
                ),
                proposal("remove.txt", None),
                proposal("src/new.txt", Some("")),
                proposal("unchanged.txt", Some("same")),
            ],
        )?;
        assert_eq!(changes.len(), 3);
        assert!(changes.iter().all(|c| !c.conflict));
        assert_eq!(
            changes[0].before.as_deref(),
            Some("исходник\n")
        );
        assert_eq!(
            changes[0].after.as_deref(),
            Some("edited")
        );
        assert_eq!(
            changes[1].before.as_deref(),
            Some("keep me")
        );
        assert_eq!(changes[1].after, None);
        assert_eq!(changes[2].before, None);
        assert_eq!(changes[2].after.as_deref(), Some(""));
        #[cfg(unix)]
        assert_eq!(
            file.metadata()?.accessed()?,
            SystemTime::UNIX_EPOCH
        );
        assert_eq!(
            fs::read_to_string(
                base.join("src/selected.txt")
            )?,
            "исходник\n"
        );
        assert_eq!(
            fs::read_to_string(base.join("remove.txt"))?,
            "keep me"
        );
        assert!(!base.join("src/new.txt").exists());
        let scratch = snapshot.path().to_owned();
        drop(snapshot);
        assert!(!scratch.exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejects_traversal_and_all_project_symlinks()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let outside = tempfile::tempdir()?;
        fs::write(
            outside.path().join("note.txt"),
            "outside",
        )?;
        fs::write(root.path().join("real.txt"), "inside")?;
        symlink(
            outside.path(),
            root.path().join("external"),
        )?;
        symlink("real.txt", root.path().join("local.txt"))?;
        symlink(
            "missing",
            root.path().join("dangling.txt"),
        )?;
        for path in [
            "external/note.txt",
            "local.txt",
            "dangling.txt",
            "../real.txt",
            "/real.txt",
            "./real.txt",
            "external//note.txt",
            "real.txt/",
            "a\\real.txt",
            "x\0y",
        ] {
            assert!(
                Snapshot::new(root.path(), &paths(&[path]))
                    .is_err(),
                "{path:?}"
            );
        }
        assert!(
            Snapshot::new(
                &outside.path().join("alias"),
                &[]
            )
            .is_err()
        );
        symlink(root.path(), outside.path().join("alias"))?;
        assert!(
            Snapshot::new(
                &outside.path().join("alias"),
                &paths(&["real.txt"])
            )
            .is_err()
        );
        let snapshot = Snapshot::new(root.path(), &[])?;
        let changes = snapshot.collect(
            root.path(),
            vec![
                proposal("external/new.txt", Some("x")),
                proposal("dangling.txt", Some("x")),
            ],
        )?;
        assert!(changes.iter().all(|c| c.conflict));
        assert!(
            snapshot
                .collect(
                    root.path(),
                    vec![proposal("../escape", Some("x"))]
                )
                .is_err()
        );
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn rejects_crossing_into_procfs_from_root() -> Result<()>
    {
        let root = ProjectRoot::new(Path::new("/"))?;
        let err = root
            .resolve("proc", 0)
            .expect_err("procfs is a submount");
        assert_eq!(err.raw_os_error(), Some(libc::EXDEV));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejects_fifo_socket_and_both_hardlink_names()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let fifo = CString::new(
            root.path().join("fifo").as_os_str().as_bytes(),
        )?;
        // SAFETY: fifo is a NUL-terminated path in the test's private directory.
        if unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }
            != 0
        {
            return Err(io::Error::last_os_error().into());
        }
        let _socket =
            UnixListener::bind(root.path().join("socket"))?;
        fs::write(root.path().join("original"), "text")?;
        fs::hard_link(
            root.path().join("original"),
            root.path().join("hardlink"),
        )?;
        for path in
            ["fifo", "socket", "original", "hardlink"]
        {
            assert!(
                Snapshot::new(root.path(), &paths(&[path]))
                    .is_err(),
                "{path:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn rejects_secret_names_and_markers_and_binary_data()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        fs::create_dir(root.path().join("secrets"))?;
        for (path, data) in [
            (".env", b"anything".as_slice()),
            ("secrets/file.txt", b"anything"),
            ("cert.PEM", b"anything"),
            ("id_ed25519.pub", b"anything"),
            (
                "normal.txt",
                b"-----BEGIN OPENSSH PRIVATE KEY-----\n",
            ),
            (
                "fake-config.txt",
                b"export AWS_SECRET_ACCESS_KEY=test-only",
            ),
            ("token.txt", b"ghp_0123456789abcdefghij"),
            ("nul.txt", b"text\0"),
            ("binary.txt", b"\x02\x03"),
            ("nonutf8", b"\xff"),
        ] {
            fs::write(root.path().join(path), data)?;
            assert!(
                Snapshot::new(root.path(), &paths(&[path]))
                    .is_err(),
                "{path:?}"
            );
        }
        fs::write(
            root.path().join(".env.example"),
            "API_KEY=\n",
        )?;
        let snapshot = Snapshot::new(
            root.path(),
            &paths(&[".env.example"]),
        )?;
        for (path, content) in [
            (".env", "x"),
            ("safe.txt", "-----BEGIN PRIVATE KEY-----"),
            ("binary.txt", "abc\0"),
        ] {
            assert!(
                snapshot
                    .collect(
                        root.path(),
                        vec![proposal(path, Some(content))]
                    )
                    .is_err()
            );
        }
        Ok(())
    }

    #[test]
    fn reports_external_edits_and_replacements_without_exposing_them()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let base = root.path();
        fs::write(base.join("edited.txt"), "base")?;
        fs::write(base.join("replaced.txt"), "base")?;
        fs::write(base.join("deleted.txt"), "base")?;
        fs::write(
            base.join("excluded.txt"),
            "not selected",
        )?;
        let snapshot = Snapshot::new(
            base,
            &paths(&[
                "edited.txt",
                "replaced.txt",
                "deleted.txt",
            ]),
        )?;
        fs::write(base.join("edited.txt"), "edit")?;
        fs::write(base.join("appeared.txt"), "external")?;
        fs::write(base.join("temporary.txt"), "base")?;
        fs::rename(
            base.join("temporary.txt"),
            base.join("replaced.txt"),
        )?;
        fs::remove_file(base.join("deleted.txt"))?;
        let changes = snapshot.collect(
            base,
            vec![
                proposal("edited.txt", Some("updated")),
                proposal("replaced.txt", None),
                proposal("deleted.txt", Some("updated")),
                proposal("appeared.txt", Some("new")),
                proposal("excluded.txt", Some("new")),
                proposal("missing/subdir.txt", Some("new")),
            ],
        )?;
        assert_eq!(changes.len(), 6);
        assert!(changes.iter().all(|c| c.conflict));
        assert!(
            changes[..3]
                .iter()
                .all(
                    |c| c.before.as_deref() == Some("base")
                )
        );
        assert!(
            changes[3..].iter().all(|c| c.before.is_none())
        );
        assert_eq!(
            fs::read_to_string(base.join("edited.txt"))?,
            "edit"
        );
        assert_eq!(
            fs::read_to_string(base.join("appeared.txt"))?,
            "external"
        );
        assert!(
            snapshot
                .collect(
                    base,
                    vec![proposal("excluded.txt", None)]
                )
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn rejects_replaced_project_root() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("root");
        fs::create_dir(&root)?;
        let snapshot = Snapshot::new(&root, &[])?;
        fs::rename(&root, temp.path().join("old-root"))?;
        fs::create_dir(&root)?;
        assert!(
            snapshot
                .collect(
                    &root,
                    vec![proposal("new.txt", Some("x"))]
                )
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn enforces_file_count_size_and_total_in_both_directions()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let base = root.path();
        let max = "a".repeat(MAX_FILE);
        let too_large = "a".repeat(MAX_FILE + 1);
        fs::write(base.join("large"), &too_large)?;
        assert!(
            Snapshot::new(base, &paths(&["large"]))
                .is_err()
        );
        let names = (0..9)
            .map(|i| format!("file-{i}"))
            .collect::<Vec<_>>();
        for name in &names {
            fs::write(base.join(name), &max)?;
        }
        assert!(Snapshot::new(base, &names).is_err());
        assert!(Snapshot::new(base, &names[..8]).is_ok());
        assert!(
            Snapshot::new(
                base,
                &paths(&["file-0", "file-0"])
            )
            .is_err()
        );
        assert!(
            Snapshot::new(
                base,
                &vec![String::new(); MAX_FILES + 1]
            )
            .is_err()
        );
        let snapshot = Snapshot::new(base, &[])?;
        assert!(
            snapshot
                .collect(
                    base,
                    vec![proposal("new", Some(&too_large))]
                )
                .is_err()
        );
        assert!(
            snapshot
                .collect(
                    base,
                    names
                        .iter()
                        .map(|p| proposal(p, Some(&max)))
                        .collect()
                )
                .is_err()
        );
        assert!(
            snapshot
                .collect(
                    base,
                    (0..=MAX_FILES)
                        .map(|i| proposal(
                            &i.to_string(),
                            Some("")
                        ))
                        .collect()
                )
                .is_err()
        );
        assert!(
            snapshot
                .collect(
                    base,
                    vec![
                        proposal("new", Some("a")),
                        proposal("new", Some("b"))
                    ]
                )
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn proposal_requires_explicit_null_for_deletion()
    -> Result<()> {
        assert!(
            serde_json::from_str::<Proposal>(
                r#"{"path":"file.txt"}"#
            )
            .is_err()
        );
        let deletion: Proposal = serde_json::from_str(
            r#"{"path":"file.txt","content":null}"#,
        )?;
        assert!(deletion.content.is_none());
        Ok(())
    }
}
