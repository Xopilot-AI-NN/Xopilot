use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use super::db::Store;

const LIFETIME: Duration = Duration::from_secs(300);
pub(crate) const DEVICE_CONTROL_SETTING: &str =
    "device_control_enabled";

pub(crate) fn allowed(owner: &Store) -> Result<bool> {
    owner.with(|db| {
        Ok(db.get_setting(DEVICE_CONTROL_SETTING)?.map_or(
            !cfg!(target_os = "android"),
            |value| value == "true",
        ))
    })
}

#[cfg(not(target_os = "android"))]
pub(crate) fn revoke(owner: &Store) {
    let active =
        current().lock().ok().and_then(|current| {
            current
                .as_ref()
                .filter(|session| {
                    session.0.owner.same_database(owner)
                })
                .cloned()
        });
    if let Some(active) = active {
        active.stop();
    }
}
#[cfg(all(target_os = "linux", feature = "desktop"))]
const ACTION_LIMIT: Duration = Duration::from_secs(8);
#[cfg(all(target_os = "linux", feature = "desktop"))]
const OUTPUT_LIMIT: usize = 8192;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    Location,
    List,
    Size,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    command: Command,
}

#[derive(Clone)]
pub struct Session(Arc<Grant>);

// libc inode widths vary by Linux ABI. Compare in MetadataExt's lossless units.
#[cfg(all(target_os = "linux", feature = "desktop"))]
fn directory_identity(
    device: impl Into<u64>,
    inode: impl Into<u64>,
) -> (u64, u64) {
    (device.into(), inode.into())
}

struct Grant {
    owner: Store,
    chat: i64,
    root: PathBuf,
    #[cfg(all(target_os = "linux", feature = "desktop"))]
    identity: (u64, u64),
    deadline: Instant,
    stop: CancellationToken,
    running: Semaphore,
    journal: Mutex<VecDeque<String>>,
}

static CURRENT: OnceLock<Mutex<Option<Session>>> =
    OnceLock::new();
fn current() -> &'static Mutex<Option<Session>> {
    CURRENT.get_or_init(Default::default)
}

impl Session {
    pub fn begin(
        owner: Store,
        chat: i64,
        root: &Path,
    ) -> Result<Self> {
        Self::begin_checked(owner, chat, root, None)
    }

    pub fn renew(&self) -> Result<Self> {
        Self::begin_checked(
            self.0.owner.clone(),
            self.0.chat,
            &self.0.root,
            Some(self),
        )
    }

    fn begin_checked(
        owner: Store,
        chat: i64,
        root: &Path,
        previous: Option<&Self>,
    ) -> Result<Self> {
        ensure!(
            allowed(&owner)?,
            "Разрешите управление устройством в настройках конфиденциальности"
        );
        ensure!(
            cfg!(all(
                target_os = "linux",
                feature = "desktop"
            )),
            "Режим команд доступен только на Linux Desktop"
        );
        ensure!(
            Path::new("/usr/bin/bwrap").is_file(),
            "Для режима команд нужен Bubblewrap (/usr/bin/bwrap)"
        );
        ensure!(
            root.is_absolute(),
            "Укажите абсолютный путь к папке"
        );
        let root = root.canonicalize().context(
            "Не удалось открыть выбранную папку",
        )?;
        ensure!(
            root.is_dir() && root.parent().is_some(),
            "Выберите папку, а не файл или корень системы"
        );
        for forbidden in [
            "/proc", "/sys", "/dev", "/run", "/etc",
            "/boot",
        ] {
            let forbidden = Path::new(forbidden);
            ensure!(
                !root.starts_with(forbidden)
                    && !forbidden.starts_with(&root),
                "Выберите несистемную папку"
            );
        }
        #[cfg(all(
            target_os = "linux",
            feature = "desktop"
        ))]
        let identity = {
            use std::os::unix::fs::MetadataExt;
            let metadata = root.metadata()?;
            directory_identity(
                metadata.dev(),
                metadata.ino(),
            )
        };
        if let Some(previous) = previous {
            ensure!(
                root == previous.0.root,
                "Папка изменилась. Выберите её заново"
            );
            #[cfg(all(
                target_os = "linux",
                feature = "desktop"
            ))]
            ensure!(
                identity == previous.0.identity,
                "Папка заменена. Подтвердите её заново"
            );
        }
        let session = Self(Arc::new(Grant {
            owner,
            chat,
            root,
            #[cfg(all(
                target_os = "linux",
                feature = "desktop"
            ))]
            identity,
            deadline: Instant::now() + LIFETIME,
            stop: CancellationToken::new(),
            running: Semaphore::new(1),
            journal: Mutex::new(
                previous
                    .map(|grant| grant.log().into())
                    .unwrap_or_default(),
            ),
        }));
        let mut slot = current().lock().map_err(|_| {
            anyhow::anyhow!("Хранилище сессии недоступно")
        })?;
        ensure!(
            slot.as_ref()
                .is_none_or(|previous| !previous.active()),
            "Сначала остановите активную сессию ПК"
        );
        *slot = Some(session.clone());
        session.note("Разрешена работа с выбранной папкой в течение 5 минут");
        Ok(session)
    }

    pub fn active(&self) -> bool {
        !self.0.stop.is_cancelled()
            && Instant::now() < self.0.deadline
    }
    pub fn matches(
        &self,
        owner: &Store,
        chat: i64,
    ) -> bool {
        self.0.chat == chat
            && self.0.owner.same_database(owner)
    }
    pub fn stop(&self) {
        if !self.0.stop.is_cancelled() {
            self.0.stop.cancel();
            self.note("Права отозваны");
        }
        if let Ok(mut slot) = current().lock()
            && slot.as_ref().is_some_and(|session| {
                Arc::ptr_eq(&session.0, &self.0)
            })
        {
            *slot = None;
        }
    }
    pub fn root(&self) -> &Path {
        &self.0.root
    }
    pub fn log(&self) -> Vec<String> {
        self.0
            .journal
            .lock()
            .map(|log| log.iter().cloned().collect())
            .unwrap_or_default()
    }
    fn note(&self, item: impl Into<String>) {
        if let Ok(mut log) = self.0.journal.lock() {
            if log.len() == 24 {
                log.pop_front();
            }
            log.push_back(item.into());
        }
    }

    async fn proposal(
        &self,
        value: &serde_json::Value,
        cancelled: &CancellationToken,
    ) -> Result<String> {
        let result = async {
            ensure!(self.active() && !cancelled.is_cancelled(), "Права сессии ПК отозваны или истекли");
            let command: Proposal = serde_json::from_value(value.clone()).context("Действие вне выданных прав: разрешены только location, list и size, без аргументов")?;
            let _slot = self.0.running.try_acquire().context("Другая команда уже выполняется")?;
            let name = format!("{:?}", command.command);
            self.note(format!("Начато: {name}"));
            let output = self.execute(command.command, cancelled).await?;
            self.note(format!("Завершено: {name}"));
            Ok(output)
        }.await;
        if let Err(ref cause) = result {
            self.note(format!("Отклонено: {cause}"));
        }
        result
    }

    async fn execute(
        &self,
        command: Command,
        cancelled: &CancellationToken,
    ) -> Result<String> {
        #[cfg(not(all(
            target_os = "linux",
            feature = "desktop"
        )))]
        {
            let _ = (command, cancelled);
            anyhow::bail!(
                "Команды недоступны на этой платформе"
            );
        }
        #[cfg(all(
            target_os = "linux",
            feature = "desktop"
        ))]
        {
            use std::process::Stdio;
            use tokio::{
                io::AsyncReadExt,
                process::Command as Process,
            };
            let (program, args): (&str, &[&str]) =
                match command {
                    Command::Location => {
                        ("/usr/bin/pwd", &["-P"])
                    }
                    Command::List => (
                        "/usr/bin/ls",
                        &[
                            "-1",
                            "--quoting-style=escape",
                            "--",
                            ".",
                        ],
                    ),
                    Command::Size => (
                        "/usr/bin/du",
                        &["-shx", "--", "."],
                    ),
                };
            let limit = ACTION_LIMIT.min(
                self.0.deadline.saturating_duration_since(
                    Instant::now(),
                ),
            );
            ensure!(
                !limit.is_zero()
                    && self.active()
                    && !cancelled.is_cancelled(),
                "Права отозваны"
            );
            let mut process =
                Process::new("/usr/bin/bwrap");
            process
                .args([
                    "--unshare-all",
                    "--new-session",
                    "--die-with-parent",
                    "--cap-drop",
                    "ALL",
                    "--clearenv",
                    "--ro-bind",
                    "/usr",
                    "/usr",
                    "--ro-bind-try",
                    "/lib",
                    "/lib",
                    "--ro-bind-try",
                    "/lib64",
                    "/lib64",
                    "--dev",
                    "/dev",
                    "--ro-bind",
                    ".",
                    "/workspace",
                    "--chdir",
                    "/workspace",
                    "--",
                    program,
                ])
                .args(args)
                .current_dir(&self.0.root)
                .env_clear()
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            let identity = self.0.identity;
            // chdir has already pinned the directory. Verify it before Bubblewrap binds `.`.
            unsafe {
                process.pre_exec(move || {
                let mut metadata = std::mem::MaybeUninit::<libc::stat>::uninit();
                if libc::stat(c".".as_ptr(), metadata.as_mut_ptr()) != 0 { return Err(std::io::Error::last_os_error()); }
                let metadata = metadata.assume_init();
                if directory_identity(metadata.st_dev, metadata.st_ino) != identity { return Err(std::io::Error::from_raw_os_error(libc::EACCES)); }
                Ok(())
            });
            }
            let mut child = process.spawn().context("Не удалось запустить изолированный исполнитель: проверьте Bubblewrap и выбранную папку")?;
            let mut stdout = child
                .stdout
                .take()
                .context("Нет stdout")?
                .take((OUTPUT_LIMIT + 1) as u64);
            let mut stderr = child
                .stderr
                .take()
                .context("Нет stderr")?
                .take((OUTPUT_LIMIT + 1) as u64);
            let (mut output, mut error) =
                (Vec::new(), Vec::new());
            let result = tokio::select! { biased;
                _ = self.0.stop.cancelled() => None,
                _ = cancelled.cancelled() => None,
                result = tokio::time::timeout(limit, async {
                    tokio::try_join!(stdout.read_to_end(&mut output), stderr.read_to_end(&mut error), child.wait())
                }) => Some(result),
            };
            let status = match result {
                Some(Ok(Ok((_, _, status)))) => status,
                _ => {
                    let _ = child.kill().await;
                    anyhow::bail!(
                        "Команда остановлена или достигла лимита времени"
                    );
                }
            };
            ensure!(
                self.active() && !cancelled.is_cancelled(),
                "Права отозваны"
            );
            ensure!(
                status.success(),
                "Изолированная команда завершилась ошибкой: {}",
                String::from_utf8_lossy(
                    &error[..error.len().min(512)]
                )
                .trim()
            );
            let mut text = String::from_utf8_lossy(
                &output[..output.len().min(OUTPUT_LIMIT)],
            )
            .into_owned();
            if output.len() > OUTPUT_LIMIT {
                text.push_str("\n[вывод усечён]");
            }
            Ok(text)
        }
    }
}

pub fn find(owner: &Store, chat: i64) -> Option<Session> {
    current()
        .lock()
        .ok()?
        .as_ref()
        .filter(|session| {
            session.active() && session.matches(owner, chat)
        })
        .cloned()
}

/// Возвращает модели только квитанцию; вывод и ошибки процесса остаются локальными.
pub(super) async fn run_action(
    owner: &Store,
    chat: i64,
    arguments: &serde_json::Value,
    token: &CancellationToken,
) -> Result<&'static str> {
    let session = find(owner, chat).context("Управление компьютером выключено или разрешение истекло")?;
    let output = session.proposal(arguments, token).await
        .map_err(|_| anyhow::anyhow!("Команда ПК отклонена или прервана. Подробности в локальном журнале"))?;
    ensure!(
        session.active() && !token.is_cancelled(),
        "Права отозваны"
    );
    if !output.trim().is_empty() {
        session.note(output);
    }
    Ok(
        "Команда ПК выполнена. Вывод доступен только в локальном журнале сессии.",
    )
}

#[cfg(not(target_os = "android"))]
pub(super) fn open_app(
    target: &str,
) -> Result<serde_json::Value> {
    let target = target.trim();
    ensure!(
        !target.is_empty()
            && target.chars().count() <= 150
            && !target.chars().any(char::is_control)
            && !target.starts_with('-'),
        "Укажите корректное имя или исполняемый файл приложения"
    );
    #[cfg(all(target_os = "linux", feature = "desktop"))]
    {
        use std::process::{Command as StdCommand, Stdio};
        let needle = target.to_lowercase();
        let desktop_dirs = [
            std::env::var_os("HOME").map(|h| {
                PathBuf::from(h)
                    .join(".local/share/applications")
            }),
            Some(PathBuf::from(
                "/usr/local/share/applications",
            )),
            Some(PathBuf::from("/usr/share/applications")),
        ];
        let mut matched_desktop: Option<String> = None;
        for dir in desktop_dirs.into_iter().flatten() {
            let Ok(entries) = std::fs::read_dir(&dir)
            else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str())
                    != Some("desktop")
                {
                    continue;
                }
                let Some(stem) = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                else {
                    continue;
                };
                let stem_lower = stem.to_lowercase();
                if stem_lower == needle
                    || stem_lower.contains(&needle)
                {
                    matched_desktop = Some(stem.to_owned());
                    break;
                }
                if let Ok(content) =
                    std::fs::read_to_string(&path)
                {
                    let is_match =
                        content.lines().any(|line| {
                            line.strip_prefix("Name=")
                                .or_else(|| {
                                    line.strip_prefix(
                                        "GenericName=",
                                    )
                                })
                                .is_some_and(|v| {
                                    v.to_lowercase()
                                        .contains(&needle)
                                })
                        });
                    if is_match {
                        matched_desktop =
                            Some(stem.to_owned());
                        break;
                    }
                }
            }
            if matched_desktop.is_some() {
                break;
            }
        }
        if let Some(desktop_id) = matched_desktop {
            let status = StdCommand::new("gtk-launch")
                .arg(&desktop_id)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .context("Не удалось запустить приложение через gtk-launch")?;
            let _ = status;
            return Ok(serde_json::json!({
                "target": target,
                "desktop_id": desktop_id,
                "status": "launched",
            }));
        }
        let candidate = std::env::var_os("PATH")
            .and_then(|paths| {
                std::env::split_paths(&paths).find_map(
                    |dir| {
                        std::fs::read_dir(dir)
                            .ok()?
                            .flatten()
                            .find_map(|entry| {
                                let name =
                                    entry.file_name();
                                let s = name.to_str()?;
                                (s.eq_ignore_ascii_case(
                                    target,
                                ) && entry
                                    .path()
                                    .is_file())
                                .then(|| entry.path())
                            })
                    },
                )
            })
            .unwrap_or_else(|| PathBuf::from(target));
        let child = StdCommand::new(&candidate)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("Приложение «{target}» не найдено или не удалось запустить"))?;
        let _ = child;
        Ok(serde_json::json!({
            "target": target,
            "status": "launched",
        }))
    }
    #[cfg(not(all(
        target_os = "linux",
        feature = "desktop"
    )))]
    {
        let _ = target;
        anyhow::bail!(
            "Запуск приложений на этой платформе пока не поддерживается"
        )
    }
}

#[cfg(not(target_os = "android"))]
pub(super) async fn run_command(
    command: &str,
    cwd: Option<&Path>,
    token: &CancellationToken,
) -> Result<serde_json::Value> {
    let command = command.trim();
    ensure!(
        !command.is_empty() && command.len() <= 4096,
        "Укажите непустую команду длиной до 4096 байт"
    );
    #[cfg(all(target_os = "linux", feature = "desktop"))]
    {
        use std::process::Stdio;
        use tokio::{
            io::AsyncReadExt, process::Command as Process,
        };
        const CMD_OUTPUT_LIMIT: usize = 16 * 1024;
        let workdir = match cwd {
            Some(path) => {
                ensure!(
                    path.is_dir(),
                    "Рабочая папка не существует"
                );
                path.to_path_buf()
            }
            None => std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_dir())
                .unwrap_or_else(|| PathBuf::from("/")),
        };
        let mut process = Process::new("/bin/sh");
        process
            .args(["-c", command])
            .current_dir(&workdir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = process
            .spawn()
            .context("Не удалось запустить /bin/sh")?;
        let mut stdout = child
            .stdout
            .take()
            .context("Нет stdout")?
            .take((CMD_OUTPUT_LIMIT + 1) as u64);
        let mut stderr = child
            .stderr
            .take()
            .context("Нет stderr")?
            .take((CMD_OUTPUT_LIMIT + 1) as u64);
        let (mut out_buf, mut err_buf) =
            (Vec::new(), Vec::new());
        let outcome = tokio::select! { biased;
            _ = token.cancelled() => None,
            res = tokio::time::timeout(Duration::from_secs(30), async {
                tokio::try_join!(stdout.read_to_end(&mut out_buf), stderr.read_to_end(&mut err_buf), child.wait())
            }) => Some(res),
        };
        let status = match outcome {
            Some(Ok(Ok((_, _, status)))) => status,
            Some(Ok(Err(error))) => {
                return Err(error.into());
            }
            Some(Err(_)) => {
                let _ = child.kill().await;
                anyhow::bail!(
                    "Команда превысила лимит времени (30 с) и была остановлена"
                );
            }
            None => {
                let _ = child.kill().await;
                anyhow::bail!(
                    "Команда отменена пользователем"
                );
            }
        };
        let mut out = String::from_utf8_lossy(
            &out_buf[..out_buf.len().min(CMD_OUTPUT_LIMIT)],
        )
        .into_owned();
        if out_buf.len() > CMD_OUTPUT_LIMIT {
            out.push_str("\n[вывод усечён]");
        }
        let mut err = String::from_utf8_lossy(
            &err_buf[..err_buf.len().min(CMD_OUTPUT_LIMIT)],
        )
        .into_owned();
        if err_buf.len() > CMD_OUTPUT_LIMIT {
            err.push_str("\n[вывод усечён]");
        }
        Ok(serde_json::json!({
            "exit_code": status.code(),
            "success": status.success(),
            "cwd": workdir.display().to_string(),
            "stdout": out,
            "stderr": err,
        }))
    }
    #[cfg(not(all(
        target_os = "linux",
        feature = "desktop"
    )))]
    {
        let _ = (cwd, token);
        anyhow::bail!(
            "Выполнение команд на этой платформе пока не поддерживается"
        )
    }
}

#[cfg(all(test, target_os = "linux", feature = "desktop"))]
async fn call(
    owner: &Store,
    chat: i64,
    value: &serde_json::Value,
    cancelled: &CancellationToken,
) -> Result<String> {
    find(owner, chat)
        .context(
            "Для этого чата нет действующей сессии ПК",
        )?
        .proposal(value, cancelled)
        .await
}

#[cfg(all(test, target_os = "linux", feature = "desktop"))]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn allows_fixed_read_command_and_revokes_grant()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let owner = Store::new(
            advanced_xopilot::db::Database::open(
                &root.path().join("scope.db"),
                "session-fixture",
            )?,
        );
        let other = Store::new(
            advanced_xopilot::db::Database::open(
                &root.path().join("other.db"),
                "other-fixture",
            )?,
        );
        let workspace = root.path().join("project");
        std::fs::create_dir(&workspace)?;
        std::fs::write(
            workspace.join("visible.txt"),
            b"ok",
        )?;
        let grant =
            Session::begin(owner.clone(), 42, &workspace)?;
        let token = CancellationToken::new();
        let available = call(
            &owner,
            42,
            &json!({"command":"list"}),
            &token,
        )
        .await;
        assert!(available?.contains("visible.txt"));
        let receipt = run_action(
            &owner,
            42,
            &json!({"command":"list"}),
            &token,
        )
        .await?;
        assert!(!receipt.contains("visible.txt"));
        assert!(
            grant
                .log()
                .iter()
                .any(|entry| entry.contains("visible.txt"))
        );
        for denied in [
            json!({"command":"rm"}),
            json!({"command":"list","path":"/etc"}),
        ] {
            assert!(
                call(&owner, 42, &denied, &token)
                    .await
                    .is_err()
            );
        }
        assert!(
            call(
                &other,
                42,
                &json!({"command":"list"}),
                &token
            )
            .await
            .is_err()
        );
        assert!(
            call(
                &owner,
                43,
                &json!({"command":"list"}),
                &token
            )
            .await
            .is_err()
        );
        std::fs::rename(
            &workspace,
            root.path().join("original"),
        )?;
        std::fs::create_dir(&workspace)?;
        std::fs::write(
            workspace.join("substitute.txt"),
            b"wrong folder",
        )?;
        assert!(
            call(
                &owner,
                42,
                &json!({"command":"list"}),
                &token
            )
            .await
            .is_err()
        );
        grant.stop();
        assert!(
            call(
                &owner,
                42,
                &json!({"command":"list"}),
                &token
            )
            .await
            .is_err()
        );
        assert!(
            grant
                .log()
                .last()
                .unwrap()
                .contains("отозваны")
        );
        assert!(
            grant.renew().is_err(),
            "Подменённую папку нужно подтвердить снова"
        );
        Ok(())
    }
}
