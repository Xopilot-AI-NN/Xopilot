// Описание: Единственный конструктор команд Bubblewrap для исполнения кода.
use anyhow::{Result, ensure};
use std::{path::Path, process::Stdio};
use tokio::process::Command;

const BWRAP: &str = "/usr/bin/bwrap";
const MB: u64 = 1024 * 1024;
pub(in crate::services) const FILE_SIZE_LIMIT: usize =
    16 * MB as usize;

pub(in crate::services) fn cloexec_extra_fds()
-> std::io::Result<()> {
    // CLOEXEC оставляет внутренний канал ошибок spawn доступным до exec.
    if unsafe {
        libc::syscall(
            libc::SYS_close_range,
            3u32,
            u32::MAX,
            4u32,
        )
    } != 0
    {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

fn limits(memory: u64, cpu: u64) -> std::io::Result<()> {
    for (resource, bound) in [
        (libc::RLIMIT_AS, memory * MB),
        (libc::RLIMIT_CPU, cpu),
        (libc::RLIMIT_FSIZE, FILE_SIZE_LIMIT as u64),
        (libc::RLIMIT_CORE, 0),
        (libc::RLIMIT_NOFILE, 64),
    ] {
        let limit = libc::rlimit {
            rlim_cur: bound,
            rlim_max: bound,
        };
        if unsafe { libc::setrlimit(resource, &limit) } != 0
        {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

pub(in crate::services) fn bind(
    command: &mut Command,
    source: &Path,
    target: &Path,
) {
    command.arg("--ro-bind").arg(source).arg(target);
}

pub(in crate::services) fn system_library(
    path: &Path,
) -> bool {
    ["/usr/lib", "/usr/lib64", "/lib", "/lib64"]
        .iter()
        .any(|dir| path.starts_with(dir))
}

// Системные интерпретаторы динамически подгружают модули. Привязка только
// библиотечных каталогов не раскрывает /usr целиком, каталог проекта или HOME.
pub(in crate::services) fn bind_system_runtime(
    command: &mut Command,
) -> Result<()> {
    for path in ["/usr/lib", "/usr/lib64", "/lib", "/lib64"]
        .map(Path::new)
    {
        if !path.is_dir() {
            continue;
        }
        let resolved = path.canonicalize()?;
        ensure!(
            system_library(&resolved),
            "Неожиданный системный каталог библиотек"
        );
        bind(command, &resolved, path);
    }
    Ok(())
}

pub(in crate::services) fn sandbox(
    memory: u64,
    seconds: u64,
) -> Result<Command> {
    sandbox_in(memory, seconds, "/tmp")
}

pub(in crate::services) fn sandbox_in(
    memory: u64,
    seconds: u64,
    cwd: &str,
) -> Result<Command> {
    sandbox_at(Path::new(BWRAP), memory, seconds, cwd)
}

fn sandbox_at(
    path: &Path,
    memory: u64,
    seconds: u64,
    cwd: &str,
) -> Result<Command> {
    ensure!(
        path.is_file(),
        "Для запуска нужен Bubblewrap (/usr/bin/bwrap)"
    );
    let mut command = Command::new(path);
    command
        .args([
            "--unshare-all",
            "--unshare-user",
            "--disable-userns",
            "--assert-userns-disabled",
            "--cap-drop",
            "ALL",
            "--new-session",
            "--die-with-parent",
            "--clearenv",
            "--setenv",
            "TMPDIR",
            "/tmp",
            "--size",
            "16777216",
            "--tmpfs",
            "/tmp",
            "--chdir",
            cwd,
        ])
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    unsafe {
        command.pre_exec(move || {
            cloexec_extra_fds()?;
            limits(memory, seconds)
        });
    }
    Ok(command)
}

#[cfg(test)]
#[test]
fn no_bubblewrap_means_no_execution_command() {
    let dir = tempfile::tempdir().unwrap();
    assert!(
        sandbox_at(
            &dir.path().join("absent-bwrap"),
            768,
            2,
            "/tmp",
        )
        .is_err()
    );
}
