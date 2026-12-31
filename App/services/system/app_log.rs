// Описание: Постоянный журнал приложения с ротацией, перехватом panic и маскированием секретов.
use std::{
    collections::VecDeque,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;
const MAX_ENTRY_CHARS: usize = 2000;
const RING_CAPACITY: usize = 512;
const CURRENT_LOG_NAME: &str = "xopilot.log";
const PREVIOUS_LOG_NAME: &str = "xopilot.old.log";

struct JournalState {
    started: Instant,
    log_path: Option<PathBuf>,
    prev_path: Option<PathBuf>,
    file: Option<File>,
    ring: VecDeque<String>,
    last_error: Option<String>,
}

static JOURNAL: OnceLock<Mutex<JournalState>> =
    OnceLock::new();

fn journal() -> &'static Mutex<JournalState> {
    JOURNAL.get_or_init(|| {
        let log_dir = super::paths::app_data_dir()
            .ok()
            .map(|dir| dir.join("logs"));
        let (log_path, prev_path, file) = match log_dir {
            Some(dir) => {
                let current = dir.join(CURRENT_LOG_NAME);
                let previous = dir.join(PREVIOUS_LOG_NAME);
                let opened = fs::create_dir_all(&dir)
                    .and_then(|_| {
                        rotate_if_needed(
                            &current, &previous,
                        )
                    })
                    .and_then(|_| open_append(&current))
                    .ok();
                (Some(current), Some(previous), opened)
            }
            None => (None, None, None),
        };
        Mutex::new(JournalState {
            started: Instant::now(),
            log_path,
            prev_path,
            file,
            ring: VecDeque::with_capacity(RING_CAPACITY),
            last_error: None,
        })
    })
}

fn open_append(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn rotate_if_needed(
    current: &Path,
    previous: &Path,
) -> std::io::Result<()> {
    let size = match fs::metadata(current) {
        Ok(meta) => meta.len(),
        Err(err)
            if err.kind()
                == std::io::ErrorKind::NotFound =>
        {
            return Ok(());
        }
        Err(err) => return Err(err),
    };
    if size >= MAX_LOG_BYTES {
        let _ = fs::remove_file(previous);
        fs::rename(current, previous)?;
    }
    Ok(())
}

/// Инициализирует файл журнала при старте процесса.
pub fn init() {
    let _ = journal();
    record(
        "INFO",
        "app.lifecycle",
        &format!(
            "Xopilot {} started (os={}, arch={}, pid={}, debug={})",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            std::process::id(),
            cfg!(debug_assertions),
        ),
    );
}

/// Устанавливает глобальный перехватчик panic с синхронной записью в журнал.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let thread_name =
            thread.name().unwrap_or("unnamed");
        let location = info
            .location()
            .map(|loc| {
                format!(
                    "{}:{}:{}",
                    loc.file(),
                    loc.line(),
                    loc.column()
                )
            })
            .unwrap_or_else(|| "unknown".to_owned());
        let payload = if let Some(msg) =
            info.payload().downcast_ref::<&str>()
        {
            (*msg).to_owned()
        } else if let Some(msg) =
            info.payload().downcast_ref::<String>()
        {
            msg.clone()
        } else {
            "non-string panic payload".to_owned()
        };
        let backtrace =
            std::backtrace::Backtrace::capture();
        let message = format!(
            "PANIC on thread '{thread_name}' at {location}: {payload}\nBacktrace:\n{backtrace}"
        );
        record("PANIC", "app.panic", &message);
        previous(info);
    }));
}

/// Записывает событие в кольцевой буфер памяти и в файл журнала на диске.
pub fn record(level: &str, target: &str, message: &str) {
    let ts = unix_ms();
    let clean =
        truncate_utf8(&sanitize(message), MAX_ENTRY_CHARS);
    let line =
        format!("[{ts}] [{level}] [{target}] {clean}\n");
    let Ok(mut state) = journal().lock() else {
        return;
    };
    if matches!(level, "ERROR" | "PANIC") {
        state.last_error = Some(truncate_utf8(&clean, 400));
    }
    if state.ring.len() >= RING_CAPACITY {
        state.ring.pop_front();
    }
    state.ring.push_back(line.clone());

    if let (Some(current), Some(previous)) =
        (state.log_path.clone(), state.prev_path.clone())
    {
        let should_rotate = state
            .file
            .as_ref()
            .and_then(|file| file.metadata().ok())
            .is_some_and(|meta| {
                meta.len() >= MAX_LOG_BYTES
            });
        if should_rotate {
            state.file = None;
            if rotate_if_needed(&current, &previous).is_ok()
            {
                state.file = open_append(&current).ok();
            }
        } else if state.file.is_none() {
            state.file = open_append(&current).ok();
        }
        if let Some(file) = state.file.as_mut() {
            let _ = file.write_all(line.as_bytes());
            let _ = file.flush();
        }
    }
}

/// Возвращает время работы процесса в секундах с момента инициализации журнала.
pub fn uptime_secs() -> u64 {
    journal()
        .lock()
        .map(|state| state.started.elapsed().as_secs())
        .unwrap_or(0)
}

/// Возвращает последнюю зафиксированную ошибку или panic (если была).
pub fn last_error() -> Option<String> {
    journal()
        .lock()
        .ok()
        .and_then(|state| state.last_error.clone())
}

/// Возвращает количество строк в кольцевом буфере памяти.
pub fn memory_entry_count() -> usize {
    journal()
        .lock()
        .map(|state| state.ring.len())
        .unwrap_or(0)
}

/// Возвращает текущий размер файла журнала на диске.
pub fn current_log_bytes() -> Option<u64> {
    let path = journal().lock().ok()?.log_path.clone()?;
    fs::metadata(path).ok().map(|meta| meta.len())
}

/// Читает хвост текущего журнала с запасным чтением из памяти.
pub fn read_current_tail(max_bytes: usize) -> Vec<u8> {
    let path = journal()
        .lock()
        .ok()
        .and_then(|state| state.log_path.clone());
    if let Some(path) = path
        && let Ok(bytes) = read_tail_file(&path, max_bytes)
        && !bytes.is_empty()
    {
        return bytes;
    }
    let Ok(state) = journal().lock() else {
        return Vec::new();
    };
    let mut joined = String::new();
    for line in &state.ring {
        joined.push_str(line);
    }
    let bytes = joined.into_bytes();
    if bytes.len() > max_bytes {
        bytes[bytes.len() - max_bytes..].to_vec()
    } else {
        bytes
    }
}

/// Читает хвост предыдущего ротированного файла журнала, если он существует.
pub fn read_previous_tail(
    max_bytes: usize,
) -> Option<Vec<u8>> {
    let path = journal().lock().ok()?.prev_path.clone()?;
    let bytes = read_tail_file(&path, max_bytes).ok()?;
    (!bytes.is_empty()).then_some(bytes)
}

fn read_tail_file(
    path: &Path,
    max_bytes: usize,
) -> std::io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let max_u64 = max_bytes as u64;
    if len > max_u64 {
        file.seek(SeekFrom::Start(len - max_u64))?;
    }
    let mut buf =
        Vec::with_capacity(len.min(max_u64) as usize);
    file.read_to_end(&mut buf)?;
    Ok(buf)
}

fn unix_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

fn truncate_utf8(value: &str, max_chars: usize) -> String {
    let mut chars = value.chars();
    let result: String =
        chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{result}…")
    } else {
        result
    }
}

/// Заменяет домашний каталог на `~`: в пути обычно есть имя пользователя.
fn hide_home(text: &str, home: &str) -> String {
    if home.len() < 2 {
        return text.to_owned();
    }
    let mut out = text.to_owned();
    // Второй вариант — путь Windows внутри Debug-строки.
    for home in
        [home.replace('\\', "\\\\"), home.to_owned()]
    {
        let source = std::mem::take(&mut out);
        let mut rest = source.as_str();
        while let Some(at) = rest.find(&home) {
            let tail = &rest[at + home.len()..];
            let inside_name =
                tail.chars().next().is_some_and(|c| {
                    c.is_alphanumeric()
                        || matches!(c, '.' | '_' | '-')
                });
            out.push_str(&rest[..at]);
            out.push_str(if inside_name {
                &home
            } else {
                "~"
            });
            rest = tail;
        }
        out.push_str(rest);
    }
    out
}

/// Маскирует типичные секреты (Authorization, Bearer, sk-*, ключи и пароли в заголовках, JSON и URL) и убирает управляющие символы.
pub fn sanitize(input: &str) -> String {
    let normalized: String = input
        .chars()
        .map(|ch| {
            if ch == '\n' || ch == '\t' {
                ch
            } else if ch.is_control() {
                ' '
            } else {
                ch
            }
        })
        .collect();
    let normalized = match dirs::home_dir() {
        Some(home) => {
            hide_home(&normalized, &home.to_string_lossy())
        }
        None => normalized,
    };
    let mut out = String::with_capacity(normalized.len());
    let mut rest = normalized.as_str();
    while !rest.is_empty() {
        if let Some(after) =
            strip_prefix_ci(rest, "bearer ")
        {
            out.push_str("Bearer [REDACTED]");
            let skip = token_len(after);
            rest = &after[skip..];
            continue;
        }
        if let Some((prefix, value)) =
            secret_pair(rest, out.chars().last())
        {
            out.push_str(&rest[..prefix]);
            out.push_str("[REDACTED]");
            rest = &rest[prefix + value..];
            continue;
        }
        if rest.starts_with("sk-") && is_sk_token(rest) {
            out.push_str("[REDACTED_KEY]");
            let skip = token_len(rest);
            rest = &rest[skip..];
            continue;
        }
        let Some(ch) = rest.chars().next() else {
            break;
        };
        out.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    out
}

fn strip_prefix_ci<'a>(
    text: &'a str,
    prefix_lower: &str,
) -> Option<&'a str> {
    if text.len() < prefix_lower.len()
        || !text.is_char_boundary(prefix_lower.len())
    {
        return None;
    }
    text[..prefix_lower.len()]
        .eq_ignore_ascii_case(prefix_lower)
        .then_some(&text[prefix_lower.len()..])
}

/// Длины имени с разделителем и секретного значения в начале строки.
fn secret_pair(
    text: &str,
    previous: Option<char>,
) -> Option<(usize, usize)> {
    const NAMES: [&str; 9] = [
        "authorization",
        "api_key",
        "api-key",
        "apikey",
        "password",
        "passwd",
        "access_token",
        "refresh_token",
        "client_secret",
    ];
    // Короткие имена встречаются в обычном тексте: нужна граница слова и `=` или кавычки JSON.
    const SHORT_NAMES: [&str; 3] =
        ["token", "key", "secret"];
    let find = |names: &[&'static str]| {
        names.iter().copied().find(|name| {
            strip_prefix_ci(text, name).is_some()
        })
    };
    let (name, short) = match find(&NAMES) {
        Some(name) => (name, false),
        None => (find(&SHORT_NAMES)?, true),
    };
    if short
        && previous.is_some_and(|c| {
            c.is_alphanumeric() || matches!(c, '_' | '-')
        })
    {
        return None;
    }
    let spaces = |at: usize| {
        text[at..]
            .bytes()
            .take_while(|b| *b == b' ')
            .count()
    };
    let mut at = name.len();
    let key_quote = quote_len(&text[at..]);
    at += key_quote;
    at += spaces(at);
    match text.as_bytes().get(at)? {
        b'=' => {}
        b':' if !short || key_quote > 0 => {}
        _ => return None,
    }
    at += 1;
    at += spaces(at);
    let quote = quote_len(&text[at..]);
    let start = at + quote;
    let value = &text[start..];
    let len = if quote > 0 {
        quoted_len(value, &text[at..start])
    } else if name == "authorization" {
        value.find('\n').unwrap_or(value.len())
    } else {
        token_len(value)
    };
    Some((start, len))
}

/// Длина открывающей кавычки, в том числе экранированной.
fn quote_len(text: &str) -> usize {
    match text.as_bytes() {
        [b'"' | b'\'', ..] => 1,
        [b'\\', b'"' | b'\'', ..] => 2,
        _ => 0,
    }
}

/// Длина значения до закрывающей кавычки того же уровня экранирования.
fn quoted_len(value: &str, quote: &str) -> usize {
    let escaped = quote.len() - 1;
    let mark = quote.as_bytes()[escaped];
    let mut slashes = 0;
    for (index, byte) in value.bytes().enumerate() {
        if byte == b'\\' {
            slashes += 1;
            continue;
        }
        if byte == mark
            && slashes % (2 * (escaped + 1)) == escaped
        {
            return index - escaped;
        }
        slashes = 0;
    }
    value.len()
}

fn is_sk_token(text: &str) -> bool {
    let len = token_len(text);
    len >= 16
}

fn token_len(text: &str) -> usize {
    text.bytes()
        .take_while(|b| {
            !b.is_ascii_whitespace()
                && !matches!(
                    b,
                    b'"' | b'\''
                        | b','
                        | b';'
                        | b')'
                        | b']'
                        | b'}'
                )
        })
        .count()
}

#[cfg(any(feature = "desktop", feature = "mobile"))]
struct MessageVisitor {
    message: String,
    fields: Vec<String>,
}

#[cfg(any(feature = "desktop", feature = "mobile"))]
impl tracing::field::Visit for MessageVisitor {
    fn record_debug(
        &mut self,
        field: &tracing::field::Field,
        value: &dyn std::fmt::Debug,
    ) {
        if field.name() == "message" {
            self.message = format!("{value:?}");
        } else {
            self.fields.push(format!(
                "{}={value:?}",
                field.name()
            ));
        }
    }

    fn record_str(
        &mut self,
        field: &tracing::field::Field,
        value: &str,
    ) {
        if field.name() == "message" {
            self.message = value.to_owned();
        } else {
            self.fields
                .push(format!("{}={value}", field.name()));
        }
    }
}

/// Слой tracing_subscriber, перехватывающий все события приложения в единый журнал.
#[cfg(any(feature = "desktop", feature = "mobile"))]
pub struct JournalLayer;

#[cfg(any(feature = "desktop", feature = "mobile"))]
impl<S> tracing_subscriber::Layer<S> for JournalLayer
where
    S: tracing::Subscriber,
{
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let meta = event.metadata();
        let mut visitor = MessageVisitor {
            message: String::new(),
            fields: Vec::new(),
        };
        event.record(&mut visitor);
        let text = if visitor.fields.is_empty() {
            visitor.message
        } else if visitor.message.is_empty() {
            visitor.fields.join(" ")
        } else {
            format!(
                "{} | {}",
                visitor.message,
                visitor.fields.join(" ")
            )
        };
        record(meta.level().as_str(), meta.target(), &text);
    }
}

#[cfg(any(feature = "desktop", feature = "mobile"))]
pub fn layer() -> JournalLayer {
    JournalLayer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_redacts_common_secrets() {
        let raw = "Authorization: Bearer secret_token_123 sk-1234567890abcdef api_key=mysecret password=pass!";
        let clean = sanitize(raw);
        assert!(!clean.contains("secret_token_123"));
        assert!(!clean.contains("sk-1234567890abcdef"));
        assert!(!clean.contains("mysecret"));
        assert!(!clean.contains("pass!"));
        assert!(clean.contains("[REDACTED]"));
    }

    #[test]
    fn sanitize_preserves_normal_diagnostics() {
        let raw = "MAPI failed with code 2 on windows";
        assert_eq!(sanitize(raw), raw);
    }

    #[test]
    fn sanitize_redacts_headers_json_and_url_secrets() {
        for raw in [
            "Authorization: Basic SECRET",
            r#"{"authorization": "Basic SECRET"}"#,
            r#"Authorization: Digest username="u", response="SECRET""#,
            r#"{"api_key":"SECRET"}"#,
            r#"{\"api_key\":\"SECRET\"}"#,
            r#"{"password": "one two SECRET"}"#,
            r#"{"password":"a\"SECRET"}"#,
            "x-api-key: SECRET",
            "GET https://host/v1?key=SECRET",
            "GET https://host/v1?a=1&token=SECRET",
            r#"{"refresh_token":"SECRET"}"#,
            "client_secret=SECRET",
        ] {
            let clean = sanitize(raw);
            assert!(!clean.contains("SECRET"), "{clean}");
            assert!(
                clean.contains("[REDACTED]"),
                "{clean}"
            );
        }
    }

    #[test]
    fn sanitize_keeps_words_that_only_resemble_secrets() {
        for raw in [
            "prompt_tokens=128 completion_tokens: 9",
            "unexpected token: comma",
            "hotkey=ctrl monkey=1",
            r#"{"model":"gpt","monkey":"x"}"#,
        ] {
            assert_eq!(sanitize(raw), raw);
        }
    }

    #[test]
    fn sanitize_keeps_json_after_a_redacted_value() {
        assert_eq!(
            sanitize(r#"{"api_key":"abc","model":"gpt"}"#),
            r#"{"api_key":"[REDACTED]","model":"gpt"}"#
        );
    }

    #[test]
    fn home_directory_is_replaced_in_paths() {
        for (home, raw, clean) in [
            (
                "/home/ivan",
                "Saved to /home/ivan/Documents/a.zip",
                "Saved to ~/Documents/a.zip",
            ),
            ("/home/ivan", "cwd=/home/ivan", "cwd=~"),
            (
                "/home/ivan",
                "/home/ivanov/a /home/ivan.old/b",
                "/home/ivanov/a /home/ivan.old/b",
            ),
            (
                r"C:\Users\ivan",
                r#"C:\Users\ivan\a "C:\\Users\\ivan\\b""#,
                r#"~\a "~\\b""#,
            ),
            ("/", "/etc/hosts", "/etc/hosts"),
            ("", "text", "text"),
        ] {
            assert_eq!(hide_home(raw, home), clean);
        }
    }
}
