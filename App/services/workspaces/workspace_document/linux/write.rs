// Описание: Атомарная запись и замена документов Workbench с проверкой ревизии и xattr.
use super::super::Document;
use super::super::shared::editable_text;
use super::read::read_document;
use super::tree::valid_path;
use crate::services::{
    project_inspection::MAX_FILE,
    project_snapshot::{
        ProjectRoot, fstat, is_single_regular, same_inode,
        same_version,
    },
};
use anyhow::{Context, Result, ensure};
use std::{
    ffi::{CStr, CString},
    fs::{self, File, Permissions},
    io::{self, Write},
    mem::MaybeUninit,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{FileExt, PermissionsExt},
    },
    path::Path,
};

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

pub(super) fn save_with_before_exchange(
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
    ensure!(
        same_version(&initial, &entry_stat(&dir, &name)?),
        "Файл изменился перед записью"
    );
    // Права на запись в каталог не заменяют проверку прав на сам исходник.
    let original =
        project.open_pinned(&target, libc::O_WRONLY)?;
    fs2::FileExt::try_lock_exclusive(&original).context(
        "Не удалось заблокировать файл для записи",
    )?;
    ensure_no_xattrs(&original)?;
    let mut staged =
        StagedFile::new(&project, parent, &dir)?;
    let sealed = staged.seal(&initial, draft.as_bytes())?;
    check_before_exchange(
        root, &project, path, &staged, &sealed, &initial,
        expected,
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
        let Document::Text { text, revision, .. } = saved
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

pub(super) fn check_before_exchange(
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
    let (latest, _, stat) = read_document(project, path)?;
    project.verify_root(root)?;
    ensure!(
        same_inode(
            &fstat(staged.dir)?,
            &fstat(
                &project
                    .resolve(parent, libc::O_DIRECTORY)?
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

pub(super) const RECOVERY_ENTRY: &CStr = c"displaced";

pub(super) struct StagedFile<'a> {
    dir: &'a File,
    name: CString,
    recovery: File,
    file: File,
    exchanged: bool,
}

impl<'a> StagedFile<'a> {
    pub(super) fn new(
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

    pub(super) fn seal(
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
                && same_version(&displaced, &fstat(&old)?),
            "{conflict}"
        );
        Ok(displaced)
    }

    fn recovery_is_named(&self) -> bool {
        fstat(&self.recovery).is_ok_and(|own| {
            entry_stat(self.dir, &self.name)
                .is_ok_and(|named| same_inode(&own, &named))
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
            parent
                .join(self.name.to_string_lossy().as_ref())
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
                entry_stat(&self.recovery, RECOVERY_ENTRY)
                    .is_ok_and(|named| {
                        same_inode(&own, &named)
                    })
            })
            && self.unlink_recovery_entry().is_ok()
        {
            self.remove_empty_recovery();
        }
    }
}
