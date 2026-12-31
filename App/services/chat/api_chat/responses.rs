// Описание: Клиент OpenAI Responses API для подписки ChatGPT (Codex OAuth).
use super::codex_auth::{self, CODEX_RESPONSES_URL};
use super::messages::ChatReply;
use crate::services::generation::metrics::{
    self, ContextTokens, Metrics, OutputTokens, Rate,
};
use anyhow::{Context, Result, bail, ensure};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;
use tokio_util::sync::CancellationToken;

/// Преобразует историю сообщений Xopilot в формат OpenAI Responses API (`store: false`).
pub(super) fn build_payload(
    model: &str,
    messages: &[Value],
) -> Value {
    let mut instructions = Vec::<String>::new();
    let mut input = Vec::<Value>::new();

    for msg in messages {
        let role = msg["role"].as_str().unwrap_or("user");
        let content = &msg["content"];
        if role == "system" {
            if let Some(text) = content.as_str()
                && !text.trim().is_empty()
            {
                instructions.push(text.to_owned());
            }
            continue;
        }
        let assistant = role == "assistant";
        let text_type = if assistant {
            "output_text"
        } else {
            "input_text"
        };
        let mut parts = Vec::<Value>::new();
        match content {
            Value::String(text) => {
                if !text.is_empty() {
                    parts.push(json!({
                        "type": text_type,
                        "text": text,
                    }));
                }
            }
            Value::Array(items) => {
                for item in items {
                    if let Some(text) =
                        item["text"].as_str()
                    {
                        parts.push(json!({
                            "type": text_type,
                            "text": text,
                        }));
                    } else if !assistant
                        && let Some(url) = item["image_url"]
                            ["url"]
                            .as_str()
                    {
                        parts.push(json!({
                            "type": "input_image",
                            "image_url": url,
                        }));
                    }
                }
            }
            _ => {}
        }
        if !parts.is_empty() {
            input.push(json!({
                "role": if assistant { "assistant" } else { "user" },
                "content": parts,
            }));
        }
    }

    let mut body = json!({
        "model": model.trim(),
        "input": input,
        "store": false,
        "stream": true,
    });
    if !instructions.is_empty() {
        body["instructions"] =
            Value::String(instructions.join("\n\n"));
    }
    body
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct ResponseUsage {
    pub prompt: Option<u64>,
    pub completion: Option<u64>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct SseChunk {
    pub text_delta: Option<String>,
    pub reasoning_delta: Option<String>,
    pub usage: Option<ResponseUsage>,
    pub error: Option<String>,
    pub done: bool,
}

/// Разбирает одну JSON-строку `data:` из потока SSE OpenAI Responses API.
pub(super) fn parse_sse_event(data: &str) -> SseChunk {
    let trimmed = data.trim();
    if trimmed == "[DONE]" {
        return SseChunk {
            done: true,
            ..Default::default()
        };
    }
    let Ok(value) = serde_json::from_str::<Value>(trimmed)
    else {
        return SseChunk::default();
    };
    match value["type"].as_str().unwrap_or_default() {
        "response.output_text.delta" => SseChunk {
            text_delta: value["delta"]
                .as_str()
                .map(str::to_owned),
            ..Default::default()
        },
        "response.reasoning_summary_text.delta" => {
            SseChunk {
                reasoning_delta: value["delta"]
                    .as_str()
                    .map(str::to_owned),
                ..Default::default()
            }
        }
        "response.completed" => {
            let usage = value["response"]["usage"]
                .as_object()
                .map(|u| ResponseUsage {
                    prompt: u
                        .get("input_tokens")
                        .and_then(Value::as_u64),
                    completion: u
                        .get("output_tokens")
                        .and_then(Value::as_u64),
                });
            SseChunk {
                usage,
                done: true,
                ..Default::default()
            }
        }
        "response.failed" | "error" => {
            let msg = value["response"]["error"]["message"]
                .as_str()
                .or_else(|| {
                    value["error"]["message"].as_str()
                })
                .or_else(|| value["message"].as_str())
                .unwrap_or("Ошибка ответа Codex")
                .to_owned();
            SseChunk {
                error: Some(msg),
                done: true,
                ..Default::default()
            }
        }
        _ => SseChunk::default(),
    }
}

fn codex_http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(20))
        .build()
        .context("Не удалось создать HTTP-клиент Codex")
}

/// Отправляет потоковый запрос к `https://chatgpt.com/backend-api/codex/responses`.
pub(super) async fn generate_codex_reply(
    model: &str,
    messages: Vec<Value>,
    cancelled: CancellationToken,
    updates: UnboundedSender<String>,
    metrics: Option<&metrics::Accumulator>,
) -> Result<ChatReply> {
    let store = super::REQUEST_STORE
        .try_with(Clone::clone)
        .context(
            "Сессия Codex недоступна вне контекста чата",
        )?;
    ensure!(
        !model.trim().is_empty(),
        "Выберите модель Codex"
    );
    let mut payload = build_payload(model, &messages);
    if let Ok(Some(effort)) =
        crate::services::api_chat::reasoning::load_for_api(
            &store,
            CODEX_RESPONSES_URL,
            model,
        )
    {
        payload["reasoning"] = json!({
            "effort": effort.wire_level(),
            "summary": "auto",
        });
    }
    let client = codex_http_client()?;

    let mut retried = false;
    let response = loop {
        ensure!(
            !cancelled.is_cancelled(),
            "Генерация остановлена"
        );
        let token =
            codex_auth::active_token(&store, retried)
                .await?;
        let mut req = client
            .post(CODEX_RESPONSES_URL)
            .bearer_auth(token.access_token.as_str())
            .header("originator", "codex_cli_rs")
            .header(
                reqwest::header::ACCEPT,
                "text/event-stream",
            )
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/json",
            )
            .json(&payload);
        if !token.account_id.trim().is_empty() {
            req = req.header(
                "ChatGPT-Account-Id",
                token.account_id.trim(),
            );
        }
        let resp = tokio::select! {
            _ = cancelled.cancelled() => bail!("Генерация остановлена"),
            res = req.send() => res.context("Сетевая ошибка Codex")?,
        };
        if resp.status()
            == reqwest::StatusCode::UNAUTHORIZED
            && !retried
        {
            retried = true;
            continue;
        }
        if !resp.status().is_success() {
            let status = resp.status();
            let text =
                resp.text().await.unwrap_or_default();
            let detail =
                serde_json::from_str::<Value>(&text)
                    .ok()
                    .and_then(|v| {
                        v["error"]["message"]
                            .as_str()
                            .or_else(|| {
                                v["detail"].as_str()
                            })
                            .map(str::to_owned)
                    })
                    .unwrap_or_else(|| {
                        text.chars().take(240).collect()
                    });
            bail!("Codex вернул HTTP {status}: {detail}");
        }
        break resp;
    };

    let started = Instant::now();
    let mut stream = response.bytes_stream();
    let mut buffer = String::new();
    let mut text = String::new();
    let mut reasoning = String::new();
    let mut usage = ResponseUsage::default();
    let mut done = false;

    while !done {
        let next = tokio::select! {
            _ = cancelled.cancelled() => bail!("Генерация остановлена"),
            chunk = stream.next() => chunk,
        };
        let Some(chunk) = next else {
            break;
        };
        let bytes =
            chunk.context("Ошибка чтения потока Codex")?;
        buffer.push_str(&String::from_utf8_lossy(&bytes));
        while let Some(pos) = buffer.find('\n') {
            let line = buffer[..pos]
                .trim_end_matches('\r')
                .to_owned();
            buffer.drain(..=pos);
            let Some(data) = line.strip_prefix("data:")
            else {
                continue;
            };
            let parsed = parse_sse_event(data);
            if let Some(err) = parsed.error {
                bail!("{err}");
            }
            if let Some(delta) = parsed.text_delta
                && !delta.is_empty()
            {
                text.push_str(&delta);
                let _ = updates.send(delta);
            }
            if let Some(delta) = parsed.reasoning_delta {
                reasoning.push_str(&delta);
            }
            if let Some(u) = parsed.usage {
                usage = u;
            }
            if parsed.done {
                done = true;
                break;
            }
        }
    }

    if let Some(acc) = metrics {
        let elapsed = started.elapsed();
        let context = usage.prompt.map_or(
            ContextTokens::EstimatedText(0),
            ContextTokens::Input,
        );
        let output =
            usage.completion.map(|tokens| OutputTokens {
                tokens,
                exact: true,
            });
        let rate = Rate::observed(
            usage.completion,
            &text,
            elapsed,
        );
        acc.record(Metrics {
            context,
            limit: None,
            rate,
            output,
            elapsed: Some(elapsed),
            input_rate: None,
            cached_input: None,
        });
    }

    Ok(ChatReply { text, image: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_stateless_responses_payload() {
        let messages = vec![
            json!({"role": "system", "content": "Be concise."}),
            json!({"role": "user", "content": "Hello"}),
            json!({"role": "assistant", "content": "Hi!"}),
        ];
        let payload =
            build_payload("gpt-5.3-codex", &messages);
        assert_eq!(payload["model"], "gpt-5.3-codex");
        assert_eq!(payload["store"], false);
        assert_eq!(payload["stream"], true);
        assert_eq!(payload["instructions"], "Be concise.");
        assert_eq!(
            payload["input"][0]["content"][0]["type"],
            "input_text"
        );
        assert_eq!(
            payload["input"][1]["content"][0]["type"],
            "output_text"
        );
    }

    #[test]
    fn parses_sse_text_reasoning_usage_and_error() {
        let text = parse_sse_event(
            r#"{"type":"response.output_text.delta","delta":"Привет"}"#,
        );
        assert_eq!(
            text.text_delta.as_deref(),
            Some("Привет")
        );

        let thought = parse_sse_event(
            r#"{"type":"response.reasoning_summary_text.delta","delta":"Думаю"}"#,
        );
        assert_eq!(
            thought.reasoning_delta.as_deref(),
            Some("Думаю")
        );

        let done = parse_sse_event(
            r#"{"type":"response.completed","response":{"usage":{"input_tokens":12,"output_tokens":34}}}"#,
        );
        assert!(done.done);
        assert_eq!(done.usage.unwrap().prompt, Some(12));
        assert_eq!(
            done.usage.unwrap().completion,
            Some(34)
        );

        let err = parse_sse_event(
            r#"{"type":"error","error":{"message":"Quota exceeded"}}"#,
        );
        assert_eq!(
            err.error.as_deref(),
            Some("Quota exceeded")
        );
        assert!(err.done);
    }
}
