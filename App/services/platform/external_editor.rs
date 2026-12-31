//! Явный запуск внешнего редактора на хосте, вне Workspace Runtime.
#![cfg(any(target_os = "linux", target_os = "windows"))]

use super::{db::Store, workspaces::Workspace};
use anyhow::Result;
use serde::{Deserialize, Serialize};

const KEY: &str = "external_editor_v1";

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Editor {
    #[default]
    BuiltIn,
    VsCode,
    Zed,
    Custom,
}

#[derive(
    Clone, Debug, Default, PartialEq, Serialize, Deserialize,
)]
#[serde(default)]
pub(crate) struct Preference {
    pub kind: Editor,
    pub program: String,
    pub args: Vec<String>,
    pub reuse_window: bool,
}

pub(crate) fn load(store: &Store) -> Result<Preference> {
    store.read(KEY)
}

#[cfg(target_os = "linux")]
pub(super) use linux::{desktop_command, known_in};
#[cfg(target_os = "linux")]
pub(crate) use linux::{detect, open, save};
#[cfg(target_os = "windows")]
pub(crate) use windows::{detect, open, save};

#[cfg(target_os = "windows")]
mod windows {
    use super::{
        Editor, KEY, Preference, Result, Store, Workspace,
    };
    use anyhow::ensure;
    use std::path::PathBuf;

    pub(crate) fn save(
        store: &Store,
        preference: &Preference,
    ) -> Result<()> {
        if preference.kind == Editor::Custom {
            let path =
                std::path::Path::new(&preference.program);
            ensure!(
                path.is_absolute()
                    && !preference.program.contains('\0'),
                "Укажите абсолютный путь к исполняемому файлу редактора"
            );
        }
        store.write(KEY, preference)
    }

    pub(crate) fn detect(
        _preference: &Preference,
    ) -> Result<Option<PathBuf>> {
        Ok(None)
    }

    pub(crate) async fn open(
        _workspace: &Workspace,
        _path: Option<&str>,
        _preference: &Preference,
    ) -> Result<()> {
        anyhow::bail!(
            "Запуск внешнего редактора на Windows будет подключён на следующем этапе"
        )
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{Editor, KEY, Preference, Workspace};
    use crate::services::{
        db::Store, project_snapshot::ProjectRoot,
        workspace_document,
    };
    use anyhow::{Context, Result, ensure};
    use std::{
        env,
        ffi::{CString, OsString},
        fs, io,
        os::unix::{
            ffi::OsStrExt, fs::MetadataExt,
            process::CommandExt,
        },
        path::{Path, PathBuf},
        process::{Command, Stdio},
        ptr,
        time::Duration,
    };

    const SYSTEM_BIN: [&str; 3] =
        ["/usr/local/bin", "/usr/bin", "/bin"];
    const SYSTEM_PATH: &str =
        "/usr/local/bin:/usr/bin:/bin";
    const USER_BIN: [&str; 2] = [".local/bin", "bin"];
    const DESKTOP_ENV: &[&str] = &[
        "HOME",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "XAUTHORITY",
        "XDG_RUNTIME_DIR",
        "DBUS_SESSION_BUS_ADDRESS",
    ];
    const MAX_ARGS: usize = 32;
    const MAX_ARG_BYTES: usize = 4096;
    const MAX_ARGS_BYTES: usize = 16 * 1024;
    const STARTUP_GRACE: Duration =
        Duration::from_millis(250);

    pub(crate) fn save(
        store: &Store,
        preference: &Preference,
    ) -> Result<()> {
        if preference.kind == Editor::Custom {
            custom_path(preference)?;
            validate_args(&preference.args)?;
        }
        store.write(KEY, preference)
    }

    pub(crate) fn detect(
        preference: &Preference,
    ) -> Result<Option<PathBuf>> {
        let found = find_program(preference, None)?;
        if preference.kind == Editor::Custom {
            return Ok(found.map(|_| {
                PathBuf::from(&preference.program)
            }));
        }
        Ok(found)
    }

    fn custom_path(
        preference: &Preference,
    ) -> Result<&Path> {
        let path = Path::new(&preference.program);
        ensure!(
            path.is_absolute()
                && preference.program.len()
                    < libc::PATH_MAX as usize
                && !preference.program.contains('\0'),
            "Укажите абсолютный путь к исполняемому файлу редактора"
        );
        Ok(path)
    }

    fn executable(path: &Path) -> Result<Option<PathBuf>> {
        let path = match fs::canonicalize(path) {
            Ok(path) => path,
            Err(err)
                if err.kind()
                    == io::ErrorKind::NotFound =>
            {
                return Ok(None);
            }
            Err(err) => {
                return Err(err).context(
                    "Не удалось проверить путь редактора",
                );
            }
        };
        ensure!(
            path.is_file(),
            "Редактор должен быть обычным файлом"
        );
        let name =
            CString::new(path.as_os_str().as_bytes())?;
        // SAFETY: name — NUL-terminated путь; проверяются права текущего процесса.
        let access = unsafe {
            libc::faccessat(
                libc::AT_FDCWD,
                name.as_ptr(),
                libc::X_OK,
                libc::AT_EACCESS,
            )
        };
        if access != 0 {
            return Err(io::Error::last_os_error()).context(
            "Файл редактора недоступен для исполнения",
        );
        }
        Ok(Some(path))
    }

    fn trusted_path(path: &Path, uid: u32) -> bool {
        path.ancestors().enumerate().all(|(depth, path)| {
        fs::metadata(path).is_ok_and(|meta| {
            (meta.uid() == 0 || meta.uid() == uid)
                && (meta.mode() & 0o022 == 0
                    // В sticky-каталоге root (например, /tmp) чужой пользователь
                    // не может заменить следующий проверенный компонент пути.
                    || depth > 0 && meta.is_dir() && meta.uid() == 0
                        && meta.mode() & libc::S_ISVTX != 0)
        })
    })
    }

    fn outside(
        path: &Path,
        project: Option<&Path>,
    ) -> bool {
        project.is_none_or(|root| !path.starts_with(root))
    }

    pub(in crate::services) fn known_in(
        dir: &Path,
        name: &str,
        uid: u32,
        project: Option<&Path>,
    ) -> Option<PathBuf> {
        if !outside(dir, project) {
            return None;
        }
        let dir = dir.canonicalize().ok()?;
        if !outside(&dir, project)
            || !trusted_path(&dir, uid)
        {
            return None;
        }
        // Штатные установки часто используют ссылки на /usr/share или ~/.local/zed.app.
        let target = executable(&dir.join(name)).ok()??;
        (outside(&target, project)
            && trusted_path(&target, uid))
        .then_some(target)
    }

    fn known_editor_in(
        dir: &Path,
        editor: Editor,
        uid: u32,
        project: Option<&Path>,
    ) -> Option<PathBuf> {
        match editor {
            Editor::VsCode => {
                known_in(dir, "code", uid, project)
            }
            Editor::Zed => {
                ["zeditor", "zed-editor"]
                    .into_iter()
                    .find_map(|name| {
                        known_in(dir, name, uid, project)
                    })
                    .or_else(|| {
                        known_in(dir, "zed", uid, project)
                            .filter(|path| {
                                // /usr/bin/zed может оказаться ZFS Event Daemon. Не запускаем бинарник для идентификации.
                                matches!(
                                    path.file_name()
                                        .and_then(|name| {
                                            name.to_str()
                                        }),
                                    Some(
                                        "zeditor"
                                            | "zed-editor"
                                    )
                                ) || path.components().any(
                                    |part| {
                                        part.as_os_str()
                                            == "zed.app"
                                    },
                                )
                            })
                    })
            }
            _ => None,
        }
    }

    fn find_program(
        preference: &Preference,
        project: Option<&Path>,
    ) -> Result<Option<PathBuf>> {
        match preference.kind {
            Editor::BuiltIn => return Ok(None),
            Editor::VsCode | Editor::Zed => {}
            Editor::Custom => {
                let path = custom_path(preference)?;
                let message = "Исполняемый файл редактора не должен находиться в проекте";
                ensure!(
                    outside(path, project),
                    "{message}"
                );
                let target = executable(path)?;
                ensure!(
                    target.as_deref().is_none_or(|p| {
                        outside(p, project)
                    }),
                    "{message}"
                );
                return Ok(target);
            }
        }
        if let Some(program) =
            SYSTEM_BIN.into_iter().find_map(|dir| {
                known_editor_in(
                    Path::new(dir),
                    preference.kind,
                    0,
                    project,
                )
            })
        {
            return Ok(Some(program));
        }
        // SAFETY: geteuid не принимает указателей и не меняет состояние процесса.
        let uid = unsafe { libc::geteuid() };
        Ok(dirs::home_dir()
            .filter(|home| home.is_absolute())
            .and_then(|home| {
                USER_BIN.into_iter().find_map(|dir| {
                    known_editor_in(
                        &home.join(dir),
                        preference.kind,
                        uid,
                        project,
                    )
                })
            }))
    }

    fn validate_args(args: &[String]) -> Result<()> {
        ensure!(
            args.len() <= MAX_ARGS,
            "Слишком много аргументов редактора (максимум {MAX_ARGS})"
        );
        ensure!(
            args.iter()
                .all(|arg| arg.len() <= MAX_ARG_BYTES
                    && !arg.contains('\0'))
                && args
                    .iter()
                    .map(String::len)
                    .sum::<usize>()
                    <= MAX_ARGS_BYTES,
            "Аргументы редактора слишком длинные или содержат NUL"
        );
        ensure!(
            args.iter()
                .filter(|arg| *arg == "{path}")
                .count()
                <= 1,
            "Маркер {{path}} можно указать только один раз"
        );
        Ok(())
    }

    fn editor_args(
        preference: &Preference,
        target: &Path,
    ) -> Result<Vec<OsString>> {
        let mut args = Vec::new();
        let mut has_path = false;
        match preference.kind {
            Editor::VsCode if preference.reuse_window => {
                args.push("--reuse-window".into())
            }
            Editor::Custom => {
                validate_args(&preference.args)?;
                for arg in &preference.args {
                    if arg == "{path}" {
                        args.push(
                            target.as_os_str().to_owned(),
                        );
                        has_path = true;
                    } else {
                        args.push(arg.into());
                    }
                }
            }
            _ => {}
        }
        if !has_path {
            args.push(target.as_os_str().to_owned());
        }
        Ok(args)
    }

    fn project_target(
        project: &ProjectRoot,
        root: &Path,
        path: Option<&str>,
    ) -> Result<PathBuf> {
        match path {
            Some(path) => {
                ensure!(
                    workspace_document::valid_path(path),
                    "Некорректный путь Workbench"
                );
                project.regular_file(path).context("Не удалось открыть файл Workbench во внешнем редакторе")?;
                Ok(root.join(path))
            }
            None => {
                project.resolve(".", libc::O_DIRECTORY)?;
                Ok(root.to_owned())
            }
        }
    }

    pub(in crate::services) fn desktop_command(
        program: &Path,
        args: &[OsString],
        read_var: impl Fn(&str) -> Option<OsString>,
    ) -> Result<Command> {
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir("/")
            .env_clear()
            .env("PATH", SYSTEM_PATH)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for &name in DESKTOP_ENV {
            if let Some(value) = read_var(name) {
                command.env(name, value);
            }
        }
        direct_exec(&mut command)?;
        Ok(command)
    }

    fn direct_exec(command: &mut Command) -> Result<()> {
        // Fallback execvp в std может передать файл без shebang в /bin/sh при ENOEXEC.
        // execve запускает только выбранный файл, оставляя обработку shebang ядру.
        let program =
            CString::new(command.get_program().as_bytes())?;
        let args = std::iter::once(command.get_program())
            .chain(command.get_args())
            .map(|arg| CString::new(arg.as_bytes()))
            .collect::<Result<Vec<_>, _>>()?;
        let vars = command
            .get_envs()
            .filter_map(|(name, value)| {
                let value = value?;
                let mut entry = name.as_bytes().to_vec();
                entry.push(b'=');
                entry.extend_from_slice(value.as_bytes());
                Some(CString::new(entry))
            })
            .collect::<Result<Vec<_>, _>>()?;
        ensure!(
            args.len() <= MAX_ARGS + 2
                && vars.len() <= DESKTOP_ENV.len() + 1
        );
        // SAFETY: всё выделено до fork; callback заполняет только стековые массивы
        // указателями на живые CString и вызывает execve, не трогая окружение процесса.
        unsafe {
            command.pre_exec(move || {
            let mut argv = [ptr::null(); MAX_ARGS + 3];
            for (slot, arg) in argv.iter_mut().zip(&args) {
                *slot = arg.as_ptr();
            }
            let mut envp =
                [ptr::null(); DESKTOP_ENV.len() + 2];
            for (slot, var) in envp.iter_mut().zip(&vars) {
                *slot = var.as_ptr();
            }
            crate::services::execution::sandbox::cloexec_extra_fds()?;
            libc::execve(
                program.as_ptr(),
                argv.as_ptr(),
                envp.as_ptr(),
            );
            Err(io::Error::last_os_error())
        });
        }
        Ok(())
    }

    pub(crate) async fn open(
        workspace: &Workspace,
        path: Option<&str>,
        preference: &Preference,
    ) -> Result<()> {
        ensure!(
            preference.kind != Editor::BuiltIn,
            "Выберите внешний редактор"
        );
        let folder = PathBuf::from(&workspace.folder);
        let path = path.map(str::to_owned);
        let preference = preference.clone();
        let mut child =
            tokio::task::spawn_blocking(move || {
                spawn_editor(
                    &folder,
                    path.as_deref(),
                    &preference,
                )
            })
            .await??;

        match tokio::time::timeout(
            STARTUP_GRACE,
            child.wait(),
        )
        .await
        {
            Ok(status) => {
                let status = status.context(
                "Не удалось проверить запуск внешнего редактора",
            )?;
                ensure!(
                    status.success(),
                    "Внешний редактор завершился при запуске ({status})"
                );
            }
            Err(_) => {
                // GUI продолжает работать; забираем статус выхода, не блокируя Workbench.
                tokio::spawn(async move {
                    let _ = child.wait().await;
                });
            }
        }
        Ok(())
    }

    fn spawn_editor(
        folder: &Path,
        path: Option<&str>,
        preference: &Preference,
    ) -> Result<tokio::process::Child> {
        ensure!(
            folder.is_absolute(),
            "Укажите абсолютный путь к папке проекта"
        );
        let project = ProjectRoot::new(folder)?;
        let root = folder.canonicalize()?;
        ensure!(
            root != Path::new("/"),
            "Внешний редактор нельзя запустить для корня файловой системы"
        );
        project.verify_root(&root)?;
        let program = find_program(preference, Some(&root))?
        .context("Исполняемый файл внешнего редактора не найден вне проекта")?;
        let target = project_target(&project, &root, path)?;
        let args = editor_args(preference, &target)?;
        let command =
            desktop_command(&program, &args, |name| {
                env::var_os(name)
            })?;
        // Внешний редактор заново откроет имя; эта проверка не закрепляет файл для GUI.
        project.verify_root(&root)?;
        tokio::process::Command::from(command)
            .spawn()
            .context(
                "Не удалось запустить внешний редактор",
            )
    }

    #[cfg(test)]
    mod tests {
        use super::super::load;
        use super::*;
        use std::os::unix::fs::{PermissionsExt, symlink};

        fn write_executable(
            path: &Path,
            text: &str,
        ) -> Result<()> {
            fs::write(path, text)?;
            fs::set_permissions(
                path,
                fs::Permissions::from_mode(0o700),
            )?;
            Ok(())
        }

        fn custom(path: &Path) -> Preference {
            Preference {
                kind: Editor::Custom,
                program: path.to_str().unwrap().into(),
                ..Preference::default()
            }
        }

        #[test]
        fn settings_round_trip_and_missing_editor()
        -> Result<()> {
            let store = Store::new(
                advanced_xopilot::db::Database::open(
                    ":memory:",
                    &"a".repeat(64),
                )?,
            );
            assert_eq!(
                load(&store)?,
                Preference::default()
            );
            assert_eq!(detect(&load(&store)?)?, None);
            assert_eq!(
                serde_json::to_value(Editor::VsCode)?,
                "vs_code"
            );
            let dir = tempfile::tempdir()?;
            let target = dir.path().join("fake editor");
            let alias = dir.path().join("alias");
            symlink(&target, &alias)?;
            let mut preference = custom(&alias);
            preference.args = serde_json::from_str(
                r#"["--label=two words", "{path}", ""]"#,
            )?;
            save(&store, &preference)?;
            assert_eq!(load(&store)?, preference);
            assert_eq!(detect(&preference)?, None);
            fs::write(&target, "not executable")?;
            fs::set_permissions(
                &target,
                fs::Permissions::from_mode(0o600),
            )?;
            assert!(detect(&preference).is_err());
            write_executable(
                &target,
                "#!/bin/sh\nexit 0\n",
            )?;
            assert_eq!(detect(&preference)?, Some(alias));
            assert_eq!(load(&store)?, preference);
            preference.program = "code".into();
            assert!(detect(&preference).is_err());
            Ok(())
        }

        #[test]
        fn lookup_rejects_project_and_untrusted_locations()
        -> Result<()> {
            let trusted = tempfile::tempdir()?;
            let project = tempfile::tempdir()?;
            let path = trusted.path().join("code");
            let local = project.path().join("code");
            write_executable(&path, "#!/bin/sh\nexit 0\n")?;
            write_executable(
                &local,
                "#!/bin/sh\nexit 0\n",
            )?;
            let uid = fs::metadata(trusted.path())?.uid();
            let known = |dir: &Path, name| {
                known_in(
                    dir,
                    name,
                    uid,
                    Some(project.path()),
                )
            };
            assert_eq!(
                known(trusted.path(), "code"),
                Some(path.canonicalize()?)
            );
            assert_eq!(known(trusted.path(), "zed"), None);
            assert_eq!(known(project.path(), "code"), None);
            let link = trusted.path().join("zed");
            symlink(&local, &link)?;
            assert_eq!(known(trusted.path(), "zed"), None);
            assert!(
                find_program(
                    &custom(&link),
                    Some(project.path())
                )
                .is_err()
            );
            fs::set_permissions(
                trusted.path(),
                fs::Permissions::from_mode(0o770),
            )?;
            assert_eq!(known(trusted.path(), "code"), None);
            Ok(())
        }

        #[test]
        fn zed_detection_distinguishes_the_editor_from_the_zfs_daemon()
        -> Result<()> {
            let dir = tempfile::tempdir()?;
            let uid = fs::metadata(dir.path())?.uid();
            write_executable(
                &dir.path().join("zed"),
                "#!/bin/sh\nexit 0\n",
            )?;
            assert_eq!(
                known_editor_in(
                    dir.path(),
                    Editor::Zed,
                    uid,
                    None
                ),
                None
            );
            let packaged = dir.path().join("zeditor");
            write_executable(
                &packaged,
                "#!/bin/sh\nexit 0\n",
            )?;
            assert_eq!(
                known_editor_in(
                    dir.path(),
                    Editor::Zed,
                    uid,
                    None
                ),
                Some(packaged)
            );
            Ok(())
        }

        #[test]
        fn argv_preserves_boundaries_and_limits()
        -> Result<()> {
            let target = Path::new("/a b/-source.rs");
            let mut pref = Preference {
                kind: Editor::VsCode,
                reuse_window: true,
                ..Preference::default()
            };
            assert_eq!(
                editor_args(&pref, target)?,
                ["--reuse-window", "/a b/-source.rs"]
            );
            pref.reuse_window = false;
            assert_eq!(
                editor_args(&pref, target)?,
                ["/a b/-source.rs"]
            );
            pref.kind = Editor::Zed;
            pref.reuse_window = true;
            assert_eq!(
                editor_args(&pref, target)?,
                ["/a b/-source.rs"]
            );
            pref.kind = Editor::Custom;
            pref.args = vec![
                "x y; $HOME".into(),
                "{path}".into(),
                "".into(),
            ];
            assert_eq!(
                editor_args(&pref, target)?,
                ["x y; $HOME", "/a b/-source.rs", ""]
            );
            pref.args = vec!["--label={path}".into()];
            assert_eq!(
                editor_args(&pref, target)?,
                ["--label={path}", "/a b/-source.rs"]
            );
            for args in [
                vec![String::new(); MAX_ARGS + 1],
                vec!["x".repeat(MAX_ARG_BYTES + 1)],
                vec![
                    "x".repeat(MAX_ARG_BYTES);
                    MAX_ARGS_BYTES / MAX_ARG_BYTES + 1
                ],
                vec!["a\0b".into()],
                vec!["{path}".into(), "{path}".into()],
            ] {
                pref.args = args;
                assert!(
                    editor_args(&pref, target).is_err()
                );
            }
            Ok(())
        }

        #[test]
        fn project_target_checks_names_links_and_file_type()
        -> Result<()> {
            let dir = tempfile::tempdir()?;
            let root = dir.path();
            fs::write(root.join("source.rs"), "source")?;
            fs::write(root.join(".env"), "secret")?;
            fs::create_dir(root.join("folder"))?;
            symlink("/etc/passwd", root.join("link"))?;
            fs::hard_link(
                root.join(".env"),
                root.join("hard-link"),
            )?;
            let project = ProjectRoot::new(root)?;
            assert_eq!(
                project_target(&project, root, None)?,
                root
            );
            assert_eq!(
                project_target(
                    &project,
                    root,
                    Some("source.rs")
                )?,
                root.join("source.rs")
            );
            for path in [
                "../outside",
                "/etc/passwd",
                ".env",
                "private.key",
                "link",
                "hard-link",
                "folder",
                "missing",
                "source.rs:1",
            ] {
                assert!(
                    project_target(
                        &project,
                        root,
                        Some(path)
                    )
                    .is_err(),
                    "{path}"
                );
            }
            Ok(())
        }

        #[test]
        fn child_receives_only_desktop_environment_and_fixed_path()
        -> Result<()> {
            let trusted = tempfile::tempdir()?;
            let fake = trusted.path().join("fake");
            write_executable(
                &fake,
                r#"#!/bin/sh
[ "$DISPLAY" = ':42' ] && [ "$HOME" = '/test/home' ] &&
[ "$PATH" = '/usr/local/bin:/usr/bin:/bin' ] &&
[ -z "${OPENAI_API_KEY+x}${LD_PRELOAD+x}${VSCODE_IPC_HOOK_CLI+x}" ]
"#,
            )?;
            let mut command =
                desktop_command(&fake, &[], |name| {
                    Some(
                        match name {
                            "DISPLAY" => ":42",
                            "HOME" => "/test/home",
                            _ => "must not be forwarded",
                        }
                        .into(),
                    )
                })?;
            assert!(command.status()?.success());
            Ok(())
        }

        #[tokio::test]
        async fn opens_with_fake_executable_and_reports_launch_failures()
        -> Result<()> {
            let trusted = tempfile::tempdir()?;
            let project = tempfile::tempdir()?;
            let fake = trusted.path().join("fake");
            let log = trusted.path().join("argv");
            let workspace = Workspace {
                folder: project
                    .path()
                    .to_str()
                    .unwrap()
                    .into(),
                ..Workspace::default()
            };
            let name = "-source file.rs";
            let target =
                project.path().canonicalize()?.join(name);
            fs::write(&target, "source")?;
            let mut pref = custom(&fake);
            pref.args = vec![
                log.to_str().unwrap().into(),
                "{path}".into(),
                "literal ; $HOME".into(),
            ];
            write_executable(
                &fake,
                "#!/bin/sh\nprintf '%s\\n' \"$PWD\" \"$2\" \"$3\" > \"$1\"\n",
            )?;
            open(&workspace, Some(name), &pref).await?;
            assert_eq!(
                fs::read_to_string(&log)?,
                format!(
                    "/\n{}\nliteral ; $HOME\n",
                    target.display()
                )
            );
            write_executable(
                &fake,
                "#!/bin/sh\nexit 17\n",
            )?;
            assert!(
                open(&workspace, None, &pref)
                    .await
                    .unwrap_err()
                    .to_string()
                    .contains("17")
            );
            write_executable(&fake, "exit 0\n")?;
            let err = open(&workspace, None, &pref)
                .await
                .unwrap_err();
            assert_eq!(
                err.downcast_ref::<io::Error>()
                    .and_then(io::Error::raw_os_error),
                Some(libc::ENOEXEC)
            );
            Ok(())
        }

        #[tokio::test]
        async fn returns_while_editor_remains_open()
        -> Result<()> {
            let trusted = tempfile::tempdir()?;
            let project = tempfile::tempdir()?;
            let fake = trusted.path().join("fake");
            let release = trusted.path().join("release");
            let done = trusted.path().join("done");
            write_executable(
                &fake,
                r#"#!/bin/sh
[ -d "$3" ] || exit 1
attempt=0
while [ ! -f "$1" ]; do
    [ "$attempt" -lt 150 ] || exit 2
    sleep 0.02
    attempt=$((attempt + 1))
done
: > "$2"
"#,
            )?;
            let workspace = Workspace {
                folder: project
                    .path()
                    .to_str()
                    .unwrap()
                    .into(),
                ..Workspace::default()
            };
            let mut pref = custom(&fake);
            pref.args = vec![
                release.to_str().unwrap().into(),
                done.to_str().unwrap().into(),
            ];
            open(&workspace, None, &pref).await?;
            assert!(!done.exists());
            fs::write(release, "")?;
            tokio::time::timeout(
                Duration::from_secs(2),
                async {
                    while !done.exists() {
                        tokio::time::sleep(
                            Duration::from_millis(10),
                        )
                        .await;
                    }
                },
            )
            .await?;
            Ok(())
        }
    }
}
