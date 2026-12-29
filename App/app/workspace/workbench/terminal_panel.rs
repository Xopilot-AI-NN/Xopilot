// Описание: Встроенный терминал проекта с историей команд, батчингом вывода и безопасной остановкой процессов.
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dioxus::prelude::*;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::Mutex;

const MAX_LINES: usize = 3000;
const FLUSH_INTERVAL: Duration = Duration::from_millis(24);
const TRUNCATED_MARKER: &str = "… предыдущие строки скрыты …";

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
        if (first == b'"' && last == b'"') || (first == b'\'' && last == b'\'') {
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
    if rest.contains("&&") || rest.contains("||") || rest.contains(';') || rest.contains('|') {
        return None;
    }
    Some(rest)
}

fn resolve_cd(current: &Path, target: &str) -> Result<PathBuf, String> {
    let trimmed = strip_outer_quotes(target);
    let dest = if trimmed.is_empty() || trimmed == "~" {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| "Переменная HOME не задана".to_owned())?
    } else if let Some(rest) = trimmed.strip_prefix("~/") {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| "Переменная HOME не задана".to_owned())?;
        home.join(rest)
    } else {
        let raw = PathBuf::from(trimmed);
        if raw.is_absolute() {
            raw
        } else {
            current.join(raw)
        }
    };

    let canonical = std::fs::canonicalize(&dest)
        .map_err(|err| format!("cd: {}: {err}", dest.display()))?;
    if !canonical.is_dir() {
        return Err(format!("cd: не каталог: {}", canonical.display()));
    }
    Ok(canonical)
}

fn short_cwd(path: &Path) -> String {
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        if let Ok(rel) = path.strip_prefix(&home) {
            if rel.as_os_str().is_empty() {
                return "~".to_owned();
            }
            return format!("~/{}", rel.display());
        }
    }
    path.display().to_string()
}

fn push_batch(mut log: Signal<Vec<LogEntry>>, batch: &mut Vec<LogEntry>) {
    if batch.is_empty() {
        return;
    }
    let mut items = log.write();
    items.append(batch);
    if items.len() > MAX_LINES {
        let overflow = items.len() - MAX_LINES;
        items.drain(0..overflow);
        if items.first().map(|e| e.text.as_str()) != Some(TRUNCATED_MARKER) {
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

fn push_entry(log: Signal<Vec<LogEntry>>, kind: EntryKind, text: String) {
    let mut batch = vec![LogEntry { kind, text }];
    push_batch(log, &mut batch);
}

#[cfg(unix)]
fn terminate_process_group(pid: u32, force: bool) {
    let sig = if force { "-KILL" } else { "-TERM" };
    let _ = std::process::Command::new("/bin/kill")
        .arg(sig)
        .arg("--")
        .arg(format!("-{pid}"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[component]
pub(super) fn TerminalPanel(folder: String) -> Element {
    let mut cwd = use_signal(|| PathBuf::from(&folder));
    let mut input = use_signal(String::new);
    let mut log = use_signal(Vec::<LogEntry>::new);
    let mut history = use_signal(Vec::<String>::new);
    let mut hist_index = use_signal(|| None::<usize>);
    let mut running = use_signal(|| false);
    let active_child = use_hook(|| Arc::new(Mutex::new(None::<tokio::process::Child>)));

    let run_command = {
        let active_child = active_child.clone();
        move || {
            let cmd = input.peek().trim().to_owned();
            if cmd.is_empty() || *running.peek() {
                return;
            }
            if !cwd.peek().is_absolute() || !cwd.peek().is_dir() {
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
                    format!("{} $ {cmd}", short_cwd(&current_dir)),
                );
                match resolve_cd(&current_dir, arg) {
                    Ok(next) => cwd.set(next),
                    Err(err) => push_entry(log, EntryKind::Stderr, err),
                }
                return;
            }

            let work_dir = cwd.peek().clone();
            push_entry(
                log,
                EntryKind::Command,
                format!("{} $ {cmd}", short_cwd(&work_dir)),
            );
            running.set(true);

            let active_child = active_child.clone();
            spawn(async move {
                let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_owned());
                let mut process = Command::new(&shell);
                process
                    .arg("-c")
                    .arg(&cmd)
                    .current_dir(&work_dir)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .kill_on_drop(true);

                #[cfg(unix)]
                process.process_group(0);

                let mut child = match process.spawn() {
                    Ok(child) => child,
                    Err(err) => {
                        push_entry(
                            log,
                            EntryKind::Stderr,
                            format!("Не удалось запустить оболочку: {err}"),
                        );
                        running.set(false);
                        return;
                    }
                };

                let stdout = child.stdout.take();
                let stderr = child.stderr.take();
                *active_child.lock().await = Some(child);

                let mut out_reader = stdout.map(BufReader::new);
                let mut err_reader = stderr.map(BufReader::new);
                let mut out_buf = Vec::new();
                let mut err_buf = Vec::new();
                let mut pending = Vec::new();
                let mut last_flush = Instant::now();

                loop {
                    tokio::select! {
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
                        else => break,
                    }

                    if pending.len() >= 128 || (!pending.is_empty() && last_flush.elapsed() >= FLUSH_INTERVAL) {
                        push_batch(log, &mut pending);
                        last_flush = Instant::now();
                    }
                }

                push_batch(log, &mut pending);

                let status = if let Some(mut child) = active_child.lock().await.take() {
                    child.wait().await.ok()
                } else {
                    None
                };

                if let Some(code) = status.and_then(|s| s.code()) {
                    if code != 0 {
                        push_entry(log, EntryKind::System, format!("Код выхода: {code}"));
                    }
                }
                running.set(false);
            });
        }
    };

    let mut run_submit = run_command.clone();
    let mut run_enter = run_command;
    let stop_child = active_child.clone();

    let cwd_label = short_cwd(&cwd.read());
    let is_running = *running.read();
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
                                let stop_child = stop_child.clone();
                                spawn(async move {
                                    let pid = {
                                        let mut guard = stop_child.lock().await;
                                        if let Some(child) = guard.as_mut() {
                                            let pid = child.id();
                                            #[cfg(not(unix))]
                                            let _ = child.kill().await;
                                            pid
                                        } else {
                                            None
                                        }
                                    };
                                    #[cfg(unix)]
                                    if let Some(pid) = pid {
                                        terminate_process_group(pid, false);
                                        tokio::time::sleep(Duration::from_millis(250)).await;
                                        if stop_child.lock().await.as_ref().and_then(|child| child.id()) == Some(pid) {
                                            terminate_process_group(pid, true);
                                        }
                                    }
                                });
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
