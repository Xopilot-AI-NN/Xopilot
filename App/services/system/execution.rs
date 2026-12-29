// Описание: Общий протокол вывода и надзор за процессами изолированного запуска.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Stream {
    Stdout,
    Stderr,
}

#[derive(Clone, Debug)]
pub struct Chunk {
    pub stream: Stream,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Termination {
    Exited(i32),
    Signaled(i32),
    Cancelled,
    TimedOut,
    OutputLimit,
}

#[cfg(target_os = "linux")]
#[path = "execution_sandbox.rs"]
pub(super) mod sandbox;

/// Only for the user-operated local shell. Never pass the app's
/// credentials, test bridge or open descriptors to project commands.
#[cfg(target_os = "linux")]
pub(crate) fn prepare_local_terminal(
    command: &mut tokio::process::Command,
) {
    command.process_group(0).env_clear();
    for key in [
        "HOME", "USER", "LOGNAME", "SHELL", "PATH", "LANG",
        "LC_ALL", "LC_CTYPE", "TZ", "TMPDIR", "TERM",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    // SAFETY: only the close_range syscall runs before exec.
    unsafe { command.pre_exec(sandbox::cloexec_extra_fds) };
}

#[cfg(target_os = "linux")]
mod supervisor {
    use super::*;
    use anyhow::{Context, Result};
    use std::{
        os::unix::process::ExitStatusExt, process::Stdio,
        time::Duration,
    };
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        process::Command,
        sync::mpsc::{Receiver, UnboundedSender},
    };
    use tokio_util::sync::CancellationToken;

    pub(in crate::services) const OUTPUT_LIMIT: usize =
        32 * 1024;

    pub(in crate::services) struct ResultData {
        pub end: Termination,
        pub stdout: Vec<u8>,
        pub stderr: Vec<u8>,
    }

    pub(in crate::services) struct InputFrame {
        pub data: Vec<u8>,
        pub eof: bool,
    }

    enum Input<'a> {
        Once(&'a [u8]),
        Interactive(Receiver<InputFrame>),
    }

    pub(in crate::services) async fn execute(
        command: Command,
        input: &[u8],
        events: Option<&UnboundedSender<Chunk>>,
        token: &CancellationToken,
        duration: Duration,
    ) -> Result<ResultData> {
        process(
            command,
            Input::Once(input),
            &|chunk| {
                if let Some(events) = events {
                    let _ = events.send(chunk);
                }
            },
            &|_| {},
            token,
            duration,
        )
        .await
    }

    pub(in crate::services) async fn execute_managed(
        command: Command,
        input: Receiver<InputFrame>,
        output: &(dyn Fn(Chunk) + Sync),
        spawned: &(dyn Fn(u32) + Sync),
        token: &CancellationToken,
        duration: Duration,
    ) -> Result<ResultData> {
        process(
            command,
            Input::Interactive(input),
            output,
            spawned,
            token,
            duration,
        )
        .await
    }

    async fn process(
        mut command: Command,
        input: Input<'_>,
        output: &(dyn Fn(Chunk) + Sync),
        spawned: &(dyn Fn(u32) + Sync),
        token: &CancellationToken,
        duration: Duration,
    ) -> Result<ResultData> {
        let mut result = ResultData {
            end: Termination::Cancelled,
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
        if token.is_cancelled() {
            return Ok(result);
        }
        let managed =
            matches!(&input, Input::Interactive(_));
        if !matches!(&input, Input::Once(bytes) if bytes.is_empty())
        {
            command.stdin(Stdio::piped());
        }
        let mut child = command.spawn().context(
            "Не удалось запустить исполнитель песочницы",
        )?;
        if let Some(pid) = child.id() {
            spawned(pid);
        }
        let mut out =
            child.stdout.take().context("Нет stdout")?;
        let mut err =
            child.stderr.take().context("Нет stderr")?;
        let stdin = child.stdin.take();
        let work = async {
            let write = async move {
                let Some(mut stdin) = stdin else {
                    return Ok(());
                };
                let writes: std::io::Result<()> = async {
                    match input {
                        Input::Once(data) => {
                            stdin.write_all(data).await?
                        }
                        Input::Interactive(mut rx) => {
                            while let Some(frame) =
                                rx.recv().await
                            {
                                stdin
                                    .write_all(&frame.data)
                                    .await?;
                                if frame.eof {
                                    break;
                                }
                            }
                        }
                    }
                    stdin.shutdown().await
                }
                .await;
                match writes {
                    Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
                    other => other,
                }
            };
            tokio::pin!(write);
            let (
                mut out_closed,
                mut err_closed,
                mut input_closed,
            ) = (false, false, false);
            let (mut bytes, mut errors) =
                ([0; 2048], [0; 2048]);
            let wait = async {
                let mut chunks = 0;
                loop {
                    let (stream, data) = tokio::select! {
                        result = &mut write, if !input_closed => {
                            result?;
                            input_closed = true;
                            continue;
                        }
                        result = out.read(&mut bytes), if !out_closed => {
                            let n = result?;
                            out_closed = n == 0;
                            (Stream::Stdout, &bytes[..n])
                        }
                        result = err.read(&mut errors), if !err_closed => {
                            let n = result?;
                            err_closed = n == 0;
                            (Stream::Stderr, &errors[..n])
                        }
                        status = child.wait(), if out_closed && err_closed => {
                            let status = status?;
                            break Ok(status.code().map_or_else(
                                || Termination::Signaled(status.signal().unwrap_or_default()),
                                Termination::Exited,
                            ));
                        }
                    };
                    let room = OUTPUT_LIMIT
                        - result.stdout.len()
                        - result.stderr.len();
                    let kept =
                        &data[..data.len().min(room)];
                    if !kept.is_empty() {
                        if managed && chunks == 1024 {
                            break Ok(
                                Termination::OutputLimit,
                            );
                        }
                        chunks += 1;
                        match stream {
                            Stream::Stdout => {
                                &mut result.stdout
                            }
                            Stream::Stderr => {
                                &mut result.stderr
                            }
                        }
                        .extend_from_slice(kept);
                        output(Chunk {
                            stream,
                            bytes: kept.to_vec(),
                        });
                    }
                    if data.len() > room {
                        break Ok(Termination::OutputLimit);
                    }
                }
            };
            tokio::time::timeout(duration, wait)
                .await
                .unwrap_or(Ok(Termination::TimedOut))
        };
        let end: std::io::Result<Termination> = tokio::select! {
            biased;
            _ = token.cancelled() => Ok(Termination::Cancelled),
            value = work => value,
        };
        if !matches!(
            end,
            Ok(Termination::Exited(_)
                | Termination::Signaled(_))
        ) {
            // Смерть bubblewrap завершает init отдельного PID namespace и его потомков,
            // в том числе ушедших в другие process groups. kill_on_drop страхует отмену future.
            let _ = child.start_kill();
            child.wait().await.context(
                "Не удалось дождаться Bubblewrap",
            )?;
        }
        result.end = end?;
        Ok(result)
    }
}

#[cfg(target_os = "linux")]
pub(super) use supervisor::{
    InputFrame, OUTPUT_LIMIT, ResultData, execute,
    execute_managed,
};

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{path::Path, time::Duration};
    use tokio::{sync::mpsc, time::timeout};
    use tokio_util::sync::CancellationToken;

    fn host_process(
        marker: &[u8],
    ) -> Option<std::path::PathBuf> {
        std::fs::read_dir("/proc")
            .unwrap()
            .filter_map(|entry| {
                let path =
                    entry.ok()?.path().join("cmdline");
                let data = std::fs::read(&path).ok()?;
                let mut args =
                    data.split(|byte| *byte == 0);
                (args.next()? == b"/usr/bin/sh"
                    && args.nth(2)? == b"child"
                    && args.next()? == marker)
                    .then_some(path)
            })
            .next()
    }

    /// Заменяет прежнюю проверку отмены на хосте: потомок меняет сессию, но не переживает песочницу.
    #[tokio::test]
    #[ignore = "требуются Bubblewrap, setsid и пользовательские namespaces Linux"]
    async fn cancellation_reaps_descendants_in_a_different_session()
    -> anyhow::Result<()> {
        let marker = uuid::Uuid::new_v4().to_string();
        let mut command = sandbox::sandbox(768, 3)?;
        sandbox::bind_system_runtime(&mut command)?;
        for path in [
            "/usr/bin/sh",
            "/usr/bin/setsid",
            "/usr/bin/sleep",
        ]
        .map(Path::new)
        {
            sandbox::bind(&mut command, path, path);
        }
        command.args([
            "--remount-ro", "/", "--", "/usr/bin/sh", "-c",
            "/usr/bin/setsid /usr/bin/sh -c 'printf ready; while :; do /usr/bin/sleep 1; done' child \"$1\" <&0 & wait",
            "parent", &marker,
        ]);
        let token = CancellationToken::new();
        let cancel = token.clone();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let task = tokio::spawn(async move {
            execute(
                command,
                &[],
                Some(&tx),
                &token,
                Duration::from_secs(30),
            )
            .await
        });
        let child = async {
            let chunk =
                timeout(Duration::from_secs(2), rx.recv())
                    .await?
                    .expect("дочерний вывод");
            assert_eq!(
                chunk.stream,
                Stream::Stdout,
                "{}",
                String::from_utf8_lossy(&chunk.bytes)
            );
            assert_eq!(chunk.bytes, b"ready");
            assert!(!task.is_finished());
            Ok::<_, anyhow::Error>(
                host_process(marker.as_bytes()).expect(
                    "дочерний процесс виден в /proc",
                ),
            )
        }
        .await;
        cancel.cancel();
        let result = timeout(Duration::from_secs(2), task)
            .await???;
        let child = child?;
        assert_eq!(result.end, Termination::Cancelled);
        timeout(Duration::from_secs(2), async {
            while std::fs::read(&child)
                .is_ok_and(|cmdline| !cmdline.is_empty())
            {
                tokio::time::sleep(Duration::from_millis(
                    10,
                ))
                .await;
            }
        })
        .await?;
        Ok(())
    }
}
