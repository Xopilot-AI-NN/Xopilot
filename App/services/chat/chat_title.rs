// Описание: Автоматическая генерация и переименование названия чата.
use super::{
    db::Store,
    generation::{self, Configuration},
};
use advanced_xopilot::db::StoredMessage;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

pub const SETTING_KEY: &str = "auto_chat_title";
const MAX_TITLE_CHARS: usize = 50;

pub fn is_enabled(store: &Store) -> Result<bool> {
    store.with(|db| {
        Ok(db.get_setting(SETTING_KEY)?.as_deref()
            != Some("false"))
    })
}

pub fn set_enabled(
    store: &Store,
    enabled: bool,
) -> Result<()> {
    store.with(|db| {
        db.set_setting(
            SETTING_KEY,
            if enabled { "true" } else { "false" },
        )?;
        Ok(())
    })
}

/// Приводит сгенерированное или заданное название к короткой однострочной форме.
pub fn normalize_title(raw: &str) -> String {
    let first_line = raw
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let stripped = first_line
        .trim_start_matches(['#', '-', '*', '•', ' '])
        .trim();
    let lower = stripped.to_lowercase();
    let without_prefix = [
        "название чата:",
        "название:",
        "заголовок:",
        "chat title:",
        "title:",
    ]
    .iter()
    .find_map(|prefix| {
        lower
            .starts_with(prefix)
            .then(|| stripped[prefix.len()..].trim())
    })
    .unwrap_or(stripped);
    let is_wrapper = |c: char| {
        matches!(c, '"' | '\'' | '«' | '»' | '`' | '*')
    };
    let cleaned = without_prefix
        .trim_start_matches(|c: char| {
            c.is_whitespace() || is_wrapper(c)
        })
        .trim_end_matches(|c: char| {
            c.is_whitespace()
                || is_wrapper(c)
                || matches!(c, '.' | '!' | ':')
        });
    let collapsed = cleaned
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let total = collapsed.chars().count();
    if total <= MAX_TITLE_CHARS {
        return collapsed;
    }
    let truncated: String =
        collapsed.chars().take(MAX_TITLE_CHARS).collect();
    if let Some((head, _)) = truncated.rsplit_once(' ')
        && head.chars().count() >= 12
    {
        return head.to_owned();
    }
    truncated
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TitleIntent {
    Explicit(String),
    Generate,
}

/// Распознаёт явную просьбу пользователя задать или придумать название чата.
pub fn parse_user_intent(
    text: &str,
) -> Option<TitleIntent> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 200 {
        return None;
    }
    let lower = trimmed.to_lowercase().replace('ё', "е");

    const EXPLICIT_PREFIXES: &[&str] = &[
        "измени название чата на ",
        "поменяй название чата на ",
        "смени название чата на ",
        "обнови название чата на ",
        "переименуй название чата на ",
        "переименуй чат в ",
        "переименуй чат на ",
        "задай название чата ",
        "поставь название чата ",
        "назови чат ",
        "rename chat to ",
        "rename this chat to ",
        "change chat title to ",
        "set chat title to ",
    ];
    for prefix in EXPLICIT_PREFIXES {
        if let Some(pos) = lower.find(prefix) {
            let tail = &trimmed[pos + prefix.len()..];
            let candidate = normalize_title(tail);
            if !candidate.is_empty() {
                return Some(TitleIntent::Explicit(
                    candidate,
                ));
            }
        }
    }

    const GENERATE_PHRASES: &[&str] = &[
        "напиши название чата",
        "напиши название для чата",
        "придумай название чата",
        "придумай название для чата",
        "придумай название для этого чата",
        "сгенерируй название чата",
        "сгенерируй название для чата",
        "подбери название чата",
        "подбери название для чата",
        "сделай название чата",
        "обнови название чата",
        "измени название чата",
        "поменяй название чата",
        "переименуй чат",
        "generate chat title",
        "write a chat title",
        "suggest a chat title",
        "rename chat",
    ];
    if GENERATE_PHRASES
        .iter()
        .any(|phrase| lower.contains(phrase))
    {
        return Some(TitleIntent::Generate);
    }

    None
}

/// Генерирует короткое название чата через выбранную модель (API или локальную).
pub async fn generate_title(
    config: Configuration,
    history: &[StoredMessage],
    answer: Option<&str>,
    token: CancellationToken,
) -> Result<String> {
    let mut dialogue = String::new();
    for item in history
        .iter()
        .filter(|m| !m.content.trim().is_empty())
        .rev()
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        let role = if item.role == "user" {
            "Пользователь"
        } else {
            "Ассистент"
        };
        let snippet: String =
            item.content.trim().chars().take(400).collect();
        dialogue.push_str(&format!("{role}: {snippet}\n"));
    }
    if let Some(answer) =
        answer.filter(|s| !s.trim().is_empty())
    {
        let snippet: String =
            answer.trim().chars().take(400).collect();
        dialogue
            .push_str(&format!("Ассистент: {snippet}\n"));
    }
    ensure!(
        !dialogue.trim().is_empty(),
        "Нет текста для генерации названия чата"
    );
    let messages: Vec<Value> = vec![
        json!({
            "role": "system",
            "content": "Придумай очень короткое, точное название для этого чата (2–5 слов) на языке пользователя. Верни ТОЛЬКО само название: без кавычек, без двоеточий, без префиксов и без точки в конце."
        }),
        json!({
            "role": "user",
            "content": dialogue
        }),
    ];
    let (tx, mut rx) =
        tokio::sync::mpsc::unbounded_channel();
    let drain = tokio::spawn(async move {
        while rx.recv().await.is_some() {}
    });
    let raw =
        generation::reply(config, messages, token, tx)
            .await;
    let _ = drain.await;
    let title = normalize_title(&raw?);
    ensure!(
        !title.is_empty(),
        "Модель вернула пустое название"
    );
    Ok(title)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_generated_titles() {
        assert_eq!(
            normalize_title(
                "  «Горячая перезагрузка модулей в Python». \nПояснение"
            ),
            "Горячая перезагрузка модулей в Python"
        );
        assert_eq!(
            normalize_title(
                "Название чата: **Настройка Dioxus**"
            ),
            "Настройка Dioxus"
        );
        assert_eq!(normalize_title("   "), "");
    }

    #[test]
    fn parses_explicit_and_generate_intents() {
        assert_eq!(
            parse_user_intent(
                "измени название чата на «Модули Python»"
            ),
            Some(TitleIntent::Explicit(
                "Модули Python".into()
            ))
        );
        assert_eq!(
            parse_user_intent(
                "переименуй чат в Новый проект"
            ),
            Some(TitleIntent::Explicit(
                "Новый проект".into()
            ))
        );
        assert_eq!(
            parse_user_intent("напиши название чата"),
            Some(TitleIntent::Generate)
        );
        assert_eq!(
            parse_user_intent(
                "Придумай название для этого чата пожалуйста"
            ),
            Some(TitleIntent::Generate)
        );
        assert_eq!(
            parse_user_intent(
                "как сделать горячую перезагрузку модулей?"
            ),
            None
        );
    }
}
