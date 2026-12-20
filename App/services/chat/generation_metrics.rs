use serde_json::Value;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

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
    /// Число входных токенов, взятых из кэша промпта провайдера.
    pub cached_input: Option<u64>,
}

/// Суммарный расход одного пользовательского запроса по всем вызовам модели
/// внутри него (агентный цикл может вызывать модель несколько раз).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Totals {
    pub input: u64,
    pub cached_input: u64,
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
        self.cached_input =
            self.cached_input.saturating_add(
                metrics.cached_input.unwrap_or(0),
            );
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
        self.cached_input = self
            .cached_input
            .saturating_add(other.cached_input);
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

/// Cloned into child tasks of one request; unrelated requests own separate accumulators.
#[derive(Clone, Default)]
pub(crate) struct Accumulator(
    Arc<Mutex<(Option<Metrics>, Totals)>>,
    Arc<Mutex<Option<LiveTokens>>>,
);

// Each call owns its stream. Late chunks from a parallel specialist cannot
// overwrite the estimate for a more recently started call.
#[derive(Clone)]
pub(crate) struct LiveTokens {
    input: u64,
    bytes: Arc<std::sync::atomic::AtomicUsize>,
}

impl LiveTokens {
    pub(crate) fn push(&self, fragment: &str) {
        self.bytes.fetch_add(
            fragment.len(),
            std::sync::atomic::Ordering::Relaxed,
        );
    }
}

impl Accumulator {
    pub(crate) fn begin(&self, input: u64) -> LiveTokens {
        let stream = LiveTokens {
            input,
            bytes: Default::default(),
        };
        *self.1.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(stream.clone());
        stream
    }

    pub(crate) fn live(&self) -> Option<(u64, u64)> {
        let current = self
            .1
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let stream = current.as_ref()?;
        let bytes = stream
            .bytes
            .load(std::sync::atomic::Ordering::Relaxed);
        Some((stream.input, (bytes as u64).div_ceil(4)))
    }

    pub(crate) fn snapshot(
        &self,
    ) -> (Option<Metrics>, Totals) {
        *self
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    pub(crate) fn record(&self, metrics: Metrics) {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        state.0 = Some(metrics);
        state.1.accumulate(&metrics);
    }
}

pub fn estimate_text(text: &str) -> u64 {
    // Bytes work better than Unicode character counts for Cyrillic. This is not a tokenizer.
    (text.len() as u64).div_ceil(4)
}

pub(crate) fn estimate_input(
    messages: &[Value],
    tools: &[Value],
) -> u64 {
    let schemas = if tools.is_empty() {
        0
    } else {
        estimate_text(
            &serde_json::json!({"tools": tools})
                .to_string(),
        )
    };
    schemas + messages
        .iter()
        .map(|message| {
            let content = &message["content"];
            let text = if let Some(text) = content.as_str() {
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
            };
            let calls = message["tool_calls"].as_array()
                .filter(|calls| !calls.is_empty())
                .map_or(0, |calls| estimate_text(&serde_json::json!({"tool_calls": calls}).to_string()));
            let call_id = message["tool_call_id"].as_str().map_or(0, estimate_text);
            text + calls + call_id
        })
        .sum::<u64>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn live_estimate_counts_fragmented_utf8_and_isolates_model_calls()
     {
        let usage = Accumulator::default();
        let a = usage.begin(100);
        a.push("Я");
        a.push("Я");
        assert_eq!(usage.live(), Some((100, 1)));
        let b = usage.begin(200);
        a.push("stale");
        b.push("hello");
        assert_eq!(usage.live(), Some((200, 2)));
        assert_eq!(usage.snapshot().1.calls, 0);
    }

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
        assert_eq!(estimate_input(&messages, &[]), 3);
    }

    #[test]
    fn resident_count_is_not_charged_as_prompt_tokens() {
        let mut totals = Totals::default();
        totals.accumulate(&Metrics {
            cached_input: None,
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

    #[test]
    fn estimates_tool_messages_and_schemas_without_text() {
        let messages = [
            json!({"tool_calls":[{"id":"call_1","function":{"name":"search","arguments":"{}"}}]}),
            json!({"tool_call_id":"call_1"}),
        ];
        let tools = [
            json!({"type":"function","function":{"name":"search","parameters":{"type":"object"}}}),
        ];
        assert!(estimate_input(&messages[..1], &[]) > 0);
        assert_eq!(
            estimate_input(&messages[1..], &[]),
            estimate_text("call_1")
        );
        assert!(
            estimate_input(&messages, &tools)
                > estimate_input(&messages, &[])
        );
    }

    #[tokio::test]
    async fn includes_child_tasks_but_keeps_requests_separate()
     {
        let make = |count| Metrics {
            cached_input: None,
            context: ContextTokens::Input(count),
            limit: None,
            rate: None,
            output: None,
            elapsed: None,
            input_rate: None,
        };
        let accumulator = Accumulator::default();
        let other = Accumulator::default();
        accumulator.record(make(1));
        accumulator.record(make(2));
        let child = accumulator.clone();
        let unrelated = other.clone();
        tokio::spawn(async move {
            child.record(make(3));
            unrelated.record(make(99));
        })
        .await
        .unwrap();
        let (metrics, totals) = accumulator.snapshot();
        assert!(matches!(
            metrics.unwrap().context,
            ContextTokens::Input(3)
        ));
        assert_eq!(totals.input, 6);
        assert_eq!(totals.calls, 3);
        assert!(totals.present);
        assert!(totals.exact());
        assert_eq!(other.snapshot().1.input, 99);
        let (metrics, totals) =
            Accumulator::default().snapshot();
        assert!(metrics.is_none());
        assert_eq!(totals, Totals::default());
    }

    #[test]
    fn totals_accumulate_across_model_calls() {
        let make = |input: u64,
                    output: u64,
                    exact: bool| {
            Metrics {
                cached_input: None,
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
        let accumulator = Accumulator::default();
        accumulator.record(make(100, 20, true));
        accumulator.record(make(50, 10, false));
        let (metrics, totals) = accumulator.snapshot();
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

    #[test]
    fn totals_keep_exact_only_when_every_contribution_is_exact()
     {
        let make = |exact: bool| Metrics {
            cached_input: None,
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
        let accumulator = Accumulator::default();
        accumulator.record(make(true));
        assert!(accumulator.snapshot().1.exact());
        accumulator.record(make(false));
        assert!(!accumulator.snapshot().1.exact());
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
