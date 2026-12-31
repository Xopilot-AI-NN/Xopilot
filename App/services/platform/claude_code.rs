// The official CLI owns authentication and its interactive session.
// No credentials, transcripts or project text pass through Xopilot.
use super::{
    external_editor::{desktop_command, known_in},
    project_snapshot::ProjectRoot,
};
use anyhow::{Context, Result, ensure};
use std::{
    env,
    ffi::OsString,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::process::Command;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Action {
    Check,
    Login,
    Start,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Status {
    Missing,
    SignedOut,
    Connected,
    Launched,
}

fn system_binary(
    name: &str,
    root: Option<&Path>,
) -> Option<PathBuf> {
    ["/usr/local/bin", "/usr/bin", "/bin"]
        .into_iter()
        .find_map(|dir| {
            known_in(Path::new(dir), name, 0, root)
        })
}

fn cli(
    home: &Path,
    root: Option<&Path>,
) -> Option<PathBuf> {
    // SAFETY: geteuid has no arguments or side effects.
    let uid = unsafe { libc::geteuid() };
    known_in(&home.join(".local/bin"), "claude", uid, root)
        .or_else(|| system_binary("claude", root))
}

fn terminal_args(
    name: &str,
    binary: &Path,
    login: bool,
) -> Vec<OsString> {
    let mut args = Vec::new();
    match name {
        "gnome-terminal" => args.push("--".into()),
        "kitty" | "foot" => {}
        _ => args.push("-e".into()),
    }
    args.push(binary.as_os_str().to_owned());
    if login {
        args.extend(["auth".into(), "login".into()]);
    }
    args
}

async fn check(binary: &Path) -> Result<Status> {
    let args = ["auth".into(), "status".into()];
    // Discard both streams. Even a successful status may include personal data.
    let mut command = Command::from(desktop_command(
        binary,
        &args,
        |name| env::var_os(name),
    )?);
    let status = tokio::time::timeout(
        Duration::from_secs(10),
        command.kill_on_drop(true).status(),
    )
    .await??;
    match status.code() {
        Some(0) => Ok(Status::Connected),
        Some(1) => Ok(Status::SignedOut),
        _ => anyhow::bail!("Claude Code status failed"),
    }
}

pub(crate) async fn run(
    action: Action,
    folder: Option<PathBuf>,
) -> Result<Status> {
    let home = dirs::home_dir()
        .filter(|dir| dir.is_absolute())
        .context("HOME")?;
    let root = if let Some(path) = folder {
        ensure!(
            path.is_absolute() && path.parent().is_some(),
            "Invalid project"
        );
        let project = ProjectRoot::new(&path)?;
        let canonical = path.canonicalize()?;
        ensure!(
            canonical.parent().is_some(),
            "Invalid project"
        );
        project.verify_root(&canonical)?;
        Some(canonical)
    } else {
        None
    };
    let Some(binary) = cli(&home, root.as_deref()) else {
        return Ok(Status::Missing);
    };
    if action == Action::Check {
        return check(&binary).await;
    }
    let (terminal, name) = [
        "kitty",
        "gnome-terminal",
        "konsole",
        "alacritty",
        "foot",
        "xterm",
        "x-terminal-emulator",
    ]
    .into_iter()
    .find_map(|name| {
        system_binary(name, root.as_deref())
            .map(|path| (path, name))
    })
    .context("No supported terminal")?;
    let args = terminal_args(
        name,
        &binary,
        action == Action::Login,
    );
    let mut command =
        desktop_command(&terminal, &args, |name| {
            env::var_os(name)
        })?;
    command.current_dir(if action == Action::Start {
        root.as_ref().context("Missing project")?
    } else {
        &home
    });
    let mut child = Command::from(command).spawn()?;
    match tokio::time::timeout(
        Duration::from_millis(350),
        child.wait(),
    )
    .await
    {
        Ok(status) => {
            ensure!(status?.success(), "Terminal failed")
        }
        Err(_) => {
            tokio::spawn(async move {
                if let Err(error) = child.wait().await {
                    tracing::warn!(%error, "Claude Code terminal wait failed");
                }
            });
        }
    }
    Ok(Status::Launched)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[test]
    fn login_is_not_a_shell_command() {
        let path = Path::new("/test dir/claude");
        assert_eq!(
            terminal_args("kitty", path, true),
            [
                path.as_os_str(),
                "auth".as_ref(),
                "login".as_ref()
            ]
        );
        assert_eq!(
            terminal_args("gnome-terminal", path, false),
            ["--", "/test dir/claude"]
        );
    }

    #[tokio::test]
    async fn status_only_uses_exit_code() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let binary = dir.path().join("claude");
        for (code, expected) in [
            (0, Some(Status::Connected)),
            (1, Some(Status::SignedOut)),
            (2, None),
        ] {
            fs::write(
                &binary,
                format!(
                    "#!/bin/sh\n[ \"$*\" = 'auth status' ] && [ \"$PWD\" = / ] || exit 3\necho private\nexit {code}\n"
                ),
            )?;
            fs::set_permissions(
                &binary,
                fs::Permissions::from_mode(0o700),
            )?;
            assert!(check(&binary).await.ok() == expected);
        }
        Ok(())
    }

    #[tokio::test]
    async fn rejects_invalid_projects() {
        for path in ["/", "relative"] {
            assert!(
                run(Action::Start, Some(path.into()))
                    .await
                    .is_err()
            );
        }
    }
}
