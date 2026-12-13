use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Effort {
    Low,
    Medium,
    High,
}

impl Effort {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Low => "Низкое",
            Self::Medium => "Среднее",
            Self::High => "Высокое",
        }
    }

    fn wire_level(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Control {
    GeminiBudget,
    GeminiLevel,
    GeminiLowHigh,
    OpenAi,
}

impl Control {
    pub(crate) fn levels(self) -> &'static [Effort] {
        use Effort::{High, Low, Medium};
        match self {
            Self::GeminiLowHigh => &[Low, High],
            _ => &[Low, Medium, High],
        }
    }

    pub(super) fn for_chat(
        url: &reqwest::Url,
        model: &str,
    ) -> Option<Self> {
        if url.scheme() != "https" {
            return None;
        }
        let model =
            model.strip_prefix("models/").unwrap_or(model);
        if super::is_google_ai_studio(url)
            && gemini_summaries(model)
        {
            return if model.starts_with("gemini-2.5-") {
                Some(Self::GeminiBudget)
            } else if model.starts_with("gemini-3-pro") {
                Some(Self::GeminiLowHigh)
            } else if [
                "gemini-3-flash",
                "gemini-3.1-pro",
                "gemini-3.1-flash-lite",
                "gemini-3.5-flash",
                "gemini-3.6-flash",
                "gemini-3.8-flash",
                "gemini-4-carbon",
                "gemini-4-argon",
                "gemini-4-neon",
                "gemini-4-hydrogen",
            ]
            .iter()
            .any(|base| {
                model == *base
                    || model.strip_prefix(base).is_some_and(
                        |suffix| suffix.starts_with('-'),
                    )
            }) {
                Some(Self::GeminiLevel)
            } else {
                None
            };
        }
        if url.host_str() == Some("api.openai.com")
            && url.path() == "/v1/chat/completions"
        {
            // Снимки по дате наследуют уровни базовой модели. Chat Latest и Pro
            // могут иметь фиксированный режим или не поддерживать Chat Completions.
            let base = model
                .len()
                .checked_sub(11)
                .and_then(|at| model.split_at_checked(at))
                .filter(|(_, suffix)| {
                    suffix.starts_with("-20")
                        && suffix.as_bytes()[5] == b'-'
                        && suffix.as_bytes()[8] == b'-'
                        && suffix.split('-').skip(1).all(
                            |part| {
                                part.bytes().all(|b| {
                                    b.is_ascii_digit()
                                })
                            },
                        )
                })
                .map_or(model, |(base, _)| base);
            return matches!(
                base,
                "o1" | "o3"
                    | "o3-mini"
                    | "o4-mini"
                    | "gpt-5"
                    | "gpt-5-mini"
                    | "gpt-5-nano"
                    | "gpt-5.1"
                    | "gpt-5.2"
                    | "gpt-5.4"
                    | "gpt-5.4-mini"
                    | "gpt-5.4-nano"
                    | "gpt-5.5"
                    | "gpt-6-astra"
                    | "gpt-6.1-sol"
                    | "gpt-6.2-sol"
                    | "gpt-6.3-astra"
            )
            .then_some(Self::OpenAi);
        }
        None
    }

    pub(super) fn apply(
        self,
        body: &mut Value,
        effort: Effort,
    ) {
        if !self.levels().contains(&effort) {
            return;
        }
        match self {
            Self::GeminiBudget => {
                let budget = match effort {
                    Effort::Low => 1024,
                    Effort::Medium => 8192,
                    Effort::High => 24576,
                };
                body["extra_body"]["google"]["thinking_config"]
                    ["thinking_budget"] = json!(budget);
            }
            Self::GeminiLevel | Self::GeminiLowHigh => {
                body["extra_body"]["google"]["thinking_config"]
                    ["thinking_level"] =
                    json!(effort.wire_level());
            }
            Self::OpenAi => {
                body["reasoning_effort"] =
                    json!(effort.wire_level())
            }
        }
    }
}

pub(super) fn gemini_summaries(model: &str) -> bool {
    let model =
        model.strip_prefix("models/").unwrap_or(model);
    let thinking = [
        "gemini-2.5-",
        "gemini-3-",
        "gemini-3.",
        "gemini-4-",
        "gemini-4.",
    ]
    .iter()
    .any(|prefix| model.starts_with(prefix))
        || matches!(
            model,
            "gemini-flash-latest"
                | "gemini-flash-lite-latest"
                | "gemini-pro-latest"
        );
    thinking
        && !["-image", "-tts", "-native-audio", "-live"]
            .iter()
            .any(|suffix| model.contains(suffix))
}
