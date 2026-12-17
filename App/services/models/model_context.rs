//! Метаданные контекстного окна API-моделей, без запуска генерации.
use crate::services::{api_chat::ApiConfig, http_client};
use reqwest::{Client, Url};
use serde_json::Value;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContextLimit {
    Server(u64),
    Input(u64),
    Model(u64),
}

impl ContextLimit {
    pub(crate) fn tokens(self) -> u64 {
        match self {
            Self::Server(n)
            | Self::Input(n)
            | Self::Model(n) => n,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Server(_) => "Лимит сервера",
            Self::Input(_) => "Лимит входа модели",
            Self::Model(_) => "Окно модели по данным API",
        }
    }
}

fn positive(value: &Value) -> Option<u64> {
    value.as_u64().filter(|n| *n > 0)
}

fn advertised(
    value: &Value,
    id: &str,
) -> Option<ContextLimit> {
    let entry = value["data"]
        .as_array()?
        .iter()
        .find(|row| row["id"].as_str() == Some(id))?;
    positive(&entry["inputTokenLimit"])
        .or_else(|| positive(&entry["max_input_tokens"]))
        .map(ContextLimit::Input)
        .or_else(|| {
            positive(&entry["context_length"])
                .or_else(|| {
                    positive(&entry["contextLength"])
                })
                .or_else(|| {
                    positive(&entry["context_window"])
                })
                .or_else(|| {
                    positive(&entry["contextWindow"])
                })
                .or_else(|| {
                    positive(&entry["max_context_length"])
                })
                .or_else(|| {
                    positive(&entry["max_model_len"])
                })
                .map(ContextLimit::Model)
        })
}

async fn get(
    client: &Client,
    url: Url,
    key: &str,
    google: bool,
) -> Option<Value> {
    let mut request = client.get(url);
    if !key.is_empty() {
        request = if google {
            request.header("x-goog-api-key", key)
        } else {
            request.bearer_auth(key)
        };
    }
    request
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()
}

pub(crate) fn from_cache(
    input_token_limit: Option<u64>,
    context_length: Option<u64>,
) -> Option<ContextLimit> {
    input_token_limit
        .filter(|n| *n > 0)
        .map(ContextLimit::Input)
        .or_else(|| {
            context_length
                .filter(|n| *n > 0)
                .map(ContextLimit::Model)
        })
}

pub(crate) async fn fetch(
    config: ApiConfig,
    cached: Option<ContextLimit>,
    has_catalog: bool,
) -> Option<ContextLimit> {
    let config = config.validate().ok()?;
    let mut base = Url::parse(&config.url).ok()?;
    let client = http_client::builder()
        .ok()?
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(3))
        .build()
        .ok()?;
    let path = base.path().trim_end_matches('/').to_owned();
    if base.host_str()
        == Some("generativelanguage.googleapis.com")
        && matches!(
            path.as_str(),
            "/v1beta/openai" | "/v1/openai"
        )
    {
        let version = path.trim_end_matches("/openai");
        let id = config
            .model
            .strip_prefix("models/")
            .unwrap_or(&config.model);
        if id.contains('/') || matches!(id, "." | "..") {
            return None;
        }
        base.set_path(version);
        base.path_segments_mut()
            .ok()?
            .extend(["models", id]);
        if let Some(limit @ ContextLimit::Input(_)) = cached
        {
            return Some(limit);
        }
        let value =
            get(&client, base, &config.key, true).await?;
        return positive(&value["inputTokenLimit"])
            .map(ContextLimit::Input);
    }

    // llama.cpp reports the allocated context per slot in /props, unlike
    // meta.n_ctx_train in its model catalog, which is the training context.
    if let Some(prefix) = path.strip_suffix("/v1") {
        let mut props = base.clone();
        props.set_path(&format!("{prefix}/props"));
        props
            .query_pairs_mut()
            .append_pair("model", &config.model);
        if let Some(value) =
            get(&client, props, &config.key, false).await
            && let Some(n) = positive(
                &value["default_generation_settings"]["n_ctx"],
            )
        {
            return Some(ContextLimit::Server(n));
        }
    }
    if let Some(limit) = cached {
        return Some(limit);
    }
    if !has_catalog {
        base.set_path(&format!("{path}/models"));
        if let Some(value) =
            get(&client, base.clone(), &config.key, false)
                .await
            && let Some(limit) =
                advertised(&value, &config.model)
        {
            return Some(limit);
        }
    }
    if base.host_str() == Some("api.onefast.ai") {
        return fetch_onefast_spec(&client, &config.model)
            .await;
    }
    None
}

fn strip_date_suffix(id: &str) -> Option<&str> {
    let (prefix, suffix) = id.rsplit_once('-')?;
    let is_date = matches!(suffix.len(), 4 | 8)
        && suffix.bytes().all(|b| b.is_ascii_digit());
    (is_date && !prefix.is_empty()).then_some(prefix)
}

fn parse_onefast_context(html: &str) -> Option<u64> {
    let marker = "Context window (model spec)</td>";
    let rest = &html[html.find(marker)? + marker.len()..];
    let td_start = rest.find("<td")?;
    let after_open = &rest[td_start..];
    let content_start = after_open.find('>')? + 1;
    let content_end =
        after_open[content_start..].find("</td>")?;
    let raw = after_open
        [content_start..content_start + content_end]
        .trim()
        .to_ascii_lowercase();
    let num_token = raw.split_whitespace().next()?;
    let (digits, mult) = if let Some(d) =
        num_token.strip_suffix('m')
    {
        (d, 1_000_000.0)
    } else if let Some(d) = num_token.strip_suffix('k') {
        (d, 1_000.0)
    } else {
        (num_token, 1.0)
    };
    let clean = digits.replace(',', "");
    let value: f64 = clean.parse().ok()?;
    let tokens = (value * mult).round() as u64;
    (tokens > 0).then_some(tokens)
}

async fn fetch_onefast_spec(
    client: &Client,
    model: &str,
) -> Option<ContextLimit> {
    let model = model.trim();
    if model.is_empty()
        || model.contains('/')
        || matches!(model, "." | "..")
    {
        return None;
    }
    let mut candidates = vec![model];
    if let Some(base) = strip_date_suffix(model) {
        candidates.push(base);
    }
    for slug in candidates {
        let mut url =
            Url::parse("https://onefast.ai").ok()?;
        url.path_segments_mut()
            .ok()?
            .extend(["models", slug]);
        let Ok(resp) = client.get(url).send().await else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(html) = resp.text().await else {
            continue;
        };
        if let Some(tokens) = parse_onefast_context(&html) {
            return Some(ContextLimit::Model(tokens));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn onefast_spec_context_is_parsed_and_date_suffix_stripped()
     {
        let html = "<tr><td>Context window (model spec)</td><td>1M tokens</td></tr>";
        assert_eq!(
            parse_onefast_context(html),
            Some(1_000_000)
        );
        let html_k = "<tr><td>Context window (model spec)</td><td class=\"v\">200K tokens</td></tr>";
        assert_eq!(
            parse_onefast_context(html_k),
            Some(200_000)
        );
        assert_eq!(
            strip_date_suffix("deepseek-v4.1-flash-1214"),
            Some("deepseek-v4.1-flash")
        );
        assert_eq!(
            strip_date_suffix("claude-sonnet-4-5-20250929"),
            Some("claude-sonnet-4-5")
        );
        assert_eq!(
            strip_date_suffix("deepseek-v4.1-flash"),
            None
        );
    }

    #[test]
    fn catalog_only_uses_the_selected_models_advertised_limit()
     {
        let value = json!({"data": [
            {"id":"a", "context_length":128000},
            {"id":"b", "inputTokenLimit":1000000},
            {"id":"c", "meta":{"n_ctx_train":64000}},
            {"id":"d", "context_window":0}
        ]});
        assert!(
            advertised(&value, "a")
                == Some(ContextLimit::Model(128000))
        );
        assert!(
            advertised(&value, "b")
                == Some(ContextLimit::Input(1000000))
        );
        assert!(advertised(&value, "c").is_none());
        assert!(advertised(&value, "d").is_none());
        assert!(advertised(&value, "missing").is_none());
    }
}
