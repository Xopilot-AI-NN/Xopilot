use serde_json::Value;
use std::{cell::Cell, future::Future, time::Duration};

#[derive(Clone, Copy, Debug)]
pub enum ContextTokens {
    Input(u64),
    Resident(u64),
    EstimatedText(u64),
}

#[derive(Clone, Copy, Debug)]
pub enum Rate {
    Provider(f64),
    Observed { per_second: f64, counted: bool },
}

impl Rate {
    pub(crate) fn observed(
        completion_tokens: Option<u64>,
        answer: &str,
        elapsed: Duration,
    ) -> Option<Self> {
        let count = completion_tokens
            .unwrap_or_else(|| estimate_text(answer));
        let seconds = elapsed.as_secs_f64();
        (count > 0 && seconds > 0.0).then(|| {
            Self::Observed {
                per_second: count as f64 / seconds,
                counted: completion_tokens.is_some(),
            }
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Metrics {
    pub context: ContextTokens,
    pub limit: Option<u64>,
    pub rate: Option<Rate>,
}

tokio::task_local! {
    static LAST_PASS: Cell<Option<Metrics>>;
}

// Only the chat request owns this slot; other tasks (voice, Live, etc.) cannot overwrite it.
pub async fn measure<T>(
    request: impl Future<Output = T>,
) -> (T, Option<Metrics>) {
    LAST_PASS
        .scope(Cell::new(None), async {
            let result = request.await;
            (result, LAST_PASS.with(Cell::get))
        })
        .await
}

pub(crate) fn enabled() -> bool {
    LAST_PASS.try_with(|_| ()).is_ok()
}

pub(crate) fn record(metrics: Metrics) {
    let _ =
        LAST_PASS.try_with(|slot| slot.set(Some(metrics)));
}

pub fn estimate_text(text: &str) -> u64 {
    // Bytes work better than Unicode character counts for Cyrillic. This is not a tokenizer.
    (text.len() as u64).div_ceil(4)
}

pub(crate) fn estimate_input(messages: &[Value]) -> u64 {
    messages
        .iter()
        .map(|message| {
            let content = &message["content"];
            if let Some(text) = content.as_str() {
                estimate_text(text)
            } else {
                content
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|part| {
                        (part["type"] == "text")
                            .then(|| part["text"].as_str())
                            .flatten()
                    })
                    .map(estimate_text)
                    .sum()
            }
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn estimates_text_but_not_binary_payloads() {
        let messages = [
            json!({"content":"test"}),
            json!({"content":[
                {"type":"text", "text":"Тест"},
                {"type":"image_url", "image_url":{"url":"data:image/jpeg;base64,abcde"}},
                {"type":"input_audio", "input_audio":{"data":"abcde"}},
            ]}),
        ];
        assert_eq!(estimate_input(&messages), 3);
    }

    #[tokio::test]
    async fn measures_only_the_last_pass_of_this_task() {
        let make = |count| Metrics {
            context: ContextTokens::Input(count),
            limit: None,
            rate: None,
        };
        let (_, metrics) = measure(async {
            record(make(1));
            record(make(2));
            tokio::spawn(async move { record(make(3)) })
                .await
                .unwrap();
        })
        .await;
        assert!(matches!(
            metrics.unwrap().context,
            ContextTokens::Input(2)
        ));
        assert!(measure(async {}).await.1.is_none());
    }

    #[test]
    fn observed_rate_distinguishes_provider_count_from_text_estimate()
     {
        let elapsed = Duration::from_secs(2);
        assert!(matches!(
            Rate::observed(Some(20), "test", elapsed),
            Some(Rate::Observed {
                per_second: 10.0,
                counted: true
            })
        ));
        assert!(matches!(
            Rate::observed(None, "test", elapsed),
            Some(Rate::Observed {
                per_second: 0.5,
                counted: false
            })
        ));
        assert!(
            Rate::observed(None, "test", Duration::ZERO)
                .is_none()
        );
    }
}
