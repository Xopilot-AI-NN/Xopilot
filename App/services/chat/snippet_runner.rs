use anyhow::{Result, bail};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Rhai,
    Rust,
}
impl Language {
    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "rhai" => Some(Self::Rhai),
            "rust" | "rs" => Some(Self::Rust),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Done,
    Error,
    Stopped,
    Limit,
}

#[derive(Clone)]
pub struct Output {
    pub status: Status,
    pub text: String,
    pub line: Option<usize>,
}

pub async fn available(language: Language) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        linux::available(language).await
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = language;
        bail!(
            "Изолированный запуск доступен только на Linux"
        )
    }
}

pub async fn run(
    language: Language,
    code: String,
    token: CancellationToken,
) -> Result<Output> {
    #[cfg(target_os = "linux")]
    {
        linux::run(language, code, token).await
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (language, code, token);
        bail!(
            "Изолированный запуск доступен только на Linux"
        )
    }
}

#[cfg(target_os = "linux")]
pub use linux::worker_entry;

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use anyhow::{Context, ensure};
    use std::{
        collections::BTreeSet,
        os::unix::{
            fs::PermissionsExt, process::CommandExt,
        },
        path::{Path, PathBuf},
        process::Stdio,
        time::Duration,
    };
    use tokio::{
        io::{AsyncReadExt, BufReader},
        process::Command,
    };

    const BWRAP: &str = "/usr/bin/bwrap";
    const WORKER: &str = "--xopilot-snippet-worker";
    const OUTPUT_LIMIT: usize = 32 * 1024;
    const MB: u64 = 1024 * 1024;

    fn limits(
        memory: u64,
        cpu: u64,
    ) -> std::io::Result<()> {
        for (resource, bound) in [
            (libc::RLIMIT_AS, memory * MB),
            (libc::RLIMIT_CPU, cpu),
            (libc::RLIMIT_FSIZE, 16 * MB),
            (libc::RLIMIT_CORE, 0),
            (libc::RLIMIT_NOFILE, 64),
        ] {
            let limit = libc::rlimit {
                rlim_cur: bound,
                rlim_max: bound,
            };
            if unsafe { libc::setrlimit(resource, &limit) }
                != 0
            {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(())
    }

    fn bind(
        command: &mut Command,
        source: &Path,
        target: &Path,
    ) {
        command.arg("--ro-bind").arg(source).arg(target);
    }

    fn root(path: &Path) -> bool {
        ["/usr/lib", "/usr/lib64", "/lib", "/lib64"]
            .iter()
            .any(|dir| path.starts_with(dir))
    }

    async fn libraries(
        binary: &Path,
    ) -> Result<BTreeSet<PathBuf>> {
        // Только для собственного исполняемого файла; никогда не для компилятора или сниппета.
        let mut command = Command::new("/usr/bin/ldd");
        command
            .arg(binary)
            .env_clear()
            .stdin(Stdio::null())
            .kill_on_drop(true);
        let result = tokio::time::timeout(
            Duration::from_secs(3),
            command.output(),
        )
        .await??;
        ensure!(
            result.status.success(),
            "Не удалось определить системные библиотеки песочницы"
        );
        let text = std::str::from_utf8(&result.stdout)?;
        ensure!(
            !text.contains("not found"),
            "Песочница: не хватает системных библиотек"
        );
        let mut paths = BTreeSet::new();
        for line in text.lines() {
            if let Some((alias, _)) = line.split_once("=>")
            {
                let alias = Path::new(alias.trim());
                if alias.is_absolute()
                    && root(alias)
                    && root(&alias.canonicalize()?)
                {
                    paths.insert(alias.to_owned());
                }
            }
            let part = line
                .split_once("=>")
                .map_or(line, |(_, right)| right)
                .trim();
            let Some((path, _)) = part.rsplit_once(" (0x")
            else {
                continue;
            };
            let path = PathBuf::from(path);
            if !path.is_absolute() {
                continue;
            }
            let resolved = path.canonicalize()?;

            ensure!(
                root(&path) && root(&resolved),
                "Песочница: библиотека находится вне системного каталога"
            );
            paths.insert(path);
        }
        ensure!(
            !paths.is_empty(),
            "Песочница не нашла системных библиотек"
        );
        Ok(paths)
    }

    fn sandbox(
        memory: u64,
        seconds: u64,
    ) -> Result<Command> {
        sandbox_at(Path::new(BWRAP), memory, seconds)
    }

    fn sandbox_at(
        path: &Path,
        memory: u64,
        seconds: u64,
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
                "/tmp",
            ])
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // Из приложения передаются только стандартные потоки; остальное закрывается на exec.
        unsafe {
            command.pre_exec(move || {
                if libc::syscall(
                    libc::SYS_close_range,
                    3u32,
                    u32::MAX,
                    4u32,
                ) != 0
                {
                    return Err(
                        std::io::Error::last_os_error(),
                    );
                }
                limits(memory, seconds)
            });
        }
        Ok(command)
    }

    async fn worker(command: &mut Command) -> Result<()> {
        let myself =
            std::env::current_exe()?.canonicalize()?;
        for path in libraries(&myself).await? {
            bind(command, &path, &path);
        }
        bind(
            command,
            &myself,
            Path::new("/xopilot-worker"),
        );
        Ok(())
    }

    async fn execute(
        mut command: Command,
        token: &CancellationToken,
        duration: Duration,
    ) -> Result<Output> {
        if token.is_cancelled() {
            return Ok(Output {
                status: Status::Stopped,
                text: String::new(),
                line: None,
            });
        }
        let mut child = command.spawn().context(
            "Не удалось запустить изолированный процесс",
        )?;
        let mut out = BufReader::new(
            child.stdout.take().context("Нет stdout")?,
        );
        let mut err = BufReader::new(
            child.stderr.take().context("Нет stderr")?,
        );
        let (mut text, mut errors) =
            (Vec::<u8>::new(), Vec::<u8>::new());
        let timer = tokio::time::sleep(duration);
        tokio::pin!(timer);
        let (mut out_closed, mut err_closed) =
            (false, false);
        let (mut bytes, mut err_bytes) =
            ([0u8; 2048], [0u8; 2048]);
        let status = loop {
            tokio::select! {
                biased;
                _ = token.cancelled() => break Status::Stopped,
                _ = &mut timer => break Status::Limit,
                result = out.read(&mut bytes), if !out_closed => {
                    let n = result?; out_closed = n == 0;
                    if n > 0 { text.extend_from_slice(&bytes[..n]); }
                }
                result = err.read(&mut err_bytes), if !err_closed => {
                    let n = result?; err_closed = n == 0;
                    if n > 0 { errors.extend_from_slice(&err_bytes[..n]); }
                }
                result = child.wait(), if out_closed && err_closed => {
                    let result = result?;
                    use std::os::unix::process::ExitStatusExt;
                    break if result.success() { Status::Done }
                        else if matches!(result.signal(), Some(libc::SIGXCPU | libc::SIGXFSZ | libc::SIGKILL)) || matches!(result.code(), Some(125 | 137 | 152 | 153)) { Status::Limit }
                        else { Status::Error };
                }
            }
            if text.len() + errors.len() > OUTPUT_LIMIT {
                break Status::Limit;
            }
        };
        if matches!(status, Status::Stopped | Status::Limit)
        {
            let _ = child.start_kill();
            let _ = child.wait().await;
        }
        let mut line = None;
        let mut error_text = String::new();
        for row in String::from_utf8_lossy(&errors).lines()
        {
            if let Some(position) =
                row.strip_prefix("XOPILOT_LINE:")
            {
                line = position.parse().ok();
                continue;
            }
            if let Ok(value) = serde_json::from_str::<
                serde_json::Value,
            >(row)
            {
                line = line.or_else(|| {
                    value["spans"].as_array()?.iter().find(
                        |span| {
                            span["is_primary"] == true
                                && span["file_name"]
                                    == "/input"
                        },
                    )?["line_start"]
                        .as_u64()
                        .map(|n| n as usize)
                });
                if let Some(rendered) =
                    value["rendered"].as_str()
                {
                    error_text.push_str(rendered);
                    continue;
                }
            }
            error_text.push_str(row);
            error_text.push('\n');
        }
        text.extend_from_slice(error_text.as_bytes());
        text.truncate(OUTPUT_LIMIT);
        Ok(Output {
            status,
            text: String::from_utf8_lossy(&text)
                .into_owned(),
            line,
        })
    }

    struct RustTools {
        sysroot: PathBuf,
        triple: &'static str,
        glibc: PathBuf,
    }
    impl RustTools {
        fn find() -> Result<Self> {
            let triple = match std::env::consts::ARCH {
                "x86_64" => "x86_64-unknown-linux-gnu",
                "aarch64" => "aarch64-unknown-linux-gnu",
                _ => bail!(
                    "Rust: архитектура пока не поддерживается"
                ),
            };
            let home = dirs::home_dir().context("Не найден домашний каталог для поиска Rust toolchain")?;
            let sysroot = home
                .join(".rustup/toolchains")
                .join(format!("stable-{triple}"));
            let root = sysroot.canonicalize().context("Rust: нужен установленный stable toolchain из rustup")?;
            ensure!(root.join("bin/rustc").is_file() && root.join(format!("lib/rustlib/{triple}/bin/rust-lld")).is_file(), "Rust: нужен rustc с rust-lld");
            let multiarch = format!(
                "{}-linux-gnu",
                std::env::consts::ARCH
            );
            let glibc = [
                PathBuf::from("/usr/lib").join(multiarch),
                "/usr/lib".into(),
            ]
            .into_iter()
            .find(|root| {
                root.join("Scrt1.o").is_file()
                    && root.join("libc.so").is_file()
            })
            .context(
                "Rust: не найдены файлы разработчика glibc",
            )?;
            Ok(Self {
                sysroot: root,
                triple,
                glibc,
            })
        }

        async fn compile_command(
            &self,
            source: &Path,
            output: &Path,
        ) -> Result<Command> {
            let mut command = sandbox(3072, 12)?;
            command.args([
                "--setenv",
                "LD_LIBRARY_PATH",
                "/toolchain/lib",
            ]);
            let rustc = self.sysroot.join("bin/rustc");
            // Не исполняем rustc даже ради определения зависимостей вне песочницы.
            for name in [
                "libc.so.6",
                "libm.so.6",
                "libpthread.so.0",
                "libdl.so.2",
                "librt.so.1",
                "libgcc_s.so.1",
                "libz.so.1",
                "libstdc++.so.6",
                "libzstd.so.1",
            ] {
                for dir in [
                    &self.glibc,
                    Path::new("/usr/lib"),
                    Path::new("/lib"),
                ] {
                    let path = dir.join(name);
                    if path.is_file() {
                        bind(&mut command, &path, &path);
                    }
                }
            }
            bind(
                &mut command,
                &rustc,
                Path::new("/toolchain/bin/rustc"),
            );
            // Только поставляемые компоненты компилятора и стандартная библиотека.
            bind(
                &mut command,
                &self.sysroot.join("lib"),
                Path::new("/toolchain/lib"),
            );
            for file in [
                "Scrt1.o",
                "crti.o",
                "crtn.o",
                "libc.so",
                "libc.so.6",
                "libc_nonshared.a",
                "libm.so",
                "libm.so.6",
                "libmvec.so.1",
                "libpthread.a",
                "libdl.a",
                "librt.a",
                "libutil.a",
                "libgcc_s.so.1",
                "ld-linux-x86-64.so.2",
                "ld-linux-aarch64.so.1",
            ] {
                let path = self.glibc.join(file);
                if path.is_file() {
                    bind(&mut command, &path, &path);
                }
            }
            for dir in ["/lib64", "/lib", "/usr/lib64"] {
                for name in [
                    "ld-linux-x86-64.so.2",
                    "ld-linux-aarch64.so.1",
                ] {
                    let path = Path::new(dir).join(name);
                    // Может быть абсолютным путём из linker-script glibc.
                    if path.is_file() {
                        bind(&mut command, &path, &path);
                    }
                }
            }
            let gcc = self.glibc.join("libgcc_s.so");
            if gcc.is_file() {
                bind(&mut command, &gcc, &gcc);
            } else {
                command
                    .arg("--symlink")
                    .arg("libgcc_s.so.1")
                    .arg(gcc);
            }
            bind(&mut command, source, Path::new("/input"));
            command
                .arg("--bind")
                .arg(output)
                .arg("/output");
            let loader =
                if self.triple.starts_with("x86_64") {
                    "/lib64/ld-linux-x86-64.so.2"
                } else {
                    "/lib/ld-linux-aarch64.so.1"
                };
            command.args(["--", "/toolchain/bin/rustc", "/input", "--crate-name", "snippet", "--edition=2024", "--error-format=json", "--sysroot=/toolchain", "-o", "/output/program", "-Cdebuginfo=0", "-Clinker-flavor=ld.lld", "-Cpanic=abort"])
                .arg(format!("-Clinker=/toolchain/lib/rustlib/{}/bin/rust-lld", self.triple))
                .arg(format!("-Clink-arg=-L{}", self.glibc.display()))
                .arg(format!("-Clink-arg=--dynamic-linker={loader}"));
            for name in ["Scrt1.o", "crti.o", "crtn.o"] {
                command.arg(format!(
                    "-Clink-arg={}",
                    self.glibc.join(name).display()
                ));
            }
            Ok(command)
        }
    }

    pub async fn available(
        language: Language,
    ) -> Result<()> {
        use tokio::sync::OnceCell;
        static RHAI: OnceCell<
            std::result::Result<(), String>,
        > = OnceCell::const_new();
        static RUST: OnceCell<
            std::result::Result<(), String>,
        > = OnceCell::const_new();
        let entry = if language == Language::Rhai {
            &RHAI
        } else {
            &RUST
        };
        let status = entry
            .get_or_init(|| async {
                probe(language)
                    .await
                    .map_err(|error| error.to_string())
            })
            .await;
        status.clone().map_err(anyhow::Error::msg)
    }

    async fn probe(language: Language) -> Result<()> {
        let mut command = sandbox(768, 2)?;
        worker(&mut command).await?;
        command.args([
            "--",
            "/xopilot-worker",
            WORKER,
            "probe",
        ]);
        let outcome = execute(
            command,
            &CancellationToken::new(),
            Duration::from_secs(3),
        )
        .await?;
        ensure!(
            outcome.status == Status::Done
                && outcome.text == "XOPILOT_SANDBOX_OK\n",
            "Песочница Bubblewrap недоступна на этой системе: {}",
            outcome
                .text
                .trim()
                .chars()
                .take(240)
                .collect::<String>()
        );
        if language == Language::Rust {
            let output = run(
                Language::Rust,
                "fn main() {}".into(),
                CancellationToken::new(),
            )
            .await?;
            ensure!(
                output.status == Status::Done,
                "Rust недоступен: изолированная проверка компилятора не прошла: {}",
                output
                    .text
                    .chars()
                    .take(400)
                    .collect::<String>()
            );
        }
        Ok(())
    }

    pub async fn run(
        language: Language,
        code: String,
        token: CancellationToken,
    ) -> Result<Output> {
        ensure!(code.len() <= super::super::code_blocks::MAX_CODE_BYTES, "Код превышает 128 КиБ");
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("source");
        std::fs::write(&source, code)?;
        let mut command = sandbox(768, 3)?;
        worker(&mut command).await?;
        match language {
            Language::Rhai => {
                bind(
                    &mut command,
                    &source,
                    Path::new("/input"),
                );
                command.args([
                    "--",
                    "/xopilot-worker",
                    WORKER,
                    "rhai",
                ]);
            }
            Language::Rust => {
                let tools = RustTools::find()?;
                let output = execute(
                    tools
                        .compile_command(
                            &source,
                            temp.path(),
                        )
                        .await?,
                    &token,
                    Duration::from_secs(15),
                )
                .await?;
                if output.status != Status::Done {
                    return Ok(output);
                }
                let binary = temp.path().join("program");
                let metadata = binary.symlink_metadata()?;
                ensure!(
                    metadata.is_file()
                        && metadata.permissions().mode()
                            & 0o111
                            != 0,
                    "Компилятор не создал программу"
                );
                bind(
                    &mut command,
                    &binary,
                    Path::new("/program"),
                );
                command.args([
                    "--",
                    "/xopilot-worker",
                    WORKER,
                    "native",
                ]);
            }
        }
        execute(command, &token, Duration::from_secs(4))
            .await
    }

    #[cfg(test)]
    #[test]
    fn no_bubblewrap_means_no_execution_command() {
        let dir = tempfile::tempdir().unwrap();
        assert!(
            sandbox_at(
                &dir.path().join("absent-bwrap"),
                768,
                2
            )
            .is_err()
        );
    }

    pub fn worker_entry() {
        let mut args = std::env::args_os().skip(1);
        if args.next().as_deref()
            != Some(std::ffi::OsStr::new(WORKER))
        {
            return;
        }
        let result = (|| -> Result<i32> {
            ensure!(
                !Path::new("/proc/self").exists()
                    && std::env::current_dir()?
                        == Path::new("/tmp"),
                "Запуск вне песочницы запрещён"
            );
            match args
                .next()
                .and_then(|mode| mode.into_string().ok())
                .as_deref()
            {
                Some("probe") => {
                    println!("XOPILOT_SANDBOX_OK");
                    Ok(0)
                }
                Some("rhai") => {
                    let code =
                        std::fs::read_to_string("/input")?;
                    let mut engine = rhai::Engine::new();
                    engine
                        .set_max_operations(1_000_000)
                        .set_max_string_size(64 * 1024)
                        .set_max_array_size(4096)
                        .set_max_map_size(1024)
                        .set_max_call_levels(32)
                        .set_max_expr_depths(64, 32);
                    match engine
                        .eval::<rhai::Dynamic>(&code)
                    {
                        Ok(value) => {
                            if !value.is_unit() {
                                println!("{value}");
                            }
                            Ok(0)
                        }
                        Err(error) => {
                            if let Some(line) =
                                error.position().line()
                            {
                                eprintln!(
                                    "XOPILOT_LINE:{line}"
                                );
                            }
                            eprintln!("{error}");
                            Ok(if matches!(*error, rhai::EvalAltResult::ErrorTooManyOperations(_) | rhai::EvalAltResult::ErrorDataTooLarge(..) | rhai::EvalAltResult::ErrorStackOverflow(_)) { 125 } else { 1 })
                        }
                    }
                }
                Some("native") => {
                    let limit = libc::rlimit {
                        rlim_cur: 0,
                        rlim_max: 0,
                    };
                    ensure!(
                        unsafe {
                            libc::setrlimit(
                                libc::RLIMIT_NPROC,
                                &limit,
                            )
                        } == 0,
                        "Не удалось запретить создание процессов"
                    );
                    ensure!(
                        unsafe { libc::geteuid() } != 0,
                        "Нативный код нельзя запускать от root"
                    );
                    let error = std::process::Command::new(
                        "/program",
                    )
                    .env_clear()
                    .exec();
                    Err(error.into())
                }
                _ => bail!("Неизвестный режим исполнения"),
            }
        })();
        std::process::exit(match result {
            Ok(code) => code,
            Err(error) => {
                eprintln!("{error:#}");
                1
            }
        });
    }
}
