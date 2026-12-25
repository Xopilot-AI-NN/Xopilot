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

/// Разбирает Markdown-файл, созданный экспортом Xopilot (`# Заголовок`, `## Вы`, `## Xopilot`).
pub fn parse_markdown(
    content: &str,
) -> (String, Vec<(String, String)>) {
    let mut title = String::new();
    let mut messages: Vec<(String, String)> = Vec::new();
    let mut current_role: Option<&'static str> = None;
    let mut buffer = String::new();

    let flush =
        |role: &mut Option<&'static str>,
         buf: &mut String,
         out: &mut Vec<(String, String)>| {
            if let Some(r) = role.take() {
                let body = buf.trim().to_owned();
                if !body.is_empty() {
                    out.push((r.to_owned(), body));
                }
                buf.clear();
            }
        };

    for line in content.lines() {
        if title.is_empty()
            && current_role.is_none()
            && let Some(heading) = line.strip_prefix("# ")
        {
            let trimmed = heading.trim();
            if !trimmed.is_empty() {
                title = trimmed.to_owned();
                continue;
            }
        }
        if let Some(section) = line.strip_prefix("## ") {
            let heading =
                section.trim().to_ascii_lowercase();
            let next_role = match heading.as_str() {
                "вы" | "you" | "user" | "пользователь" => {
                    Some("user")
                }
                "xopilot" | "assistant" | "ассистент" => {
                    Some("assistant")
                }
                _ => None,
            };
            if let Some(role) = next_role {
                flush(
                    &mut current_role,
                    &mut buffer,
                    &mut messages,
                );
                current_role = Some(role);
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
    flush(&mut current_role, &mut buffer, &mut messages);
    (title, messages)
}
