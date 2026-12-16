// Описание: Автоматический подбор контекста из других чатов пользователя (как в ChatGPT).
use crate::services::db::Store;
use anyhow::Result;
use std::collections::HashSet;

const MAX_CHATS_SCANNED: usize = 60;
const MAX_MATCHED_CHATS: usize = 3;
const MAX_MESSAGES_PER_CHAT: usize = 4;
const MAX_EXCERPT_CHARS: usize = 260;
const MAX_TOTAL_CHARS: usize = 1800;

#[derive(Debug, Default)]
pub(crate) struct CrossChatContext {
    pub text: String,
    #[cfg_attr(not(test), allow(dead_code))]
    pub matched_titles: Vec<String>,
}

/// Подбирает релевантные фрагменты из других чатов по названию чата, ключевым словам или фразам памяти.
pub(crate) fn context_for_request(
    store: &Store,
    current_chat: i64,
    query: &str,
) -> Result<CrossChatContext> {
    let trimmed = query.trim();
    if trimmed.is_empty() || is_trivial_query(trimmed) {
        return Ok(CrossChatContext::default());
    }

    let lower_query = trimmed.to_lowercase();
    let recall_intent = has_recall_intent(&lower_query);
    let query_tokens = significant_tokens(&lower_query);
    if !recall_intent && query_tokens.is_empty() {
        return Ok(CrossChatContext::default());
    }

    store.with(|db| {
        let chats = db
            .list_chats()?
            .into_iter()
            .filter(|(id, _, _)| *id != current_chat)
            .take(MAX_CHATS_SCANNED)
            .collect::<Vec<_>>();

        let mut scored = Vec::new();
        for (idx, (chat_id, title, _)) in
            chats.into_iter().enumerate()
        {
            let messages = db.get_messages(chat_id)?;
            if messages.is_empty() {
                continue;
            }
            let lower_title = title.trim().to_lowercase();
            let mut score = 0usize;

            if lower_title.chars().count() >= 3
                && lower_query.contains(&lower_title)
            {
                score += 100;
            }
            for token in significant_tokens(&lower_title) {
                if query_tokens.contains(&token) {
                    score += 15;
                }
            }

            let mut matched_indices = Vec::new();
            let recent_offset =
                messages.len().saturating_sub(40);
            for (pos, message) in messages
                .iter()
                .enumerate()
                .skip(recent_offset)
            {
                let lower_msg =
                    message.content.to_lowercase();
                let mut msg_hits = 0usize;
                for token in &query_tokens {
                    if lower_msg.contains(token.as_str()) {
                        msg_hits +=
                            if token.chars().count() >= 6 {
                                8
                            } else {
                                4
                            };
                    }
                }
                if msg_hits > 0 {
                    score += msg_hits;
                    matched_indices.push(pos);
                }
            }

            // Если пользователь явно просит вспомнить прошлый разговор, но совпадений мало —
            // учитываем самые свежие чаты как запасной вариант.
            if score == 0 && recall_intent && idx < 2 {
                score = 5 - idx;
            }

            let min_threshold =
                if recall_intent { 1 } else { 10 };
            if score >= min_threshold {
                scored.push((
                    score,
                    idx,
                    title,
                    messages,
                    matched_indices,
                ));
            }
        }

        scored.sort_by(|a, b| {
            b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1))
        });

        let mut out = String::new();
        let mut matched_titles = Vec::new();
        for (_, _, title, messages, matched_indices) in
            scored.into_iter().take(MAX_MATCHED_CHATS)
        {
            let mut selected = Vec::new();
            if !matched_indices.is_empty() {
                for &pos in matched_indices
                    .iter()
                    .rev()
                    .take(MAX_MESSAGES_PER_CHAT)
                {
                    selected.push(pos);
                    if pos + 1 < messages.len() {
                        selected.push(pos + 1);
                    }
                }
            } else {
                let start = messages
                    .len()
                    .saturating_sub(MAX_MESSAGES_PER_CHAT);
                selected.extend(start..messages.len());
            }
            selected.sort_unstable();
            selected.dedup();
            if selected.len() > MAX_MESSAGES_PER_CHAT {
                let keep_from =
                    selected.len() - MAX_MESSAGES_PER_CHAT;
                selected = selected.split_off(keep_from);
            }

            let mut block =
                format!("- Чат «{}»:\n", title.trim());
            for pos in selected {
                let msg = &messages[pos];
                let speaker = if msg.role == "ai"
                    || msg.role == "assistant"
                {
                    "Xopilot"
                } else {
                    "Пользователь"
                };
                let excerpt = msg
                    .content
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(MAX_EXCERPT_CHARS)
                    .collect::<String>();
                if !excerpt.is_empty() {
                    block.push_str(&format!(
                        "  {speaker}: {excerpt}\n"
                    ));
                }
            }

            if out.chars().count() + block.chars().count()
                > MAX_TOTAL_CHARS
            {
                break;
            }
            out.push_str(&block);
            matched_titles.push(title);
        }

        Ok(CrossChatContext {
            text: out,
            matched_titles,
        })
    })
}

fn is_trivial_query(text: &str) -> bool {
    let norm = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ");
    matches!(
        norm.as_str(),
        "привет"
            | "здравствуй"
            | "здравствуйте"
            | "кто ты"
            | "ты кто"
            | "как дела"
            | "спасибо"
            | "ок"
            | "окей"
            | "пока"
            | "hi"
            | "hello"
            | "who are you"
            | "thanks"
            | "ok"
    )
}

fn has_recall_intent(lower: &str) -> bool {
    [
        "помнишь",
        "вспомни",
        "мы делали",
        "ты говорил",
        "ты мне говорил",
        "ты писал",
        "в чате",
        "в этом чате",
        "другом чате",
        "прошлом чате",
        "ранее обсуждали",
        "мы обсуждали",
        "remember",
        "earlier chat",
        "previous chat",
        "other chat",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
}

fn significant_tokens(lower: &str) -> HashSet<String> {
    const STOPWORDS: &[&str] = &[
        "это",
        "как",
        "что",
        "где",
        "когда",
        "почему",
        "зачем",
        "какой",
        "какая",
        "какие",
        "такой",
        "такая",
        "такие",
        "этот",
        "этом",
        "этой",
        "чате",
        "чат",
        "меня",
        "тебя",
        "мне",
        "тебе",
        "нами",
        "вами",
        "помнишь",
        "делали",
        "говорил",
        "писал",
        "про",
        "для",
        "или",
        "если",
        "уже",
        "ещё",
        "еще",
        "просто",
        "нужно",
        "надо",
        "можно",
        "хочу",
        "было",
        "будет",
        "быть",
        "чтобы",
        "который",
        "проект",
        "the",
        "and",
        "for",
        "that",
        "this",
        "with",
        "from",
        "about",
        "what",
        "when",
        "where",
        "remember",
        "chat",
    ];
    lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| part.chars().count() >= 3)
        .filter(|part| !STOPWORDS.contains(part))
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_other_chat_by_title_and_keywords() {
        let store = Store::new(
            advanced_xopilot::db::Database::open(
                ":memory:",
                &"b".repeat(64),
            )
            .unwrap(),
        );
        let current = store
            .with(|db| Ok(db.create_chat("Текущий")?))
            .unwrap();
        let other = store
            .with(
                |db| Ok(db.create_chat("Разбор проекта")?),
            )
            .unwrap();
        store
            .with(|db| {
                db.add_message_full(
                    other,
                    "user",
                    "У меня падает компиляция WebView на Android",
                    None,
                    None,
                    &[],
                    None,
                )?;
                db.add_message_full(
                    other,
                    "ai",
                    "Нужно обновить ndk-path и очистить target/android.",
                    None,
                    None,
                    &[],
                    None,
                )?;
                Ok(())
            })
            .unwrap();

        let ctx = context_for_request(
            &store,
            current,
            "в этом чате Разбор проекта ты мне говорил как исправить проблему с WebView",
        )
        .unwrap();
        assert_eq!(
            ctx.matched_titles,
            vec!["Разбор проекта"]
        );
        assert!(ctx.text.contains("Разбор проекта"));
        assert!(ctx.text.contains("ndk-path"));
    }
}
