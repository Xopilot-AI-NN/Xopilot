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
        .map(ContextLimit::Input)
        .or_else(|| {
            positive(&entry["context_length"])
                .or_else(|| {
                    positive(&entry["context_window"])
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
    if has_catalog {
        return None;
    }
    base.set_path(&format!("{path}/models"));
    advertised(
        &get(&client, base, &config.key, false).await?,
        &config.model,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
