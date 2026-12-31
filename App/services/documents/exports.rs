// Описание: Экспорт чата; API-ключи и настройки в файл не попадают.
use advanced_xopilot::db::StoredMessage;
use anyhow::Result;
use std::io::Write;
use std::path::PathBuf;

/// Общий каталог экспорта: `~/Documents/Xopilot` на десктопе, `exports` в `app_data_dir` для `dev-test` и fallback.
pub fn export_dir() -> Result<PathBuf> {
    #[cfg(not(target_os = "android"))]
    if !cfg!(feature = "dev-test")
        && let Some(dir) =
            dirs::document_dir().or_else(|| {
                dirs::home_dir()
                    .map(|home| home.join("Documents"))
            })
    {
        return Ok(dir.join("Xopilot"));
    }
    Ok(super::paths::app_data_dir()?.join("exports"))
}

/// Сохраняет рисунок атомарно. На Android 10+ он появляется в «Загрузках».
pub fn save_canvas_png(bytes: &[u8]) -> Result<PathBuf> {
    let name =
        format!("canvas-{}.png", uuid::Uuid::new_v4());
    #[cfg(target_os = "android")]
    if !cfg!(feature = "dev-test")
        && super::android_exports::publish_png(
            &name, bytes,
        )?
    {
        return Ok(
            PathBuf::from("Download/Xopilot").join(name)
        );
    }
    let root = export_dir()?;
    std::fs::create_dir_all(&root)?;
    let path = root.join(name);
    let mut file = tempfile::NamedTempFile::new_in(root)?;
    file.write_all(bytes)?;
    file.persist_noclobber(&path)?;
    Ok(path)
}

/// Преобразует TSV (таблицу Canvas) в корректный RFC 4180 CSV.
fn tsv_to_csv(tsv: &str) -> String {
    let mut out = String::new();
    for (idx, line) in tsv.lines().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        for (c, cell) in line.split('\t').enumerate() {
            if c > 0 {
                out.push(',');
            }
            if cell.contains([',', '"', '\n', '\r']) {
                out.push('"');
                out.push_str(&cell.replace('"', "\"\""));
                out.push('"');
            } else {
                out.push_str(cell);
            }
        }
    }
    out
}

/// Безопасное имя файла из заголовка Canvas.
fn safe_export_stem(title: &str) -> String {
    let cleaned: String = title
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_')
            {
                c
            } else if c.is_whitespace() {
                '-'
            } else {
                '_'
            }
        })
        .take(48)
        .collect();
    let trimmed = cleaned.trim_matches(['-', '_']);
    if trimmed.is_empty() {
        "canvas".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Сохраняет Canvas в произвольном текстовом расширении (md, txt, html, csv, tsv, json, code).
pub fn save_canvas_file(
    title: &str,
    content: &str,
    ext: &str,
) -> Result<PathBuf> {
    let ext = ext
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase();
    anyhow::ensure!(
        !ext.is_empty()
            && ext.len() <= 10
            && ext
                .chars()
                .all(|c| c.is_ascii_alphanumeric()),
        "Неподдерживаемое расширение файла"
    );
    let body = if ext == "csv" {
        tsv_to_csv(content)
    } else {
        content.to_owned()
    };
    let stem = safe_export_stem(title);
    let short_id = &uuid::Uuid::new_v4().to_string()[..8];
    let name = format!("{stem}-{short_id}.{ext}");
    #[cfg(target_os = "android")]
    if !cfg!(feature = "dev-test") {
        let mime = match ext.as_str() {
            "md" => "text/markdown",
            "html" | "htm" => "text/html",
            "csv" => "text/csv",
            "tsv" => "text/tab-separated-values",
            "json" => "application/json",
            _ => "text/plain",
        };
        if super::android_exports::publish_document(
            &name,
            body.as_bytes(),
            mime,
        )? {
            return Ok(PathBuf::from("Documents/Xopilot")
                .join(name));
        }
    }
    let root = export_dir()?;
    std::fs::create_dir_all(&root)?;
    let path = root.join(name);
    let mut file = tempfile::NamedTempFile::new_in(&root)?;
    file.write_all(body.as_bytes())?;
    file.persist_noclobber(&path)?;
    Ok(path)
}

/// Формирует переносимую Markdown-переписку с ролями и вложениями.
pub fn markdown(
    title: &str,
    messages: &[StoredMessage],
) -> String {
    let mut out = format!("# {title}\n\n");
    for message in messages {
        out.push_str(if message.role == "user" {
            "## Вы\n\n"
        } else {
            "## Xopilot\n\n"
        });
        out.push_str(&message.content);
        for (name, _) in &message.attachments {
            out.push_str(&format!("\n\nВложение: {name}"));
        }
        out.push_str("\n\n");
    }
    out
}

/// Сохраняет экспорт в общем каталоге `Documents/Xopilot`.
pub fn save_markdown(
    title: &str,
    messages: &[StoredMessage],
) -> Result<PathBuf> {
    let body = markdown(title, messages);
    let name = format!("chat-{}.md", uuid::Uuid::new_v4());
    #[cfg(target_os = "android")]
    if !cfg!(feature = "dev-test")
        && super::android_exports::publish_document(
            &name,
            body.as_bytes(),
            "text/markdown",
        )?
    {
        return Ok(
            PathBuf::from("Documents/Xopilot").join(name)
        );
    }
    let dir = export_dir()?;
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(name);
    std::fs::write(&path, body)?;
    Ok(path)
}
/// Пишет экспорт в заранее выбранный каталог, не следуя смене профиля.
pub fn save_markdown_at(
    root: &std::path::Path,
    title: &str,
    messages: &[StoredMessage],
) -> Result<PathBuf> {
    let dir = root.join("exports");
    std::fs::create_dir_all(&dir)?;
    let path = dir
        .join(format!("chat-{}.md", uuid::Uuid::new_v4()));
    std::fs::write(&path, markdown(title, messages))?;
    Ok(path)
}

/// Уровень и текст заголовка: `##`, `###`, `####` или строка целиком жирным (уровень 5).
fn heading(line: &str) -> Option<(u8, &str)> {
    [(2, "## "), (3, "### "), (4, "#### ")]
        .into_iter()
        .find_map(|(level, prefix)| {
            Some((level, line.strip_prefix(prefix)?))
        })
        .or_else(|| {
            line.trim()
                .strip_prefix("**")
                .and_then(|s| s.strip_suffix("**"))
                .map(|text| (5, text))
        })
        .map(|(level, text)| {
            (level, text.trim().trim_end_matches(':'))
        })
}

fn parse_role(raw: &str) -> Option<&'static str> {
    match raw.trim().to_lowercase().as_str() {
        "вы"
        | "you"
        | "user"
        | "пользователь"
        | "human" => Some("user"),
        "xopilot" | "assistant" | "ассистент" | "codex"
        | "claude" | "chatgpt" | "gemini" | "model" => {
            Some("assistant")
        }
        _ => None,
    }
}

/// Роль заголовка, который пишет сам Xopilot.
fn native_role(
    level: u8,
    text: &str,
) -> Option<&'static str> {
    match (level, text) {
        (2, "Вы") => Some("user"),
        (2, "Xopilot") => Some("assistant"),
        _ => None,
    }
}

fn is_agent_section(raw: &str) -> bool {
    let lower = raw.trim().to_lowercase();
    matches!(
        lower.as_str(),
        "activity"
            | "tool"
            | "tools"
            | "reasoning"
            | "thinking"
            | "thought"
            | "действия"
            | "инструменты"
            | "рассуждения"
    ) || lower.starts_with("activity ")
        || lower.starts_with("tool ")
        || lower.starts_with("reasoning ")
        || lower.starts_with("ход работы")
}

/// Символ, длина и подпись строки, открывающей блок кода.
fn fence(line: &str) -> Option<(char, usize, &str)> {
    let line = line.trim();
    let mark = line
        .chars()
        .next()
        .filter(|c| "`~".contains(*c))?;
    let info = line.trim_start_matches(mark);
    let len = line.len() - info.len();
    (len >= 3 && !(mark == '`' && info.contains('`')))
        .then_some((mark, len, info))
}

/// Отмечает строки внутри закрытых блоков кода. Незакрытый блок
/// (например, в остановленном ответе) считается обычным текстом.
fn code_lines(lines: &[&str]) -> Vec<bool> {
    let mut code = vec![false; lines.len()];
    let mut start = 0;
    while start < lines.len() {
        let mut next = start + 1;
        if let Some((mark, len, _)) = fence(lines[start]) {
            let mut role_seen = false;
            for (end, line) in
                lines.iter().enumerate().skip(start + 1)
            {
                if let Some((_, _, info)) = fence(line)
                    .filter(|f| f.0 == mark && f.1 >= len)
                {
                    if info.is_empty() {
                        code[start..=end].fill(true);
                        next = end + 1;
                        break;
                    }
                    // Новый блок после заголовка роли: прежний остался открытым.
                    if role_seen {
                        break;
                    }
                }
                role_seen |= heading(line).is_some_and(
                    |(_, text)| parse_role(text).is_some(),
                );
            }
        }
        start = next;
    }
    code
}

/// Разбирает Markdown-файл чата (Xopilot, Codex, ChatGPT, Claude, Gemini).
/// Роли узнаются только на том уровне заголовков, который использует файл.
/// Блоки `Activity` / `Reasoning` / `Tool` отделяются только в чужих экспортах:
/// Xopilot их не пишет, поэтому там это текст ответа.
pub fn parse_markdown(
    content: &str,
) -> (String, Vec<(String, String)>) {
    let lines: Vec<&str> = content.lines().collect();
    let code = code_lines(&lines);
    let headings: Vec<Option<(u8, &str)>> = lines
        .iter()
        .zip(&code)
        .map(
            |(line, code)| {
                if *code { None } else { heading(line) }
            },
        )
        .collect();
    let native = headings
        .iter()
        .flatten()
        .find(|(_, text)| parse_role(text).is_some())
        .is_some_and(|(level, text)| {
            native_role(*level, text).is_some()
        });
    let level_of = |role: &str| {
        headings
            .iter()
            .flatten()
            .filter(|(_, text)| {
                parse_role(text) == Some(role)
            })
            .map(|(level, _)| *level)
            .min()
    };
    let user_level = level_of("user");
    let assistant_level = level_of("assistant");
    let role_of = |level: u8, text: &str| {
        if native {
            return native_role(level, text);
        }
        parse_role(text).filter(|role| {
            let expected = if *role == "user" {
                user_level
            } else {
                assistant_level
            };
            expected == Some(level)
        })
    };

    let mut title = String::new();
    let mut messages: Vec<(String, String)> = Vec::new();
    let mut current_role: Option<&'static str> = None;
    let mut buffer = String::new();
    let flush =
        |role: Option<&'static str>,
         buf: &mut String,
         out: &mut Vec<(String, String)>| {
            if let Some(role) = role {
                let body = buf
                    .trim()
                    .trim_end_matches("---")
                    .trim()
                    .to_owned();
                if !body.is_empty() {
                    out.push((role.to_owned(), body));
                }
                buf.clear();
            }
        };

    for ((line, heading), code) in
        lines.iter().zip(&headings).zip(&code)
    {
        if !code
            && title.is_empty()
            && current_role.is_none()
            && let Some(text) = line.strip_prefix("# ")
            && !text.trim().is_empty()
        {
            title = text.trim().to_owned();
            continue;
        }
        if let Some((level, text)) = *heading {
            if let Some(role) = role_of(level, text) {
                flush(
                    current_role,
                    &mut buffer,
                    &mut messages,
                );
                current_role = Some(role);
                continue;
            }
            if !native && is_agent_section(text) {
                // Выносим шаги агента в отдельный сворачиваемый блок «Ход работы».
                flush(
                    current_role,
                    &mut buffer,
                    &mut messages,
                );
                current_role = Some("assistant");
                let lower = text.to_lowercase();
                let thinking = [
                    "reasoning",
                    "thinking",
                    "thought",
                    "рассуждения",
                ]
                .iter()
                .any(|name| lower.starts_with(name));
                buffer.push_str(if thinking {
                    "### Ход работы · размышления"
                } else {
                    "### Ход работы"
                });
                continue;
            }
        }
        if current_role.is_some() {
            if !buffer.is_empty() {
                buffer.push('\n');
            }
            buffer.push_str(line);
        }
    }
    flush(current_role, &mut buffer, &mut messages);
    (title, messages)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(role: &str, content: &str) -> StoredMessage {
        StoredMessage {
            id: 0,
            role: role.into(),
            content: content.into(),
            quote: None,
            reply_to: None,
            attachments: vec![],
            created_at: 0,
            elapsed_seconds: None,
        }
    }

    fn assert_round_trip(source: &[(&str, &str)]) {
        let stored: Vec<_> = source
            .iter()
            .map(|(role, text)| message(role, text))
            .collect();
        let (title, parsed) =
            parse_markdown(&markdown("Чат", &stored));
        assert_eq!(title, "Чат");
        let parsed: Vec<_> = parsed
            .iter()
            .map(|(role, text)| {
                (role.as_str(), text.as_str())
            })
            .collect();
        assert_eq!(parsed, source);
    }

    #[test]
    fn own_export_keeps_user_messages() {
        assert_round_trip(&[
            ("user", "Привет"),
            ("assistant", "Здравствуйте"),
            ("user", "Ещё вопрос"),
        ]);
    }

    #[test]
    fn own_export_keeps_role_like_headings_in_replies() {
        assert_round_trip(&[
            ("user", "Расскажи"),
            (
                "assistant",
                "Начало\n\n### Tools\n\nТекст\n\n**Model:**\n\n## User\n\nКонец",
            ),
            ("user", "Спасибо"),
        ]);
    }

    #[test]
    fn unclosed_fence_does_not_swallow_later_messages() {
        assert_round_trip(&[
            ("user", "Код"),
            ("assistant", "Вот:\n```python\nprint(1)"),
            ("user", "Дальше"),
            ("assistant", "```rust\nfn main() {}\n```"),
        ]);
    }

    #[test]
    fn fenced_role_headings_stay_in_the_message() {
        assert_round_trip(&[
            ("user", "Пример"),
            (
                "assistant",
                "````md\n```\n## Вы\n```\n## Xopilot\n````\nКонец",
            ),
            ("user", "```код``` в строке"),
            ("assistant", "Да"),
        ]);
    }

    #[test]
    fn foreign_export_keeps_roles_and_agent_sections() {
        let (_, parsed) = parse_markdown(
            "# T\n\n## User\n\nHi\n\n### Activity\n\nran ls\n\n## Codex\n\nDone\n\n**Model:**\n\nx",
        );
        assert_eq!(
            parsed,
            [
                ("user".to_owned(), "Hi".to_owned()),
                (
                    "assistant".to_owned(),
                    "### Ход работы\n\nran ls".to_owned()
                ),
                (
                    "assistant".to_owned(),
                    "Done\n\n**Model:**\n\nx".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn capitalised_russian_and_bold_roles_are_recognised() {
        let (_, parsed) = parse_markdown(
            "**Пользователь:**\n\nПривет\n\n**Ассистент:**\n\nОтвет",
        );
        assert_eq!(
            parsed,
            [
                ("user".to_owned(), "Привет".to_owned()),
                (
                    "assistant".to_owned(),
                    "Ответ".to_owned()
                ),
            ]
        );
    }
}
