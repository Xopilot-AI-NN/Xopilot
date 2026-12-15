//! Отслеживание изменений выбранных путей проекта.
#![cfg(any(target_os = "linux", target_os = "windows"))]

#[cfg(target_os = "linux")]
pub(crate) use linux::watch;

#[cfg(target_os = "windows")]
pub(crate) async fn watch(
    _root: std::path::PathBuf,
    _files: Vec<String>,
    _events: tokio::sync::watch::Sender<u64>,
) -> anyhow::Result<()> {
    anyhow::bail!(
        "Наблюдение за изменениями каталога на Windows будет подключено на следующем этапе"
    )
}

#[cfg(target_os = "linux")]
mod linux {

    use crate::services::{
        project_snapshot::ProjectRoot,
        workspace_document::valid_path,
    };
    use anyhow::{Context, Result, ensure};
    use std::{
        collections::{BTreeMap, HashSet},
        ffi::CString,
        fs::File,
        future::pending,
        io,
        mem::size_of,
        os::fd::{AsRawFd, FromRawFd, OwnedFd},
        path::{Path, PathBuf},
        time::Duration,
    };
    use tokio::{
        io::{Interest, unix::AsyncFd},
        sync::watch::Sender,
        time::{self, Instant, MissedTickBehavior},
    };

    const DEBOUNCE: Duration = Duration::from_millis(150);
    const HEARTBEAT: Duration = Duration::from_secs(10);
    const READ_SIZE: usize = 16 * 1024;
    const SELF_EVENTS: u32 = libc::IN_MOVE_SELF
        | libc::IN_DELETE_SELF
        | libc::IN_ATTRIB;
    const NAME_EVENTS: u32 = libc::IN_CREATE
        | libc::IN_DELETE
        | libc::IN_MOVED_FROM
        | libc::IN_MOVED_TO;
    const REARM_EVENTS: u32 = SELF_EVENTS
        | NAME_EVENTS
        | libc::IN_UNMOUNT
        | libc::IN_IGNORED;

    type Directories<'a> =
        BTreeMap<&'a str, HashSet<&'a [u8]>>;

    /// Увеличивает поколение после пакета событий, без уведомления при старте.
    /// Окно отсчитывается от первого события, чтобы непрерывная запись
    /// не откладывала сигнал бесконечно. Дроп future закрывает все fd.
    ///
    /// Heartbeat принудительно перевешивает watches и подаёт сигнал даже
    /// без inotify-событий: например, mmap, смена монтирования или
    /// недоступный watch (нет доступа либо исчерпан лимит). Пока исходный
    /// корень не доступен по заданному имени, остаётся только heartbeat:
    /// ни к переехавшему корню, ни к новому inode по старому имени не привязываемся.
    pub(crate) async fn watch(
        root: PathBuf,
        mut files: Vec<String>,
        events: Sender<u64>,
    ) -> Result<()> {
        for path in &files {
            ensure!(
                valid_path(path),
                "Некорректный путь Workbench: {path:?}"
            );
        }
        files.sort_unstable();
        files.dedup();
        let directories = directories(&files);
        let root = std::path::absolute(root)?;
        let project = ProjectRoot::new(&root)?;
        let mut watches = Watches::arm(
            &project,
            &root,
            &directories,
            &files,
        )
        .await?;
        let mut buffer = [0; READ_SIZE];
        let mut heartbeat = time::interval_at(
            Instant::now() + HEARTBEAT,
            HEARTBEAT,
        );
        heartbeat.set_missed_tick_behavior(
            MissedTickBehavior::Skip,
        );
        let mut batch: Option<(Instant, Change)> = None;

        loop {
            let change = tokio::select! {
                biased;
                _ = events.closed() => return Ok(()),
                _ = flush_at(batch.map(|(deadline, _)| deadline)) => {
                    if matches!(batch.take(), Some((_, Change::Rearm))) {
                        // Новый inotify не наследует очередь и wd ушедших inode.
                        // Сигнал после установки покрывает окно без watches.
                        drop(watches.take());
                        watches = Watches::arm(&project, &root, &directories, &files).await?;
                    }
                    events.send_modify(|generation| *generation = generation.wrapping_add(1));
                    continue;
                }
                _ = heartbeat.tick() => Change::Rearm,
                change = read_batch(watches.as_ref(), &mut buffer) => {
                    let change = change.context("Ошибка чтения inotify")?;
                    tokio::task::yield_now().await;
                    change
                }
            };
            if change != Change::None {
                let (_, queued) =
                    batch.get_or_insert_with(|| {
                        (Instant::now() + DEBOUNCE, change)
                    });
                *queued = (*queued).max(change);
            }
        }
    }

    async fn flush_at(deadline: Option<Instant>) {
        match deadline {
            Some(deadline) => {
                time::sleep_until(deadline).await
            }
            None => pending().await,
        }
    }

    // Для a/b/file нужны имена a в корне, b в a и file в a/b.
    fn directories(files: &[String]) -> Directories<'_> {
        let mut dirs =
            BTreeMap::from([("", HashSet::new())]);
        for path in files {
            let mut parent = "";
            let mut start = 0;
            for (end, _) in path.match_indices('/') {
                dirs.entry(parent)
                    .or_default()
                    .insert(&path.as_bytes()[start..end]);
                parent = &path[..end];
                start = end + 1;
            }
            dirs.entry(parent)
                .or_default()
                .insert(&path.as_bytes()[start..]);
        }
        dirs
    }

    #[derive(
        Clone, Copy, PartialEq, Eq, PartialOrd, Ord,
    )]
    enum Change {
        None,
        Content,
        Rearm,
    }

    struct Watches<'a> {
        fd: AsyncFd<OwnedFd>,
        names: HashSet<(libc::c_int, &'a [u8])>,
    }

    impl<'a> Watches<'a> {
        async fn arm(
            project: &ProjectRoot,
            root: &Path,
            directories: &Directories<'a>,
            files: &[String],
        ) -> Result<Option<Self>> {
            if project.verify_root(root).is_err() {
                return Ok(None);
            }
            // SAFETY: флаги ABI inotify_init1; при успехе получаем новый fd.
            let raw = unsafe {
                libc::inotify_init1(
                    libc::IN_NONBLOCK | libc::IN_CLOEXEC,
                )
            };
            if raw < 0 {
                return Err(io::Error::last_os_error())
                    .context("Не удалось открыть inotify");
            }
            // SAFETY: успешный inotify_init1 передал владение fd.
            let fd = unsafe { OwnedFd::from_raw_fd(raw) };
            // SAFETY: OwnedFd сохраняет тот же открытый fd до дропа AsyncFd.
            let fd = unsafe {
            AsyncFd::register_with_interest(
                fd,
                Interest::READABLE,
            )
        }
        .context(
            "Не удалось зарегистрировать inotify в Tokio",
        )?;
            let mut watches = Self {
                fd,
                names: HashSet::new(),
            };

            // Предки идут раньше потомков, чтобы заметить замену при установке.
            for (index, (&path, names)) in
                directories.iter().enumerate()
            {
                if index % 32 == 31 {
                    tokio::task::yield_now().await;
                }
                let path = if path.is_empty() {
                    "."
                } else {
                    path
                };
                if let Ok(dir) =
                    project.resolve(path, libc::O_DIRECTORY)
                    && let Some(wd) = watches.add(
                        &dir,
                        SELF_EVENTS
                            | NAME_EVENTS
                            | libc::IN_ONLYDIR,
                    )?
                {
                    watches.names.extend(
                        names
                            .iter()
                            .map(|&name| (wd, name)),
                    );
                }
            }
            for (index, path) in files.iter().enumerate() {
                if index % 32 == 31 {
                    tokio::task::yield_now().await;
                }
                if let Ok((file, _)) =
                    project.regular_file(path)
                {
                    let _ = watches.add(
                        &file,
                        SELF_EVENTS
                            | libc::IN_MODIFY
                            | libc::IN_CLOSE_WRITE,
                    )?;
                }
            }
            Ok(project
                .verify_root(root)
                .is_ok()
                .then_some(watches))
        }

        fn add(
            &self,
            target: &File,
            mask: u32,
        ) -> Result<Option<libc::c_int>> {
            // У inotify_add_watch нет варианта *at. Идём по magic link
            // доверенного procfs к живому O_PATH fd, не по имени в проекте.
            let path = CString::new(format!(
                "/proc/self/fd/{}",
                target.as_raw_fd()
            ))?;
            // SAFETY: оба fd живы; path NUL-terminated.
            let wd = unsafe {
                libc::inotify_add_watch(
                    self.fd.as_raw_fd(),
                    path.as_ptr(),
                    mask,
                )
            };
            if wd >= 0 {
                return Ok(Some(wd));
            }
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                Some(
                    libc::ENOENT
                    | libc::EACCES
                    | libc::EPERM
                    | libc::ENOSPC
                    | libc::ESTALE,
                ) => Ok(None),
                _ => Err(error).context(
                    "Не удалось установить watch inotify",
                ),
            }
        }

        fn parse(
            &self,
            mut bytes: &[u8],
        ) -> io::Result<Change> {
            const HEADER: usize =
                size_of::<libc::inotify_event>();
            let malformed = || {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Некорректная запись inotify",
                )
            };
            let mut change = Change::None;
            while !bytes.is_empty() {
                let (header, rest) = bytes
                    .split_at_checked(HEADER)
                    .ok_or_else(malformed)?;
                // SAFETY: в header ровно HEADER байт, все поля — целые числа ABI.
                let event = unsafe {
                    header
                        .as_ptr()
                        .cast::<libc::inotify_event>()
                        .read_unaligned()
                };
                let (name, rest) = rest
                    .split_at_checked(event.len as usize)
                    .ok_or_else(malformed)?;
                bytes = rest;
                if event.mask & libc::IN_Q_OVERFLOW != 0 {
                    return Ok(Change::Rearm);
                }
                let name = name
                    .split(|&byte| byte == 0)
                    .next()
                    .unwrap_or_default();
                if !name.is_empty()
                    && !self
                        .names
                        .contains(&(event.wd, name))
                {
                    continue;
                }
                if event.mask & REARM_EVENTS != 0 {
                    return Ok(Change::Rearm);
                }
                change = Change::Content;
            }
            Ok(change)
        }
    }

    async fn read_batch(
        watches: Option<&Watches<'_>>,
        buffer: &mut [u8],
    ) -> io::Result<Change> {
        let Some(watches) = watches else {
            return pending().await;
        };
        let len = watches
            .fd
            .async_io(Interest::READABLE, |fd| {
                // SAFETY: fd жив, buffer доступен для записи buffer.len() байт.
                let len = unsafe {
                    libc::read(
                        fd.as_raw_fd(),
                        buffer.as_mut_ptr().cast(),
                        buffer.len(),
                    )
                };
                match len {
                    n if n > 0 => Ok(n as usize),
                    0 => {
                        Err(io::ErrorKind::UnexpectedEof
                            .into())
                    }
                    _ => Err(io::Error::last_os_error()),
                }
            })
            .await;
        match len {
            Ok(len) => watches.parse(&buffer[..len]),
            Err(err)
                if err.kind()
                    == io::ErrorKind::Interrupted =>
            {
                Ok(Change::None)
            }
            Err(err) => Err(err),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::fs;
        use tokio::{sync::watch::Receiver, time::timeout};

        async fn scenario(
            test: impl AsyncFnOnce(PathBuf, &mut Receiver<u64>),
        ) {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join("dir/file.txt");
            fs::create_dir(path.parent().unwrap()).unwrap();
            fs::write(&path, "old").unwrap();
            let (tx, mut rx) =
                tokio::sync::watch::channel(0);
            let watcher = watch(
                root.path().to_owned(),
                vec!["dir/file.txt".into()],
                tx,
            );
            tokio::pin!(watcher);
            // Малый набор устанавливается за первый poll, без yield.
            assert!(
                futures_util::poll!(&mut watcher)
                    .is_pending()
            );
            let task = test(path, &mut rx);
            tokio::select! {
                biased;
                result = &mut watcher => panic!("watch завершился: {result:?}"),
                () = task => {},
            }
        }

        async fn changed(
            rx: &mut Receiver<u64>,
            generation: u64,
        ) {
            timeout(Duration::from_secs(3), rx.changed())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(*rx.borrow_and_update(), generation);
        }

        async fn quiet(rx: &mut Receiver<u64>) {
            assert!(
                timeout(DEBOUNCE * 2, rx.changed())
                    .await
                    .is_err()
            );
        }

        #[tokio::test]
        async fn write() {
            scenario(async |path, rx| {
                fs::write(path, "edited").unwrap();
                changed(rx, 1).await;
            })
            .await;
        }

        #[tokio::test]
        async fn atomic_rename_and_write_to_replacement() {
            scenario(async |path, rx| {
                let replacement =
                    path.with_extension("tmp");
                fs::write(&replacement, "replacement")
                    .unwrap();
                fs::rename(replacement, &path).unwrap();
                changed(rx, 1).await;
                fs::write(path, "edited again").unwrap();
                changed(rx, 2).await;
            })
            .await;
        }

        #[tokio::test]
        async fn deletion_and_recreation() {
            scenario(async |path, rx| {
                fs::remove_file(&path).unwrap();
                changed(rx, 1).await;
                fs::write(path, "recreated").unwrap();
                changed(rx, 2).await;
            })
            .await;
        }

        #[tokio::test]
        async fn moving_directory_does_not_follow_new_name()
        {
            scenario(async |path, rx| {
                let dir = path.parent().unwrap();
                let moved = dir.with_file_name("moved");
                fs::rename(dir, &moved).unwrap();
                changed(rx, 1).await;
                fs::write(
                    moved.join("file.txt"),
                    "not watched",
                )
                .unwrap();
                quiet(rx).await;
                fs::rename(moved, dir).unwrap();
                changed(rx, 2).await;
                fs::write(path, "watched again").unwrap();
                changed(rx, 3).await;
            })
            .await;
        }

        #[tokio::test]
        async fn burst_coalesces_and_other_names_are_ignored()
         {
            scenario(async |path, rx| {
                fs::write(
                    path.with_extension("tmp"),
                    "unrelated",
                )
                .unwrap();
                quiet(rx).await;
                for i in 0..1024 {
                    fs::write(&path, i.to_string())
                        .unwrap();
                }
                changed(rx, 1).await;
                quiet(rx).await;
            })
            .await;
        }

        #[tokio::test]
        async fn rejects_invalid_path() {
            let root = tempfile::tempdir().unwrap();
            let (tx, _rx) = tokio::sync::watch::channel(0);
            let err = watch(
                root.path().to_owned(),
                vec!["../outside".into()],
                tx,
            )
            .await
            .unwrap_err();
            assert!(
                err.to_string()
                    .contains("Некорректный путь")
            );
        }
    }
}
