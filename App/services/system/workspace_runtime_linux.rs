//! Строгий Linux backend Workspace Runtime. Оригинал проекта сюда не передаётся.
#![cfg(target_os = "linux")]

use super::{
    execution::Termination,
    execution::sandbox::{
        self, FILE_SIZE_LIMIT, cloexec_extra_fds,
    },
    project_snapshot::{Proposal, Snapshot},
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    env,
    ffi::{CString, OsStr, OsString},
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, RawFd},
        unix::{
            ffi::OsStrExt,
            fs::{
                FileExt, MetadataExt, OpenOptionsExt,
                PermissionsExt,
            },
            process::{CommandExt, ExitStatusExt},
        },
    },
    path::{Path, PathBuf},
    process::{self, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use tokio::process::Command;
use uuid::Uuid;

const SCOPE_MODE: &str = "--xopilot-workspace-scope-v1";
const WORKER_MODE: &str = "--xopilot-workspace-worker-v1";
const SYSTEMD_RUN: &str = "/usr/bin/systemd-run";
const SYSTEMCTL: &str = "/usr/bin/systemctl";
const PYTHON: &str = "/usr/bin/python3";
const WORKER: &str = "/xopilot-worker";
const WORKSPACE: &str = "/workspace";
const SNAPSHOT: &str = "/snapshot";
const REQUEST: &str = "/request.json";
const REPORT: &str = "/report";
const STATUS: &str = "/status";
const STARTED: &[u8] = b"python-exec\n";
const HEADER: &[u8] = b"xopilot-workspace-report-v1\n";
const FOOTER: &[u8] = b".\n";
const MEMORY_MIB: u64 = 512;
const TASKS: u64 = 32;
const WORKSPACE_BYTES: u64 = 32 * 1024 * 1024;
const CPU_US: &str = "100000";
const MAX_FILE: usize = 1024 * 1024;
const MAX_TOTAL: usize = 8 * MAX_FILE;
const MAX_FILES: usize = 256;
const MAX_TREE_ENTRIES: usize = 4096;
const MAX_REQUEST: usize = 2 * MAX_FILE;
const NO_LINKS: u64 =
    libc::RESOLVE_NO_SYMLINKS | libc::RESOLVE_NO_MAGICLINKS;
const BENEATH: u64 = NO_LINKS
    | libc::RESOLVE_BENEATH
    | libc::RESOLVE_NO_XDEV;
const PYTHON_BOOTSTRAP: &str = r#"
import runpy, sys
sys.argv = sys.argv[1:]
sys.path.extend(('/workspace', sys.argv[0].rsplit('/', 1)[0]))
runpy.run_path(sys.argv[0], run_name='__main__')
"#;

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    entry: String,
    args: Vec<String>,
    files: Vec<String>,
}

/// Одноразовый запуск. `Snapshot` и `Prepared` должны жить до остановки scope.
/// При отмене сначала убить/дождаться launcher, затем вызвать `stop_scope`.
pub(crate) struct Prepared {
    dir: tempfile::TempDir,
    snapshot: PathBuf,
    exe: PathBuf,
    id: Uuid,
    status: File,
    report: File,
    files: HashSet<String>,
    issued: AtomicBool,
}

impl Prepared {
    pub(crate) fn new(
        snapshot: &Snapshot,
        id: Uuid,
        entry: &str,
        args: &[String],
    ) -> Result<Self> {
        let request = Request {
            entry: entry.to_owned(),
            args: args.to_vec(),
            files: snapshot.files().to_vec(),
        };
        validate_request(&request)?;
        let dir = tempfile::Builder::new()
            .prefix("xopilot-workspace-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()?;
        let bytes = serde_json::to_vec(&request)?;
        ensure!(
            bytes.len() <= MAX_REQUEST,
            "Превышен лимит манифеста запуска"
        );
        create(&dir.path().join("request.json"))?
            .write_all(&bytes)?;
        Ok(Self {
            status: create(&dir.path().join("status"))?,
            report: create(&dir.path().join("report"))?,
            snapshot: snapshot.path().canonicalize()?,
            exe: env::current_exe()?.canonicalize()?,
            files: request.files.into_iter().collect(),
            dir,
            id,
            issued: AtomicBool::new(false),
        })
    }

    pub(crate) fn command(&self) -> Result<Command> {
        ensure!(
            Path::new(SYSTEMD_RUN).is_file(),
            "Требуется {SYSTEMD_RUN}"
        );
        let dir = self.dir.path().canonicalize()?;
        let parent = process::id();
        let mut command = user_systemd(SYSTEMD_RUN);
        command
            .args([
                "--scope",
                "--quiet",
                "--collect",
                "--expand-environment=no",
                "--property=MemorySwapMax=0",
                "--property=CPUQuota=100%",
                "--property=CPUQuotaPeriodSec=100ms",
                "--property=RuntimeMaxSec=20s",
                "--property=TimeoutStopSec=1s",
                "--property=KillMode=control-group",
                "--property=KillSignal=SIGKILL",
                "--property=Delegate=no",
            ])
            .arg(format!("--unit={}", scope_name(self.id)))
            .arg(format!(
                "--property=MemoryMax={MEMORY_MIB}M"
            ))
            .arg(format!("--property=TasksMax={TASKS}"))
            .arg("--")
            .arg(&self.exe)
            .arg(SCOPE_MODE)
            .arg(self.id.to_string())
            .arg(parent.to_string())
            .arg(dir)
            .arg(&self.snapshot)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        unsafe {
            command.pre_exec(move || {
                if libc::prctl(
                    libc::PR_SET_PDEATHSIG,
                    libc::SIGKILL,
                    0,
                    0,
                    0,
                ) == -1
                {
                    return Err(io::Error::last_os_error());
                }
                if libc::getppid() as u32 != parent {
                    return Err(
                        io::Error::from_raw_os_error(
                            libc::ESRCH,
                        ),
                    );
                }
                if libc::prctl(
                    libc::PR_SET_NO_NEW_PRIVS,
                    1,
                    0,
                    0,
                    0,
                ) == -1
                {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        ensure!(
            !self.issued.swap(true, Ordering::Relaxed),
            "Workspace Runtime уже запрошен"
        );
        Ok(command)
    }

    /// Latch: Python был успешно exec'нут (это не признак того, что он ещё жив).
    pub(crate) fn running(&self) -> bool {
        let mut bytes = [0; STARTED.len()];
        self.status.read_exact_at(&mut bytes, 0).is_ok()
            && bytes == STARTED
    }

    /// Необязательный срез счётчиков всего дерева, пока scope существует.
    pub(crate) fn counters(
        &self,
        pid: u32,
    ) -> Option<(Option<u64>, Option<u64>)> {
        if pid == 0 {
            return None;
        }
        let dir = scope_dir(
            self.id,
            Path::new(&format!("/proc/{pid}/cgroup")),
        )
        .ok()?;
        let read = |name| {
            read_string(
                open_path(
                    dir.as_raw_fd(),
                    Path::new(name),
                    libc::O_RDONLY,
                    BENEATH,
                )?,
                2048,
            )
        };
        let memory = read("memory.peak")
            .ok()
            .and_then(|value| value.trim().parse().ok());
        let cpu = read("cpu.stat").ok().and_then(|value| {
            value.lines().find_map(|line| {
                line.strip_prefix("usage_usec ")?
                    .parse()
                    .ok()
            })
        });
        Some((memory, cpu))
    }

    /// Результат Python, а не код launcher при ошибке подготовки или отчёта.
    pub(crate) fn python_end(&self) -> Option<Termination> {
        let mut bytes = [0; 24];
        let count = self
            .status
            .read_at(&mut bytes, STARTED.len() as u64)
            .ok()?;
        let line = std::str::from_utf8(&bytes[..count])
            .ok()?
            .strip_suffix('\n')?;
        let (kind, number) = line.split_once(':')?;
        let code = number.parse().ok()?;
        match kind {
            "exit" => Some(Termination::Exited(code)),
            "signal" => Some(Termination::Signaled(code)),
            _ => None,
        }
    }

    /// Вызывать после завершения launcher; результат ещё требуется передать `Snapshot::collect`.
    pub(crate) fn proposals(
        &self,
    ) -> Result<Vec<Proposal>> {
        let before = self.report.metadata()?;
        ensure!(
            before.len() <= FILE_SIZE_LIMIT as u64,
            "Отчёт слишком велик"
        );
        let mut bytes = vec![0; before.len() as usize];
        self.report.read_exact_at(&mut bytes, 0)?;
        ensure!(
            same_version(&before, &self.report.metadata()?),
            "Отчёт изменился при чтении"
        );
        parse_report(&bytes, &self.files)
    }

    pub(crate) async fn stop_scope(&self) {
        if !self.issued.load(Ordering::Relaxed) {
            return;
        }
        let unit = scope_name(self.id);
        // Нормально завершившийся --collect scope может уже отсутствовать.
        let mut command = user_systemd(SYSTEMCTL);
        command
            .args(["stop", "--", &unit])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        match tokio::time::timeout(
            Duration::from_secs(3),
            command.status(),
        )
        .await
        {
            Ok(Ok(status)) if status.success() => {}
            Ok(Ok(status)) => {
                tracing::debug!(%unit, %status, "systemctl stop не подтвердил остановку")
            }
            Ok(Err(err)) => {
                tracing::warn!(%unit, %err, "Не удалось вызвать systemctl stop")
            }
            Err(_) => {
                tracing::warn!(%unit, "Истёк срок ожидания systemctl stop")
            }
        }
    }
}

fn scope_name(id: Uuid) -> String {
    format!("xopilot-workspace-{id}.scope")
}

fn user_systemd(program: &str) -> Command {
    let mut command = Command::new(program);
    command
        .args(["--user", "--no-ask-password"])
        .env_clear()
        .env(
            "XDG_RUNTIME_DIR",
            format!("/run/user/{}", unsafe {
                libc::geteuid()
            }),
        )
        .current_dir("/")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    unsafe { command.pre_exec(cloexec_extra_fds) };
    command
}

fn create(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .read(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

/// Вызвать первым в `main`, до UI, Tokio и любой обработки пользовательских аргументов.
/// Для обычного запуска возвращается; для обоих внутренних режимов всегда завершает процесс.
pub(crate) fn worker_entry() {
    let mut args = env::args_os().skip(1);
    let Some(mode) = args.next() else { return };
    if mode != SCOPE_MODE && mode != WORKER_MODE {
        return;
    }
    let result = if mode == SCOPE_MODE {
        scope_entry(args)
    } else {
        guest_entry(args)
    };
    match result {
        Ok(code) => process::exit(code),
        Err(err) => {
            eprintln!("Workspace Runtime: {err:#}");
            process::exit(125);
        }
    }
}

fn arg(
    args: &mut impl Iterator<Item = OsString>,
) -> Result<OsString> {
    args.next()
        .context("Не хватает параметров внутреннего режима")
}

fn number<T: std::str::FromStr>(arg: &OsStr) -> Result<T> {
    arg.to_str()
        .and_then(|s| s.parse().ok())
        .context("Некорректный параметр внутреннего режима")
}

fn scope_entry(
    mut args: impl Iterator<Item = OsString>,
) -> Result<i32> {
    let id: Uuid = number(&arg(&mut args)?)?;
    let parent: libc::pid_t = number(&arg(&mut args)?)?;
    let path = PathBuf::from(arg(&mut args)?);
    let snapshot = PathBuf::from(arg(&mut args)?);
    ensure!(
        args.next().is_none(),
        "Лишние параметры scope"
    );
    ensure!(
        parent > 1 && unsafe { libc::getppid() } == parent,
        "Потерян родитель launcher"
    );
    let mut pdeath: libc::c_int = 0;
    ensure!(
        unsafe {
            libc::prctl(
                libc::PR_GET_PDEATHSIG,
                &mut pdeath,
                0,
                0,
                0,
            )
        } == 0
            && pdeath == libc::SIGKILL,
        "У launcher нет защиты при выходе родителя"
    );
    verify_scope(id).context(
        "Не подтверждены строгие лимиты cgroup v2",
    )?;

    ensure!(
        path.is_absolute() && snapshot.is_absolute(),
        "Ожидаются абсолютные пути снимка и запуска"
    );
    let dir = open_path(
        libc::AT_FDCWD,
        &path,
        libc::O_PATH | libc::O_DIRECTORY,
        NO_LINKS,
    )?;
    let meta = dir.metadata()?;
    ensure!(
        meta.uid() == unsafe { libc::geteuid() }
            && meta.mode() & 0o777 == 0o700,
        "Ожидается закрытый каталог запуска"
    );
    let request =
        control_file(&dir, "request.json", false)?;
    let report = control_file(&dir, "report", true)?;
    let status = control_file(&dir, "status", true)?;
    let root = open_path(
        libc::AT_FDCWD,
        &snapshot,
        libc::O_PATH | libc::O_DIRECTORY,
        NO_LINKS,
    )?;
    let exe = File::open("/proc/self/exe")?;
    let python = File::open(PYTHON).context(
        "Требуется системный Python /usr/bin/python3",
    )?;
    ensure!(
        python.metadata()?.is_file(),
        "Системный Python не является обычным файлом"
    );

    let report_mount = report.try_clone()?;
    let status_mount = status.try_clone()?;
    let binds = [
        (&root, SNAPSHOT),
        (&exe, WORKER),
        (&python, PYTHON),
        (&request, REQUEST),
        (&report_mount, REPORT),
        (&status_mount, STATUS),
    ];
    // GTK/медиа-библиотеки launcher резервируют адресное пространство при загрузке.
    // Реальные страницы всего дерева по-прежнему ограничивает проверенный memory.max.
    let mut bwrap =
        sandbox::sandbox_in(2048, 12, WORKSPACE)?;
    sandbox::bind_system_runtime(&mut bwrap)?;
    for (file, guest) in binds {
        bwrap
            .arg("--ro-bind-fd")
            .arg(file.as_raw_fd().to_string())
            .arg(guest);
    }
    bwrap
        .args([
            "--unshare-cgroup",
            "--as-pid-1",
            "--proc",
            "/proc",
            "--remount-ro",
            "/proc",
            "--size",
        ])
        .arg(WORKSPACE_BYTES.to_string())
        .args([
            "--tmpfs",
            WORKSPACE,
            "--remount-ro",
            "/",
            "--",
            WORKER,
            WORKER_MODE,
        ])
        .arg(report.as_raw_fd().to_string())
        .arg(status.as_raw_fd().to_string())
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    let kept = binds.map(|(file, _)| file.as_raw_fd());
    let writers = [report.as_raw_fd(), status.as_raw_fd()];
    // После общего close_range(CLOEXEC) пропускаем ровно эти FD через exec bwrap.
    unsafe {
        bwrap.pre_exec(move || {
            for fd in kept.into_iter().chain(writers) {
                if libc::fcntl(fd, libc::F_SETFD, 0) == -1 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    // Ни fallback, ни отдельного дочернего процесса launcher: guard заменяется bwrap.
    Err(bwrap.into_std().exec())
        .context("Не удалось exec /usr/bin/bwrap")
}

fn control_file(
    dir: &File,
    name: &str,
    write: bool,
) -> Result<File> {
    let fd = open_path(
        dir.as_raw_fd(),
        Path::new(name),
        libc::O_PATH,
        BENEATH,
    )?;
    let meta = fd.metadata()?;
    ensure!(
        meta.is_file()
            && meta.nlink() == 1
            && meta.uid() == unsafe { libc::geteuid() }
            && meta.mode() & 0o777 == 0o600,
        "Некорректный control-файл: {name}"
    );
    ensure!(
        !write || meta.len() == 0,
        "Control-файл уже использован: {name}"
    );
    let file = OpenOptions::new()
        .read(true)
        .write(write)
        .open(proc_fd(&fd))?;
    ensure!(
        same_version(&meta, &file.metadata()?),
        "Control-файл был изменён: {name}"
    );
    Ok(file)
}

fn scope_dir(
    id: Uuid,
    membership_file: &Path,
) -> Result<File> {
    let proc = File::open(membership_file)?;
    ensure!(
        fs_type(&proc)? == libc::PROC_SUPER_MAGIC as u64,
        "Нет procfs"
    );
    let membership = read_string(proc, 16 * 1024)?;
    let group = membership
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("0::/"))
        .filter(|_| membership.lines().count() == 1)
        .context("Требуется единая иерархия cgroup v2")?;
    ensure!(
        group
            .split('/')
            .all(|c| !matches!(c, "" | "." | ".."))
            && group.rsplit('/').next()
                == Some(scope_name(id).as_str()),
        "Неверное имя cgroup scope"
    );
    let mount = open_path(
        libc::AT_FDCWD,
        Path::new("/sys/fs/cgroup"),
        libc::O_PATH | libc::O_DIRECTORY,
        NO_LINKS,
    )?;
    ensure!(
        fs_type(&mount)?
            == libc::CGROUP2_SUPER_MAGIC as u64,
        "Нет cgroup2 mount"
    );
    open_path(
        mount.as_raw_fd(),
        Path::new(group),
        libc::O_PATH | libc::O_DIRECTORY,
        BENEATH,
    )
    .context("Недоступен каталог cgroup запуска")
}

fn verify_scope(id: Uuid) -> Result<()> {
    let dir =
        scope_dir(id, Path::new("/proc/self/cgroup"))?;
    let max_memory = (MEMORY_MIB * 1024 * 1024).to_string();
    let max_tasks = TASKS.to_string();
    for (name, expected) in [
        ("memory.max", max_memory.as_str()),
        ("memory.swap.max", "0"),
        ("pids.max", max_tasks.as_str()),
    ] {
        let value = read_string(
            open_path(
                dir.as_raw_fd(),
                Path::new(name),
                libc::O_RDONLY,
                BENEATH,
            )?,
            64,
        )?;
        ensure!(
            value.trim() == expected,
            "{name}: ожидалось {expected}, получено {:?}",
            value.trim()
        );
    }
    let cpu = read_string(
        open_path(
            dir.as_raw_fd(),
            Path::new("cpu.max"),
            libc::O_RDONLY,
            BENEATH,
        )?,
        64,
    )?;
    ensure!(
        cpu.split_ascii_whitespace().eq([CPU_US, CPU_US]),
        "Неверный cpu.max: {:?}",
        cpu.trim()
    );
    Ok(())
}

fn guest_entry(
    mut args: impl Iterator<Item = OsString>,
) -> Result<i32> {
    let report_fd: RawFd = number(&arg(&mut args)?)?;
    let status_fd: RawFd = number(&arg(&mut args)?)?;
    ensure!(
        args.next().is_none() && report_fd != status_fd,
        "Некорректные параметры worker"
    );
    verify_guest()?;
    // Не полагаемся на Bubblewrap для закрытия bind FD перед exec Python.
    cloexec_extra_fds()?;
    // Код Python не должен иметь возможности открыть writable FD worker через procfs/ptrace.
    ensure!(
        unsafe {
            libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0)
        } == 0,
        "Не удалось защитить FD worker"
    );
    let report = guest_writer(report_fd, REPORT)?;
    let mut status = guest_writer(status_fd, STATUS)?;
    let request: Request = serde_json::from_str(
        &read_string(File::open(REQUEST)?, MAX_REQUEST)?,
    )?;
    validate_request(&request)?;
    let baseline = populate(&request.files)?;
    let entry = format!("{WORKSPACE}/{}", request.entry);
    let mut child = process::Command::new(PYTHON)
        .env_clear()
        .env("TMPDIR", "/tmp")
        .current_dir(WORKSPACE)
        .args([
            "-I",
            "-S",
            "-B",
            "-u",
            "-X",
            "utf8",
            "-c",
            PYTHON_BOOTSTRAP,
            &entry,
        ])
        .args(&request.args)
        .spawn()
        .context("Не удалось exec системный Python")?;
    status.write_all(STARTED)?;
    let end = child.wait()?;
    kill_descendants()?;
    if let Some(code) = end.code() {
        writeln!(status, "exit:{code}")?;
    } else if let Some(signal) = end.signal() {
        writeln!(status, "signal:{signal}")?;
    }
    let proposals = collect_workspace(baseline)?;
    write_report(report, &proposals)?;
    Ok(end.code().unwrap_or_else(|| {
        128 + end.signal().unwrap_or(libc::SIGKILL)
    }))
}

fn verify_guest() -> Result<()> {
    ensure!(
        unsafe {
            libc::getpid() == 1 && libc::getppid() == 0
        } && fs::read_link("/proc/self")? == Path::new("1")
            && env::current_exe()? == Path::new(WORKER)
            && env::current_dir()? == Path::new(WORKSPACE)
            && unsafe {
                libc::prctl(
                    libc::PR_GET_NO_NEW_PRIVS,
                    0,
                    0,
                    0,
                    0,
                )
            } == 1,
        "Worker должен быть PID 1 внутри Bubblewrap"
    );
    let root = File::open("/")?;
    let proc = File::open("/proc")?;
    ensure!(
        fs_type(&root)? == libc::TMPFS_MAGIC as u64
            && fs_type(&proc)?
                == libc::PROC_SUPER_MAGIC as u64,
        "Нет изолированного корня или procfs"
    );
    for path in [
        "/", "/proc", SNAPSHOT, REQUEST, WORKER, PYTHON,
        REPORT, STATUS,
    ] {
        ensure!(
            vfs(&File::open(path)?)?.f_flag
                & libc::ST_RDONLY
                != 0,
            "Ожидается read-only mount: {path}"
        );
    }
    for (path, limit) in [
        (WORKSPACE, WORKSPACE_BYTES),
        ("/tmp", 16 * 1024 * 1024),
    ] {
        let fd = File::open(path)?;
        let stat = vfs(&fd)?;
        ensure!(
            fs_type(&fd)? == libc::TMPFS_MAGIC as u64
                && stat.f_flag & libc::ST_RDONLY == 0
                && (stat.f_blocks as u128)
                    * (stat.f_frsize as u128)
                    <= u128::from(limit),
            "Нет ограниченного writable tmpfs: {path}"
        );
    }
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    ensure!(
        unsafe {
            libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit)
        } == 0
            && limit.rlim_max <= FILE_SIZE_LIMIT as u64,
        "Нет строгого RLIMIT_FSIZE"
    );
    Ok(())
}

fn guest_writer(raw: RawFd, path: &str) -> Result<File> {
    ensure!(raw >= 3, "Некорректный FD control-файла");
    let flags = unsafe { libc::fcntl(raw, libc::F_GETFL) };
    ensure!(
        flags != -1
            && flags & libc::O_ACCMODE == libc::O_RDWR
            && flags & libc::O_APPEND == 0,
        "Нет writable FD control-файла"
    );
    // FD получен от launcher; проверен и больше ни разу не передаётся во владение.
    let file = unsafe { File::from_raw_fd(raw) };
    let meta = file.metadata()?;
    ensure!(
        meta.is_file()
            && meta.len() == 0
            && meta.nlink() == 1
            && same_version(&meta, &fs::metadata(path)?),
        "Writable FD не совпадает с bind-файлом: {path}"
    );
    Ok(file)
}

fn kill_descendants() -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        // PID 1 в отдельном namespace: -1 охватывает и потомков после setsid/double-fork.
        let killed =
            unsafe { libc::kill(-1, libc::SIGKILL) };
        if killed == -1 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(libc::ESRCH) {
                return Err(err.into());
            }
        }
        loop {
            let state = unsafe {
                libc::waitpid(
                    -1,
                    std::ptr::null_mut(),
                    libc::WNOHANG,
                )
            };
            if state == 0 {
                break;
            }
            if state == -1 {
                let err = io::Error::last_os_error();
                match err.raw_os_error() {
                    Some(libc::ECHILD) => return Ok(()),
                    Some(libc::EINTR) => continue,
                    _ => return Err(err.into()),
                }
            }
        }
        ensure!(
            Instant::now() < deadline,
            "Остались процессы в workspace; отчёт отброшен"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn valid_path(path: &str) -> bool {
    path.len() < libc::PATH_MAX as usize
        && !path.contains('\\')
        && !path.chars().any(char::is_control)
        && path.split('/').all(|part| {
            !matches!(part, "" | "." | "..")
                && part.len() <= libc::NAME_MAX as usize
        })
}

fn validate_request(request: &Request) -> Result<()> {
    let mut seen = HashSet::new();
    ensure!(
        request.files.len() <= MAX_FILES
            && request
                .files
                .iter()
                .all(|p| valid_path(p) && seen.insert(p)),
        "Некорректный список файлов снимка"
    );
    ensure!(
        request.entry.ends_with(".py")
            && seen.contains(&request.entry),
        "Entry должен быть .py из снимка"
    );
    ensure!(
        request.args.len() <= 256,
        "Слишком много аргументов Python"
    );
    let mut remaining = 32 * 1024;
    for arg in &request.args {
        ensure!(
            arg.len() < remaining && !arg.contains('\0'),
            "Некорректные аргументы Python"
        );
        remaining -= arg.len() + 1;
    }
    Ok(())
}

fn populate(
    files: &[String],
) -> Result<HashMap<String, String>> {
    let snapshot = File::open(SNAPSHOT)?;
    let mut baseline = HashMap::with_capacity(files.len());
    let mut remaining = MAX_TOTAL;
    for path in files {
        let dst = Path::new(WORKSPACE).join(path);
        let src = open_path(
            snapshot.as_raw_fd(),
            Path::new(path),
            libc::O_PATH,
            BENEATH,
        )?;
        let text =
            read_text(&src, remaining.min(MAX_FILE))?;
        remaining -= text.len();
        fs::create_dir_all(
            dst.parent()
                .context("Нет родителя у пути снимка")?,
        )?;
        create(&dst)?.write_all(text.as_bytes())?;
        baseline.insert(path.clone(), text);
    }
    Ok(baseline)
}

fn collect_workspace(
    mut baseline: HashMap<String, String>,
) -> Result<Vec<Proposal>> {
    let root = File::open(WORKSPACE)?;
    let mut pending = vec![String::new()];
    let mut entries = 0;
    let mut remaining = 2 * MAX_TOTAL;
    let mut proposals = Vec::new();
    let mut proposal_bytes = MAX_TOTAL;
    while let Some(path) = pending.pop() {
        let fd = if path.is_empty() {
            root.try_clone()?
        } else {
            open_path(root.as_raw_fd(), Path::new(&path), libc::O_PATH, BENEATH)
                .with_context(|| format!("Небезопасный путь в workspace: {path:?}"))?
        };
        if fd.metadata()?.is_dir() {
            for item in fs::read_dir(proc_fd(&fd))? {
                entries += 1;
                ensure!(
                    entries <= MAX_TREE_ENTRIES,
                    "Слишком много путей в workspace"
                );
                let name = item?
                    .file_name()
                    .into_string()
                    .map_err(|_| {
                        anyhow::anyhow!("Имя не UTF-8")
                    })?;
                let child = if path.is_empty() {
                    name
                } else {
                    format!("{path}/{name}")
                };
                ensure!(
                    valid_path(&child),
                    "Недопустимый путь workspace: {child:?}"
                );
                pending.push(child);
            }
        } else {
            let text = read_text(
                &fd,
                remaining.min(MAX_FILE),
            )
            .with_context(|| {
                format!(
                    "Недопустимый файл workspace: {path:?}"
                )
            })?;
            remaining -= text.len();
            if baseline.remove(&path).as_ref()
                == Some(&text)
            {
                continue;
            }
            ensure!(
                proposals.len() < MAX_FILES
                    && text.len() <= proposal_bytes,
                "Превышен лимит предложений"
            );
            proposal_bytes -= text.len();
            proposals.push(Proposal {
                path,
                content: Some(text),
            });
        }
    }
    ensure!(
        proposals.len() + baseline.len() <= MAX_FILES,
        "Слишком много предложений"
    );
    proposals.extend(baseline.into_keys().map(|path| {
        Proposal {
            path,
            content: None,
        }
    }));
    proposals.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    Ok(proposals)
}

fn read_text(fd: &File, max: usize) -> Result<String> {
    let before = fd.metadata()?;
    // O_PATH не активирует устройства и не блокируется на FIFO. Читаем тот же inode.
    ensure!(
        before.is_file()
            && before.nlink() == 1
            && before.len() <= max as u64,
        "Ожидается обычный текстовый файл без hardlink в пределах лимита"
    );
    let file = File::open(proc_fd(fd))?;
    let text = read_string(&file, max)?;
    ensure!(
        same_version(&before, &file.metadata()?)
            && valid_text(&text),
        "Файл изменился или не является текстом"
    );
    Ok(text)
}

fn valid_text(text: &str) -> bool {
    !text.chars().any(|c| {
        c.is_control() && !matches!(c, '\t' | '\r' | '\n')
    })
}

fn write_report(
    mut file: File,
    proposals: &[Proposal],
) -> Result<()> {
    file.write_all(HEADER)?;
    let mut remaining =
        FILE_SIZE_LIMIT - HEADER.len() - FOOTER.len();
    for proposal in proposals {
        let record = serde_json::to_vec(proposal)?;
        ensure!(
            record.len() < remaining,
            "Превышен размер отчёта"
        );
        remaining -= record.len() + 1;
        file.write_all(&record)?;
        file.write_all(b"\n")?;
    }
    file.write_all(FOOTER)?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireProposal {
    path: String,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    content: Option<String>,
}

fn parse_report(
    bytes: &[u8],
    files: &HashSet<String>,
) -> Result<Vec<Proposal>> {
    ensure!(
        bytes.len() <= FILE_SIZE_LIMIT,
        "Отчёт слишком велик"
    );
    let records = bytes
        .strip_prefix(HEADER)
        .and_then(|b| b.strip_suffix(FOOTER))
        .context("Нет полного отчёта Workspace Runtime")?;
    if records.is_empty() {
        return Ok(Vec::new());
    }
    let records = records
        .strip_suffix(b"\n")
        .context("Незавершённая запись отчёта")?;
    let mut seen = HashSet::new();
    let mut proposals = Vec::new();
    let mut remaining = MAX_TOTAL;
    for record in records.split(|b| *b == b'\n') {
        ensure!(
            proposals.len() < MAX_FILES
                && record.len()
                    <= 2 * MAX_FILE
                        + 2 * libc::PATH_MAX as usize
                        + 64,
            "Превышен лимит записей отчёта"
        );
        let WireProposal { path, content } =
            serde_json::from_slice(record)?;
        ensure!(
            valid_path(&path) && seen.insert(path.clone()),
            "Недопустимый или повторный путь отчёта"
        );
        if let Some(text) = &content {
            ensure!(
                text.len() <= remaining.min(MAX_FILE)
                    && valid_text(text),
                "Недопустимый текст отчёта"
            );
            remaining -= text.len();
        } else {
            ensure!(
                files.contains(&path),
                "Удаление вне снимка"
            );
        }
        proposals.push(Proposal { path, content });
    }
    Ok(proposals)
}

fn read_string(
    file: impl Read,
    max: usize,
) -> Result<String> {
    let mut text = String::new();
    file.take(max as u64 + 1).read_to_string(&mut text)?;
    ensure!(
        text.len() <= max,
        "Превышен лимит чтения файла"
    );
    Ok(text)
}

fn same_version(a: &Metadata, b: &Metadata) -> bool {
    (
        a.dev(),
        a.ino(),
        a.mode(),
        a.nlink(),
        a.len(),
        a.mtime(),
        a.mtime_nsec(),
        a.ctime(),
        a.ctime_nsec(),
    ) == (
        b.dev(),
        b.ino(),
        b.mode(),
        b.nlink(),
        b.len(),
        b.mtime(),
        b.mtime_nsec(),
        b.ctime(),
        b.ctime_nsec(),
    )
}

fn proc_fd(fd: &File) -> PathBuf {
    PathBuf::from(format!(
        "/proc/self/fd/{}",
        fd.as_raw_fd()
    ))
}

fn open_path(
    base: RawFd,
    path: &Path,
    flags: i32,
    resolve: u64,
) -> io::Result<File> {
    let path = CString::new(path.as_os_str().as_bytes())?;
    let mut how: libc::open_how =
        unsafe { std::mem::zeroed() };
    how.flags = (flags | libc::O_CLOEXEC) as u64;
    how.resolve = resolve;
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
    Ok(unsafe { File::from_raw_fd(raw as RawFd) })
}

fn fs_type(file: &File) -> io::Result<u64> {
    let mut stat = std::mem::MaybeUninit::uninit();
    if unsafe {
        libc::fstatfs(file.as_raw_fd(), stat.as_mut_ptr())
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { stat.assume_init() }.f_type as u64)
}

fn vfs(file: &File) -> io::Result<libc::statvfs> {
    let mut stat = std::mem::MaybeUninit::uninit();
    if unsafe {
        libc::fstatvfs(file.as_raw_fd(), stat.as_mut_ptr())
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { stat.assume_init() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_requires_complete_strict_bounded_records() {
        let files = HashSet::from(["old.py".to_owned()]);
        let framed =
            |body: &[u8]| [HEADER, body, FOOTER].concat();
        let valid = framed(b"{\"path\":\"old.py\",\"content\":null}\n{\"path\":\"dir/new.py\",\"content\":\"pass\\n\"}\n");
        let proposals =
            parse_report(&valid, &files).unwrap();
        assert_eq!(proposals[0].content, None);
        assert_eq!(
            proposals[1].content.as_deref(),
            Some("pass\n")
        );
        for bad in [
            b"{\"path\":\"old.py\"}\n".as_slice(),
            b"{\"path\":\"absent.py\",\"content\":null}\n",
            b"{\"path\":\"../escape.py\",\"content\":\"\"}\n",
            b"{\"path\":\"old.py\",\"content\":\"\\u0000\"}\n",
            b"{\"path\":\"old.py\",\"content\":null,\"extra\":true}\n",
            b"{\"path\":\"old.py\",\"content\":null}",
            b"{\"path\":\"old.py\",\"content\":null}\n{\"path\":\"old.py\",\"content\":\"\"}\n",
        ] {
            assert!(parse_report(&framed(bad), &files).is_err());
        }
        assert!(
            parse_report(&valid[..valid.len() - 1], &files)
                .is_err()
        );
        assert!(
            parse_report(
                &vec![0; FILE_SIZE_LIMIT + 1],
                &files
            )
            .is_err()
        );
        assert!(
            parse_report(&framed(b""), &files)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn refuses_guest_and_scope_outside_sandbox() {
        assert!(verify_guest().is_err());
        assert!(verify_scope(Uuid::new_v4()).is_err());
    }
}
