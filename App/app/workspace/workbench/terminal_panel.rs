// Описание: Встроенный терминал проекта с историей команд, батчингом вывода и безопасной остановкой процессов.
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use dioxus::prelude::*;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

const MAX_LINES: usize = 3000;
const FLUSH_INTERVAL: Duration = Duration::from_millis(24);
const TRUNCATED_MARKER: &str =
    "… предыдущие строки скрыты …";

#[derive(Clone, PartialEq)]
enum EntryKind {
    Command,
    Stdout,
    Stderr,
    System,
}

#[derive(Clone, PartialEq)]
struct LogEntry {
    kind: EntryKind,
    text: String,
}

fn strip_outer_quotes(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 {
        let bytes = trimmed.as_bytes();
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        if (first == b'"' && last == b'"')
            || (first == b'\'' && last == b'\'')
        {
            return &trimmed[1..trimmed.len() - 1];
        }
    }
    trimmed
}

fn is_standalone_cd(cmd: &str) -> Option<&str> {
    if cmd == "cd" {
        return Some("");
    }
    let rest = cmd.strip_prefix("cd ")?;
    if rest.contains("&&")
        || rest.contains("||")
        || rest.contains(';')
        || rest.contains('|')
    {
        return None;
    }
    Some(rest)
}

fn resolve_cd(
    current: &Path,
    target: &str,
) -> Result<PathBuf, String> {
    let trimmed = strip_outer_quotes(target);
    let dest = if trimmed.is_empty() || trimmed == "~" {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| {
                "Переменная HOME не задана".to_owned()
            })?
    } else if let Some(rest) = trimmed.strip_prefix("~/") {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| {
                "Переменная HOME не задана".to_owned()
            })?;
        home.join(rest)
    } else {
        let raw = PathBuf::from(trimmed);
        if raw.is_absolute() {
            raw
        } else {
            current.join(raw)
        }
    };

    let canonical =
        std::fs::canonicalize(&dest).map_err(|err| {
            format!("cd: {}: {err}", dest.display())
        })?;
    if !canonical.is_dir() {
        return Err(format!(
            "cd: не каталог: {}",
            canonical.display()
        ));
    }
    Ok(canonical)
}

fn short_cwd(path: &Path) -> String {
    if let Some(home) = std::env::var_os("HOME")
        && let Ok(rel) = path.strip_prefix(home)
    {
        if rel.as_os_str().is_empty() {
            return "~".to_owned();
        }
        return format!("~/{}", rel.display());
    }
    path.display().to_string()
}

fn push_batch(
    mut log: Signal<Vec<LogEntry>>,
    batch: &mut Vec<LogEntry>,
) {
    if batch.is_empty() {
        return;
    }
    let mut items = log.write();
    items.append(batch);
    if items.len() > MAX_LINES {
        let overflow = items.len() - MAX_LINES;
        items.drain(0..overflow);
        if items.first().map(|e| e.text.as_str())
            != Some(TRUNCATED_MARKER)
        {
            items.insert(
                0,
                LogEntry {
                    kind: EntryKind::System,
                    text: TRUNCATED_MARKER.to_owned(),
                },
            );
        }
    }
}

fn push_entry(
    log: Signal<Vec<LogEntry>>,
    kind: EntryKind,
    text: String,
) {
    let mut batch = vec![LogEntry { kind, text }];
    push_batch(log, &mut batch);
}

// The task owns the child until wait() reaps it. Dropping the panel
// must also stop the foreground process group, not just its shell.
struct Foreground(tokio::process::Child);

impl Foreground {
    #[cfg(unix)]
    fn signal(&self, signal: i32) {
        if let Some(pid) = self.0.id() {
            // SAFETY: process_group(0) makes this child the group leader.
            // Child::id becomes None once the child has been reaped.
            if unsafe { libc::killpg(pid as i32, signal) }
                != 0
            {
                let err = std::io::Error::last_os_error();
                if err.raw_os_error() != Some(libc::ESRCH) {
                    tracing::warn!(%err, "Terminal group signal failed");
                }
            }
        }
    }

    async fn stop(
        &mut self,
    ) -> std::io::Result<std::process::ExitStatus> {
        #[cfg(unix)]
        {
            self.signal(libc::SIGTERM);
            tokio::time::sleep(Duration::from_millis(250))
                .await;
            self.signal(libc::SIGKILL);
        }
        #[cfg(not(unix))]
        self.0.start_kill()?;
        self.0.wait().await
    }
}

#[cfg(unix)]
impl Drop for Foreground {
    fn drop(&mut self) {
        self.signal(libc::SIGKILL);
    }
}

#[component]
fn CommandPanel(folder: String) -> Element {
    let mut cwd = use_signal(|| PathBuf::from(&folder));
    let mut input = use_signal(String::new);
    let mut log = use_signal(Vec::<LogEntry>::new);
    let mut history = use_signal(Vec::<String>::new);
    let mut hist_index = use_signal(|| None::<usize>);
    let mut active =
        use_signal(|| None::<CancellationToken>);

    let run_command = {
        move || {
            let cmd = input.peek().trim().to_owned();
            if cmd.is_empty() || active.peek().is_some() {
                return;
            }
            if !cwd.peek().is_absolute()
                || !cwd.peek().is_dir()
            {
                push_entry(log, EntryKind::Stderr, "Рабочая папка недоступна. Проверьте путь проекта.".into());
                return;
            }
            input.set(String::new());
            hist_index.set(None);
            if history.peek().len() >= 100 {
                history.write().remove(0);
            }
            history.write().push(cmd.clone());

            if cmd == "clear" {
                log.write().clear();
                return;
            }

            if let Some(arg) = is_standalone_cd(&cmd) {
                let current_dir = cwd.peek().clone();
                push_entry(
                    log,
                    EntryKind::Command,
                    format!(
                        "{} $ {cmd}",
                        short_cwd(&current_dir)
                    ),
                );
                match resolve_cd(&current_dir, arg) {
                    Ok(next) => cwd.set(next),
                    Err(err) => push_entry(
                        log,
                        EntryKind::Stderr,
                        err,
                    ),
                }
                return;
            }

            let work_dir = cwd.peek().clone();
            push_entry(
                log,
                EntryKind::Command,
                format!("{} $ {cmd}", short_cwd(&work_dir)),
            );
            let cancel = CancellationToken::new();
            active.set(Some(cancel.clone()));
            spawn(async move {
                if cancel.is_cancelled() {
                    active.set(None);
                    return;
                }
                let shell = std::env::var_os("SHELL")
                    .map(PathBuf::from)
                    .filter(|path| path.is_absolute())
                    .unwrap_or_else(|| {
                        PathBuf::from("/bin/sh")
                    });
                let mut process = Command::new(&shell);
                process
                    .arg("-c")
                    .arg(&cmd)
                    .current_dir(&work_dir)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .kill_on_drop(true);

                #[cfg(target_os = "linux")]
                crate::services::execution::prepare_local_terminal(process.process_group(0));

                let mut child = match process.spawn() {
                    Ok(child) => child,
                    Err(err) => {
                        push_entry(
                            log,
                            EntryKind::Stderr,
                            format!(
                                "Не удалось запустить оболочку: {err}"
                            ),
                        );
                        active.set(None);
                        return;
                    }
                };

                let stdout = child.stdout.take();
                let stderr = child.stderr.take();
                let mut child = Foreground(child);

                let mut out_reader =
                    stdout.map(BufReader::new);
                let mut err_reader =
                    stderr.map(BufReader::new);
                let mut out_buf = Vec::new();
                let mut err_buf = Vec::new();
                let mut pending = Vec::new();
                let mut last_flush = Instant::now();

                while out_reader.is_some()
                    || err_reader.is_some()
                {
                    tokio::select! {
                        _ = cancel.cancelled() => break,
                        res = async {
                            match out_reader.as_mut() {
                                Some(reader) => {
                                    // select! may cancel a read after appending partial data.
                                    let remaining = 8192 - out_buf.len() as u64;
                                    reader.take(remaining).read_until(b'\n', &mut out_buf).await
                                }
                                None => Ok(0),
                            }
                        }, if out_reader.is_some() => match res {
                            Ok(0) if out_buf.is_empty() => out_reader = None,
                            Ok(_) => {
                                let text = String::from_utf8_lossy(&out_buf)
                                    .trim_end_matches(&['\r', '\n'][..])
                                    .to_owned();
                                out_buf.clear();
                                pending.push(LogEntry { kind: EntryKind::Stdout, text });
                            }
                            Err(err) => {
                                pending.push(LogEntry {
                                    kind: EntryKind::Stderr,
                                    text: format!("Ошибка чтения stdout: {err}"),
                                });
                                out_reader = None;
                            }
                        },
                        res = async {
                            match err_reader.as_mut() {
                                Some(reader) => {
                                    let remaining = 8192 - err_buf.len() as u64;
                                    reader.take(remaining).read_until(b'\n', &mut err_buf).await
                                }
                                None => Ok(0),
                            }
                        }, if err_reader.is_some() => match res {
                            Ok(0) if err_buf.is_empty() => err_reader = None,
                            Ok(_) => {
                                let text = String::from_utf8_lossy(&err_buf)
                                    .trim_end_matches(&['\r', '\n'][..])
                                    .to_owned();
                                err_buf.clear();
                                pending.push(LogEntry { kind: EntryKind::Stderr, text });
                            }
                            Err(err) => {
                                pending.push(LogEntry {
                                    kind: EntryKind::Stderr,
                                    text: format!("Ошибка чтения stderr: {err}"),
                                });
                                err_reader = None;
                            }
                        },
                        _ = tokio::time::sleep(FLUSH_INTERVAL), if !pending.is_empty() => {},
                    }

                    if pending.len() >= 128
                        || (!pending.is_empty()
                            && last_flush.elapsed()
                                >= FLUSH_INTERVAL)
                    {
                        push_batch(log, &mut pending);
                        last_flush = Instant::now();
                    }
                }

                push_batch(log, &mut pending);

                let result = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => child.stop().await,
                    result = child.0.wait() => result,
                };
                match result {
                    Err(err) => push_entry(
                        log,
                        EntryKind::Stderr,
                        format!(
                            "Ошибка ожидания процесса: {err}"
                        ),
                    ),
                    Ok(_) if cancel.is_cancelled() => {
                        push_entry(
                            log,
                            EntryKind::System,
                            "Команда остановлена".into(),
                        )
                    }
                    Ok(status) if !status.success() => {
                        push_entry(
                            log,
                            EntryKind::System,
                            match status.code() {
                                Some(code) => format!(
                                    "Код выхода: {code}"
                                ),
                                None => format!(
                                    "Процесс завершён: {status}"
                                ),
                            },
                        )
                    }
                    Ok(_) => {}
                }
                active.set(None);
            });
        }
    };

    let mut run_submit = run_command;
    let mut run_enter = run_command;

    let cwd_label = short_cwd(&cwd.read());
    let is_running = active.read().is_some();
    let entries = log.read();

    rsx! {
        section { class: "workbench-terminal", "aria-label": "Терминал проекта",
            div { class: "workbench-terminal-head",
                    span { class: "workbench-terminal-cwd", title: "{cwd.read().display()}", "{cwd_label}" }
                div { class: "workbench-terminal-actions",
                    if is_running {
                        button {
                            r#type: "button",
                            class: "workbench-danger-btn",
                            onclick: move |_| {
                                if let Some(cancel) = active.peek().as_ref() {
                                    cancel.cancel();
                                }
                            },
                            "Стоп"
                        }
                    }
                    button {
                        r#type: "button",
                        disabled: entries.is_empty(),
                        onclick: move |_| log.write().clear(),
                        "Очистить"
                    }
                }
            }

            div { class: "workbench-terminal-output", role: "log", "aria-live": "polite",
                if entries.is_empty() {
                    div { class: "workbench-empty workbench-terminal-empty",
                        crate::app::shared::icons::build_icon { name: "code" }
                        p { "Введите команду ниже — например, git status, cargo check или ls -la." }
                    }
                } else {
                    for (idx, item) in entries.iter().enumerate() {
                        div {
                            key: "{idx}",
                            class: match item.kind {
                                EntryKind::Command => "term-line term-cmd",
                                EntryKind::Stdout => "term-line term-out",
                                EntryKind::Stderr => "term-line term-err",
                                EntryKind::System => "term-line term-sys",
                            },
                            "{item.text}"
                        }
                    }
                }
            }

            small { class: "workbench-hint", "Локальная оболочка · команды выполняются с вашими правами" }
            div { class: "workbench-terminal-input-row",
                span { class: "workbench-terminal-prompt", "$" }
                input {
                    class: "workbench-terminal-input",
                    r#type: "text",
                    placeholder: "Команда…",
                    value: "{input}",
                    disabled: is_running,
                    oninput: move |event| input.set(event.value()),
                    onkeydown: move |event| {
                        match event.key() {
                            Key::Enter => {
                                event.prevent_default();
                                run_enter();
                            }
                            Key::ArrowUp => {
                                let hist = history.read();
                                if hist.is_empty() { return; }
                                let next = match *hist_index.peek() {
                                    None => hist.len() - 1,
                                    Some(i) => i.saturating_sub(1),
                                };
                                hist_index.set(Some(next));
                                input.set(hist[next].clone());
                            }
                            Key::ArrowDown => {
                                let hist = history.read();
                                let current_idx = *hist_index.peek();
                                if let Some(i) = current_idx {
                                    if i + 1 < hist.len() {
                                        hist_index.set(Some(i + 1));
                                        input.set(hist[i + 1].clone());
                                    } else {
                                        hist_index.set(None);
                                        input.set(String::new());
                                    }
                                }
                            }
                            _ => {}
                        }
                    },
                }
                button {
                    r#type: "button",
                    class: "workbench-primary-btn",
                    disabled: is_running || input.read().trim().is_empty(),
                    onclick: move |_| run_submit(),
                    "Выполнить"
                }
            }
        }
    }
}

#[component]
pub(super) fn TerminalPanel(folder: String) -> Element {
    #[cfg(not(target_os = "linux"))]
    return rsx! { CommandPanel { folder } };

    #[cfg(target_os = "linux")]
    {
        let mut commands = use_signal(|| false);
        let mut generation = use_signal(|| 0u64);
        let mut ended = use_signal(|| false);
        let mut failed = use_signal(|| false);
        rsx! {
            section { class: "workbench-terminal terminal-host",
                div { class: "terminal-modes workbench-terminal-actions",
                    for (mode, label) in [(false, "Оболочка"), (true, "Команды")] {
                        button { "aria-pressed": (*commands.read() == mode).to_string(),
                            onclick: move |_| commands.set(mode), "{label}" }
                    }
                }
                div { class: "terminal-view", hidden: *commands.read(),
                    if *generation.read() > 0 {
                        super::pty::Console { key: "{generation}", folder: folder.clone(),
                            on_exit: move |error| { failed.set(error); ended.set(true); }
                        }
                    }
                    if *generation.read() == 0 || *ended.read() {
                        div { class: "workbench-empty",
                            p { role: "status",
                                if *failed.read() { "Не удалось открыть сеанс. Проверьте папку и оболочку." }
                                else if *ended.read() { "Сеанс завершён" }
                                else { "Локальная оболочка запускается в папке проекта с вашими правами." }
                            }
                            button { onclick: move |_| { ended.set(false); generation += 1; }, "Открыть терминал" }
                        }
                    }
                }
                div { class: "terminal-view", hidden: !*commands.read(),
                    CommandPanel { folder }
                }
            }
        }
    }
}
