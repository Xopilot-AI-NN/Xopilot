// Описание: Адаптеры языков и совместимость карточек чата с Runtime.
use super::execution::{Chunk, Termination};
use anyhow::Result;
#[cfg(not(target_os = "android"))]
use anyhow::bail;
#[cfg(target_os = "android")]
#[path = "snippet_android.rs"]
mod android;
use tokio::sync::mpsc::UnboundedSender;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Rhai,
    Rust,
    Python,
    JavaScript,
    TypeScript,
}
impl Language {
    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "rhai" => Some(Self::Rhai),
            "rust" | "rs" => Some(Self::Rust),
            "python" | "py" => Some(Self::Python),
            "javascript" | "js" => Some(Self::JavaScript),
            "typescript" | "ts" => Some(Self::TypeScript),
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
    pub termination: Termination,
}

pub struct Request {
    pub language: Language,
    pub code: String,
    pub args: Vec<String>,
    pub stdin: Vec<u8>,
}

pub async fn available(language: Language) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        linux::available(language).await
    }
    #[cfg(target_os = "android")]
    {
        let _ = language;
        Ok(())
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android"
    )))]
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
    run_streaming(
        Request {
            language,
            code,
            args: Vec::new(),
            stdin: Vec::new(),
        },
        token,
        None,
    )
    .await
}

/// Присылает ограниченные байтовые фрагменты stdout/stderr до завершения процесса.
pub async fn run_streaming(
    request: Request,
    token: CancellationToken,
    events: Option<UnboundedSender<Chunk>>,
) -> Result<Output> {
    #[cfg(target_os = "linux")]
    {
        linux::run(request, &token, events.as_ref()).await
    }
    #[cfg(target_os = "android")]
    {
        android::run(request, token, events).await
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android"
    )))]
    {
        let _ = (request, token, events);
        bail!(
            "Изолированный запуск доступен только на Linux"
        )
    }
}

#[cfg(target_os = "linux")]
pub use linux::worker_entry;

#[cfg(target_os = "linux")]
mod linux {
    use super::super::execution::{
        OUTPUT_LIMIT, ResultData, execute,
        sandbox::{
            bind, bind_system_runtime, sandbox,
            system_library,
        },
    };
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
        process::Command,
        sync::{OnceCell, Semaphore, SemaphorePermit},
    };

    const WORKER: &str = "--xopilot-snippet-worker";
    const INPUT_LIMIT: usize = 64 * 1024;
    static SLOTS: Semaphore = Semaphore::const_new(2);

    async fn slot(
        token: &CancellationToken,
    ) -> Option<SemaphorePermit<'static>> {
        tokio::select! {
            biased;
            _ = token.cancelled() => None,
            permit = SLOTS.acquire() => permit.ok(),
        }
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
                    && system_library(alias)
                    && system_library(
                        &alias.canonicalize()?,
                    )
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
                system_library(&path)
                    && system_library(&resolved),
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

        fn compile_command(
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
            command.args(["--remount-ro", "/", "--", "/toolchain/bin/rustc", "/input", "--crate-name", "snippet", "--edition=2024", "--error-format=json", "--sysroot=/toolchain", "-o", "/output/program", "-Cdebuginfo=0", "-Clinker-flavor=ld.lld", "-Cpanic=abort"])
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
        static SANDBOX: OnceCell<()> =
            OnceCell::const_new();
        static LANGUAGES: [OnceCell<()>; 5] =
            [const { OnceCell::const_new() }; 5];
        SANDBOX.get_or_try_init(probe).await?;
        let entry = &LANGUAGES[match language {
            Language::Rhai => 0,
            Language::Rust => 1,
            Language::Python => 2,
            Language::JavaScript => 3,
            Language::TypeScript => 4,
        }];
        entry.get_or_try_init(|| async {
            let code = match language {
                Language::Rhai => return Ok(()),
                Language::Rust => "fn main() {}",
                Language::Python => "assert 2 + 2 == 4",
                Language::JavaScript => "if (2 + 2 !== 4) throw Error();",
                Language::TypeScript => "const answer: number = 4; if (answer !== 4) throw Error();",
            };
            let output = super::run(language, code.into(), CancellationToken::new()).await?;
            ensure!(output.status == Status::Done,
                "{language:?}: проверка исполнителя в песочнице не прошла: {}",
                output.text.chars().take(400).collect::<String>());
            Ok::<_, anyhow::Error>(())
        }).await?;
        Ok(())
    }

    async fn probe() -> Result<()> {
        let token = CancellationToken::new();
        let _slot = slot(&token).await;
        let mut command = sandbox(768, 2)?;
        worker(&mut command).await?;
        command.args([
            "--remount-ro",
            "/",
            "--",
            "/xopilot-worker",
            WORKER,
            "probe",
        ]);
        let outcome = execute(
            command,
            &[],
            None,
            &token,
            Duration::from_secs(3),
        )
        .await?;
        ensure!(
            outcome.end == Termination::Exited(0)
                && outcome.stdout
                    == b"XOPILOT_SANDBOX_OK\n",
            "Песочница Bubblewrap недоступна на этой системе: {}",
            String::from_utf8_lossy(&outcome.stderr)
                .trim()
                .chars()
                .take(240)
                .collect::<String>()
        );
        Ok(())
    }

    #[derive(Clone, Copy)]
    enum Diagnostics {
        None,
        Rhai,
        Rust,
    }

    fn present(
        result: ResultData,
        diagnostics: Diagnostics,
    ) -> Output {
        let status = match result.end {
            Termination::Exited(0) => Status::Done,
            Termination::Cancelled => Status::Stopped,
            Termination::TimedOut
            | Termination::OutputLimit => Status::Limit,
            Termination::Signaled(
                libc::SIGXCPU
                | libc::SIGXFSZ
                | libc::SIGKILL,
            )
            | Termination::Exited(137 | 152 | 153) => {
                Status::Limit
            }
            Termination::Exited(125)
                if matches!(
                    diagnostics,
                    Diagnostics::Rhai
                ) =>
            {
                Status::Limit
            }
            _ => Status::Error,
        };
        let mut line = None;
        let mut errors = String::new();
        for row in String::from_utf8_lossy(&result.stderr)
            .split_inclusive('\n')
        {
            if matches!(diagnostics, Diagnostics::Rhai)
                && let Some(position) =
                    row.strip_prefix("XOPILOT_LINE:")
            {
                line = position.trim_end().parse().ok();
                continue;
            }
            if matches!(diagnostics, Diagnostics::Rust)
                && let Ok(value) = serde_json::from_str::<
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
                    errors.push_str(rendered);
                    continue;
                }
            }
            errors.push_str(row);
        }
        let mut text =
            String::from_utf8_lossy(&result.stdout)
                .into_owned();
        text.push_str(&errors);
        text.truncate(
            text.floor_char_boundary(OUTPUT_LIMIT),
        );
        Output {
            status,
            text,
            line,
            termination: result.end,
        }
    }

    fn system_interpreter(path: &Path) -> Result<PathBuf> {
        let runtime = path.canonicalize().with_context(|| format!(
            "Исполнитель {} не установлен. Установите системный пакет Python или Node.js (в зависимости от языка).",
            path.display()
        ))?;
        ensure!(
            runtime.starts_with("/usr/bin")
                && runtime.is_file()
                && runtime.metadata()?.permissions().mode()
                    & 0o111
                    != 0,
            "Исполнитель должен быть системным исполняемым файлом в /usr/bin"
        );
        Ok(runtime)
    }

    pub async fn run(
        request: Request,
        token: &CancellationToken,
        events: Option<&UnboundedSender<Chunk>>,
    ) -> Result<Output> {
        let Request {
            language,
            code,
            args,
            stdin,
        } = request;
        ensure!(code.len() <= super::super::code_blocks::MAX_CODE_BYTES, "Код превышает 128 КиБ");
        ensure!(
            stdin.len() <= INPUT_LIMIT,
            "Стандартный ввод превышает 64 КиБ"
        );
        ensure!(
            args.len() <= 63
                && args.iter().all(|arg| arg.len() <= 1024
                    && !arg.contains('\0')),
            "Нужно не более 63 аргументов до 1 КиБ без нулевых байтов"
        );
        let Some(_slot) = slot(token).await else {
            return Ok(Output {
                status: Status::Stopped,
                text: String::new(),
                line: None,
                termination: Termination::Cancelled,
            });
        };
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("source");
        tokio::fs::write(&source, code).await?;
        // V8 резервирует больше виртуальной памяти, чем Python или отдельный Rust-сниппет.
        let memory = match language {
            Language::JavaScript | Language::TypeScript => {
                3072
            }
            _ => 768,
        };
        let mut command = sandbox(memory, 3)?;
        let diagnostics = match language {
            Language::Rhai => {
                worker(&mut command).await?;
                bind(
                    &mut command,
                    &source,
                    Path::new("/input"),
                );
                command.args([
                    "--remount-ro",
                    "/",
                    "--",
                    "/xopilot-worker",
                    WORKER,
                    "rhai",
                ]);
                Diagnostics::Rhai
            }
            Language::Rust => {
                let tools = RustTools::find()?;
                let build = temp.path().join("build");
                tokio::fs::create_dir(&build).await?;
                let output = execute(
                    tools
                        .compile_command(&source, &build)?,
                    &[],
                    events,
                    token,
                    Duration::from_secs(15),
                )
                .await?;
                if output.end != Termination::Exited(0) {
                    return Ok(present(
                        output,
                        Diagnostics::Rust,
                    ));
                }
                let binary = build.join("program");
                let metadata = binary.symlink_metadata()?;
                ensure!(
                    metadata.is_file()
                        && metadata.permissions().mode()
                            & 0o111
                            != 0,
                    "Компилятор не создал программу"
                );
                worker(&mut command).await?;
                bind(
                    &mut command,
                    &binary,
                    Path::new("/program"),
                );
                command.args([
                    "--remount-ro",
                    "/",
                    "--",
                    "/xopilot-worker",
                    WORKER,
                    "native",
                ]);
                Diagnostics::None
            }
            Language::Python => {
                let python = Path::new("/usr/bin/python3");
                let binary = system_interpreter(python)
                    .context("Python недоступен")?;
                bind_system_runtime(&mut command)?;
                bind(
                    &mut command,
                    &std::env::current_exe()?
                        .canonicalize()?,
                    Path::new("/xopilot-worker"),
                );
                bind(&mut command, &binary, python);
                bind(
                    &mut command,
                    &source,
                    Path::new("/input.py"),
                );
                command.args([
                    "--remount-ro",
                    "/",
                    "--",
                    "/xopilot-worker",
                    WORKER,
                    "python",
                ]);
                Diagnostics::None
            }
            Language::JavaScript | Language::TypeScript => {
                let node = Path::new("/usr/bin/node");
                let binary = system_interpreter(node).context("Нужен системный Node.js с поддержкой permission model и запуска TypeScript (22.18+)")?;
                bind_system_runtime(&mut command)?;
                bind(&mut command, &binary, node);
                let entry =
                    if language == Language::TypeScript {
                        "/input.ts"
                    } else {
                        "/input.js"
                    };
                bind(
                    &mut command,
                    &source,
                    Path::new(entry),
                );
                command
                    .args([
                        "--remount-ro",
                        "/",
                        "--",
                        "/usr/bin/node",
                        "--permission",
                        "--v8-pool-size=2",
                        "--max-old-space-size=128",
                    ])
                    .arg(format!("--allow-fs-read={entry}"))
                    .args(["--", entry]);
                Diagnostics::None
            }
        };
        command.args(args);
        let output = execute(
            command,
            &stdin,
            events,
            token,
            Duration::from_secs(4),
        )
        .await?;
        Ok(present(output, diagnostics))
    }

    #[cfg(test)]
    #[test]
    fn missing_system_interpreter_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let interpreter =
            dir.path().join("absent-interpreter");
        let error =
            system_interpreter(&interpreter).unwrap_err();
        assert!(
            error.to_string().contains("не установлен")
        );
        assert!(
            error
                .to_string()
                .contains("absent-interpreter")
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
                    use std::io::Read;
                    let mut stdin = String::new();
                    std::io::stdin().take(INPUT_LIMIT as u64 + 1).read_to_string(&mut stdin)
                        .context("Rhai ожидает текстовый UTF-8 во входном потоке")?;
                    ensure!(
                        stdin.len() <= INPUT_LIMIT,
                        "Стандартный ввод превышает 64 КиБ"
                    );
                    let argv: rhai::Array = args
                        .map(|arg| {
                            rhai::Dynamic::from(
                                arg.to_string_lossy()
                                    .into_owned(),
                            )
                        })
                        .collect();
                    let mut scope = rhai::Scope::new();
                    scope
                        .push_constant("argv", argv)
                        .push_constant("stdin", stdin);
                    match engine
                        .eval_with_scope::<rhai::Dynamic>(
                            &mut scope, &code,
                        ) {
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
                Some(mode @ ("native" | "python")) => {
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
                    let mut program = if mode == "native" {
                        std::process::Command::new(
                            "/program",
                        )
                    } else {
                        let mut python =
                            std::process::Command::new(
                                "/usr/bin/python3",
                            );
                        python.args([
                            "-I",
                            "-S",
                            "-B",
                            "-u",
                            "/input.py",
                        ]);
                        python
                    };
                    let error = program
                        .env_clear()
                        .args(args)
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
