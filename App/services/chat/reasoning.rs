use crate::services::db::Store;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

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
    Off,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    #[serde(alias = "max")]
    Maximum,
    Ultra,
    Persistent,
    Auto,
}

impl Effort {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Выкл",
            Self::Minimal => "Минимальное",
            Self::Low => "Низкое",
            Self::Medium => "Среднее",
            Self::High => "Высокое",
            Self::Xhigh => "Сверхвысокое",
            Self::Maximum => "Максимальное",
            Self::Ultra => "Ультра",
            Self::Persistent => "Постоянное",
            Self::Auto => "Авто",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Off => "Выкл",
            Self::Minimal => "Мин",
            Self::Low => "Низ",
            Self::Medium => "Сред",
            Self::High => "Выс",
            Self::Xhigh => "XHigh",
            Self::Maximum => "Макс",
            Self::Ultra => "Ultra",
            Self::Persistent => "Persist",
            Self::Auto => "Авто",
        }
    }

    pub(super) fn wire_level(self) -> &'static str {
        match self {
            Self::Off => "none",
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Maximum => "max",
            Self::Ultra => "ultra",
            Self::Persistent => "persistent",
            Self::Auto => "auto",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    GeminiBudget,
    GeminiBudgetRequired,
    GeminiLowHigh,
    GeminiLevel,
    OpenAi,
    OpenAiGpt5,
    OpenAiAstra63,
    Claude,
}

impl Control {
    pub fn levels(self) -> &'static [Effort] {
        use Effort::{
            Auto, High, Low, Maximum, Medium, Off,
            Persistent, Ultra, Xhigh,
        };
        match self {
            Self::GeminiBudget => {
                &[Off, Low, Medium, High, Auto]
            }
            Self::GeminiBudgetRequired => {
                &[Low, Medium, High, Auto]
            }
            Self::GeminiLowHigh => &[Low, High],
            Self::GeminiLevel => {
                &[Low, Medium, High, Xhigh]
            }
            Self::OpenAi => &[Low, Medium, High],
            Self::OpenAiGpt5 => {
                &[Low, Medium, High, Xhigh, Ultra]
            }
            Self::OpenAiAstra63 => &[
                Low, Medium, High, Xhigh, Ultra, Persistent,
            ],
            Self::Claude => {
                &[Low, Medium, High, Xhigh, Maximum]
            }
        }
    }

    pub fn for_chat(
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
            return if model.starts_with("gemini-2.5-pro") {
                Some(Self::GeminiBudgetRequired)
            } else if model.starts_with("gemini-2.5-") {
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
                "gemini-4-helium",
                "gemini-helium",
            ]
            .iter()
            .any(|base| {
                model == *base
                    || model.strip_prefix(base).is_some_and(
                        |suffix| suffix.starts_with('-'),
                    )
            }) || model.contains("helium")
            {
                Some(Self::GeminiLevel)
            } else {
                None
            };
        }
        let is_codex =
            super::codex_auth::is_codex_url(url.as_str());
        if is_codex
            || (url.host_str() == Some("api.openai.com")
                && url.path() == "/v1/chat/completions")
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
            if matches!(
                base,
                "o1" | "o3" | "o3-mini" | "o4-mini"
            ) {
                return Some(Self::OpenAi);
            }
            if base == "gpt-6.3-astra" {
                return Some(Self::OpenAiAstra63);
            }
            if matches!(
                base,
                "gpt-5"
                    | "gpt-5-codex"
                    | "gpt-5-mini"
                    | "gpt-5-nano"
                    | "gpt-5.1"
                    | "gpt-5.1-codex"
                    | "gpt-5.1-codex-max"
                    | "gpt-5.1-codex-mini"
                    | "gpt-5.2"
                    | "gpt-5.2-codex"
                    | "gpt-5.3-codex"
                    | "gpt-5.3-codex-spark"
                    | "gpt-5.4"
                    | "gpt-5.4-mini"
                    | "gpt-5.4-nano"
                    | "gpt-5.5"
                    | "gpt-5.6-luna"
                    | "gpt-5.6-sol"
                    | "gpt-5.6-terra"
                    | "gpt-6-astra"
                    | "gpt-6-luna"
                    | "gpt-6-sol"
                    | "gpt-6.1-sol"
                    | "gpt-6.1-terra"
                    | "gpt-6.2-astra"
                    | "gpt-6.2-sol"
            ) {
                return Some(Self::OpenAiGpt5);
            }
            if is_codex
                && (base.starts_with("gpt-5")
                    || base.starts_with("gpt-6"))
            {
                return Some(Self::OpenAiGpt5);
            }
        }
        let lower = model.to_ascii_lowercase();
        let claude_name = lower
            .rsplit('/')
            .next()
            .unwrap_or(lower.as_str());
        if claude_name.starts_with("claude-") {
            return Some(Self::Claude);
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
            Self::GeminiBudget
            | Self::GeminiBudgetRequired => {
                let budget = match effort {
                    Effort::Off => 0,
                    Effort::Minimal => 512,
                    Effort::Low => 1024,
                    Effort::Medium => 8192,
                    Effort::High => 24576,
                    Effort::Xhigh => 28672,
                    Effort::Maximum => 32768,
                    Effort::Ultra => 49152,
                    Effort::Persistent => 65536,
                    Effort::Auto => -1,
                };
                body["extra_body"]["google"]["thinking_config"]
                    ["thinking_budget"] = json!(budget);
            }
            Self::GeminiLevel | Self::GeminiLowHigh => {
                body["extra_body"]["google"]["thinking_config"]
                    ["thinking_level"] =
                    json!(effort.wire_level());
            }
            Self::OpenAi
            | Self::OpenAiGpt5
            | Self::OpenAiAstra63
            | Self::Claude => {
                body["reasoning_effort"] =
                    json!(effort.wire_level())
            }
        }
    }
}

fn storage_key(url: &str, model: &str) -> String {
    let normalized_url = url.trim().trim_end_matches('/');
    let normalized_model = model
        .trim()
        .strip_prefix("models/")
        .unwrap_or(model.trim());
    let mut hasher = Sha256::new();
    hasher.update(normalized_url.as_bytes());
    hasher.update(b"\0");
    hasher.update(normalized_model.as_bytes());
    let digest = hex::encode(hasher.finalize());
    format!("model_reasoning:{}", &digest[..24])
}

/// Загружает сохранённый уровень мышления для конкретной пары (провайдер, модель).
pub fn load_for_api(
    store: &Store,
    url: &str,
    model: &str,
) -> Result<Option<Effort>> {
    let key = storage_key(url, model);
    let parsed: Option<Effort> = store.read(&key)?;
    if let Some(effort) = parsed
        && let Ok(parsed_url) = reqwest::Url::parse(url)
        && let Some(control) =
            Control::for_chat(&parsed_url, model)
        && control.levels().contains(&effort)
    {
        return Ok(Some(effort));
    }
    Ok(None)
}

/// Сохраняет уровень мышления отдельно для конкретной модели и провайдера.
pub fn save_for_api(
    store: &Store,
    url: &str,
    model: &str,
    effort: Option<Effort>,
) -> Result<()> {
    let key = storage_key(url, model);
    let filtered = effort.filter(|value| {
        reqwest::Url::parse(url).ok().is_some_and(|u| {
            Control::for_chat(&u, model)
                .is_some_and(|c| c.levels().contains(value))
        })
    });
    store.write(&key, &filtered)
}

pub(crate) fn load_for_configuration(
    store: &Store,
    config: &crate::services::generation::Configuration,
) -> Option<Effort> {
    match config {
        crate::services::generation::Configuration::Api(
            api,
        ) => {
            let endpoint = super::endpoint(api);
            load_for_api(store, &endpoint, &api.model)
                .ok()
                .flatten()
        }
        crate::services::generation::Configuration::Local {
            ..
        } => None,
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
        || model.contains("helium")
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_capabilities_and_per_model_storage()
    -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::new(
            advanced_xopilot::db::Database::open(
                dir.path().join("reasoning.db"),
                "key",
            )?,
        );

        let gemini_url = "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions";
        let openai_url =
            "https://api.openai.com/v1/chat/completions";

        // Gemini 2.5 Flash supports Off/Low/Medium/High/Auto; Pro does not support Off.
        let flash = Control::for_chat(
            &reqwest::Url::parse(gemini_url)?,
            "gemini-2.5-flash",
        )
        .unwrap();
        assert!(flash.levels().contains(&Effort::Off));
        assert!(flash.levels().contains(&Effort::Auto));

        let pro = Control::for_chat(
            &reqwest::Url::parse(gemini_url)?,
            "gemini-2.5-pro",
        )
        .unwrap();
        assert!(!pro.levels().contains(&Effort::Off));

        // Unknown model returns None and never stores/sends unsupported values.
        assert!(
            Control::for_chat(
                &reqwest::Url::parse(openai_url)?,
                "gpt-4o",
            )
            .is_none()
        );

        save_for_api(
            &store,
            gemini_url,
            "gemini-2.5-flash",
            Some(Effort::Off),
        )?;
        save_for_api(
            &store,
            openai_url,
            "o3-mini",
            Some(Effort::High),
        )?;

        assert_eq!(
            load_for_api(
                &store,
                gemini_url,
                "gemini-2.5-flash"
            )?,
            Some(Effort::Off)
        );
        assert_eq!(
            load_for_api(&store, openai_url, "o3-mini")?,
            Some(Effort::High)
        );
        // Switching to a model that does not support Off does not inherit Off.
        save_for_api(
            &store,
            gemini_url,
            "gemini-2.5-pro",
            Some(Effort::Off),
        )?;
        assert_eq!(
            load_for_api(
                &store,
                gemini_url,
                "gemini-2.5-pro"
            )?,
            None
        );
        Ok(())
    }
}
