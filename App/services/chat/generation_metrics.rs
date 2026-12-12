use serde_json::Value;
use std::{cell::Cell, future::Future, time::Duration};

#[derive(Clone, Copy, Debug)]
pub enum ContextTokens {
    Input(u64),
    Resident { used: u64, estimated_input: u64 },
    EstimatedText(u64),
}

/// Токены ответа. `exact` — значение провайдера, иначе оценка по объёму текста.
#[derive(Clone, Copy, Debug)]
pub struct OutputTokens {
    pub tokens: u64,
    pub exact: bool,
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
    pub output: Option<OutputTokens>,
    pub elapsed: Option<Duration>,
    /// Скорость обработки входа (prefill), если провайдер её сообщает.
    pub input_rate: Option<f64>,
}

/// Суммарный расход одного пользовательского запроса по всем вызовам модели
/// внутри него (агентный цикл может вызывать модель несколько раз).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Totals {
    pub input: u64,
    pub output: u64,
    pub seconds: f64,
    pub calls: u32,
    /// Вход точен (провайдер или локальный счётчик), без оценки по объёму текста.
    pub exact_input: bool,
    /// Ответ точен (провайдер), без оценки по объёму текста.
    pub exact_output: bool,
    pub present: bool,
}

impl Totals {
    pub(crate) fn accumulate(&mut self, metrics: &Metrics) {
        let (input, input_exact) = match metrics.context {
            ContextTokens::Input(count) => (count, true),
            // LiteRT measures occupancy after the reply, not prompt usage.
            ContextTokens::Resident {
                estimated_input,
                ..
            } => (estimated_input, false),
            ContextTokens::EstimatedText(count) => {
                (count, false)
            }
        };
        let (output, output_exact) =
            metrics.output.map_or((0, true), |output| {
                (output.tokens, output.exact)
            });
        self.input = self.input.saturating_add(input);
        self.output = self.output.saturating_add(output);
        self.seconds += metrics
            .elapsed
            .map_or(0.0, |elapsed| elapsed.as_secs_f64());
        self.calls = self.calls.saturating_add(1);
        if self.present {
            self.exact_input &= input_exact;
            self.exact_output &= output_exact;
        } else {
            self.exact_input = input_exact;
            self.exact_output = output_exact;
        }
        self.present = true;
    }

    pub(crate) fn _merge(&mut self, other: Self) {
        if !other.present {
            return;
        }
        if !self.present {
            *self = other;
            return;
        }
        self.input = self.input.saturating_add(other.input);
        self.output =
            self.output.saturating_add(other.output);
        self.calls = self.calls.saturating_add(other.calls);
        self.seconds += other.seconds;
        self.exact_input &= other.exact_input;
        self.exact_output &= other.exact_output;
    }

    pub fn total(&self) -> u64 {
        self.input.saturating_add(self.output)
    }

    pub fn exact(&self) -> bool {
        self.exact_input && self.exact_output
    }
}

tokio::task_local! {
    static LAST_PASS: Cell<Option<Metrics>>;
    static TOTALS: Cell<Totals>;
}

// Only the chat request owns this slot; other tasks (voice, Live, etc.) cannot overwrite it.
pub async fn measure<T>(
    request: impl Future<Output = T>,
) -> (T, Option<Metrics>, Totals) {
    LAST_PASS
        .scope(
            Cell::new(None),
            TOTALS.scope(
                Cell::new(Totals::default()),
                async {
                    let result = request.await;
                    (
                        result,
                        LAST_PASS.with(Cell::get),
                        TOTALS.with(Cell::get),
                    )
                },
            ),
        )
        .await
}

pub(crate) fn enabled() -> bool {
    LAST_PASS.try_with(|_| ()).is_ok()
}

pub(crate) fn record(metrics: Metrics) {
    let _ =
        LAST_PASS.try_with(|slot| slot.set(Some(metrics)));
    let _ = TOTALS.try_with(|slot| {
        let mut totals = slot.get();
        totals.accumulate(&metrics);
        slot.set(totals);
    });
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

    #[test]
    fn resident_count_is_not_charged_as_prompt_tokens() {
        let mut totals = Totals::default();
        totals.accumulate(&Metrics {
            context: ContextTokens::Resident {
                used: 165,
                estimated_input: 130,
            },
            limit: Some(4096),
            rate: None,
            output: Some(OutputTokens {
                tokens: 20,
                exact: false,
            }),
            elapsed: None,
            input_rate: None,
        });
        assert_eq!(
            (totals.input, totals.output, totals.total()),
            (130, 20, 150)
        );
        assert!(!totals.exact_input);
    }

    #[tokio::test]
    async fn measures_only_the_last_pass_of_this_task() {
        let make = |count| Metrics {
            context: ContextTokens::Input(count),
            limit: None,
            rate: None,
            output: None,
            elapsed: None,
            input_rate: None,
        };
        let (_, metrics, totals) = measure(async {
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
        // Записи этой задачи суммируются; запись из другой задачи не попадает никуда.
        assert_eq!(totals.input, 3);
        assert_eq!(totals.calls, 2);
        assert!(totals.present);
        assert!(totals.exact());
        let (_, metrics, totals) = measure(async {}).await;
        assert!(metrics.is_none());
        assert_eq!(totals, Totals::default());
    }

    #[tokio::test]
    async fn totals_accumulate_across_model_calls() {
        let make = |input: u64,
                    output: u64,
                    exact: bool| {
            Metrics {
                context: if exact {
                    ContextTokens::Input(input)
                } else {
                    ContextTokens::EstimatedText(input)
                },
                limit: None,
                rate: None,
                output: Some(OutputTokens {
                    tokens: output,
                    exact,
                }),
                elapsed: Some(Duration::from_millis(500)),
                input_rate: None,
            }
        };
        let (_, metrics, totals) = measure(async {
            record(make(100, 20, true));
            record(make(50, 10, false));
        })
        .await;
        // Последний вызов — второй, сумма — по обоим.
        assert!(matches!(
            metrics.unwrap().context,
            ContextTokens::EstimatedText(50)
        ));
        assert_eq!(totals.input, 150);
        assert_eq!(totals.output, 30);
        assert_eq!(totals.total(), 180);
        assert_eq!(totals.calls, 2);
        assert_eq!(totals.seconds, 1.0);
        assert!(!totals.exact());
        assert!(!totals.exact_input);
        assert!(!totals.exact_output);
        assert!(totals.present);
    }

    #[tokio::test]
    async fn totals_keep_exact_only_when_every_contribution_is_exact()
     {
        let make = |exact: bool| Metrics {
            context: if exact {
                ContextTokens::Input(7)
            } else {
                ContextTokens::EstimatedText(7)
            },
            limit: None,
            rate: None,
            output: Some(OutputTokens { tokens: 3, exact }),
            elapsed: Some(Duration::from_secs(1)),
            input_rate: None,
        };
        let (_, _, totals) =
            measure(async { record(make(true)) }).await;
        assert!(totals.exact());
        let (_, _, totals) = measure(async {
            record(make(true));
            record(make(false));
        })
        .await;
        assert!(!totals.exact());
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
