// Описание: HTTP-клиент потокового API, повторы запросов и проверка соединения.
use super::config::{ApiConfig, endpoint, require_chat};
use super::messages::{
    ChatReply, EventDecoder, GeminiThoughts, InlineImage,
    Usage, configure_chat_reasoning, decode_event,
    reply_content,
};
use crate::services::{
    generation::{
        self,
        metrics::{
            self, ContextTokens, Metrics, OutputTokens,
            Rate,
        },
    },
    http_client,
};
use anyhow::{Context, Result, bail, ensure};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

pub(super) fn is_google_ai_studio(
    url: &reqwest::Url,
) -> bool {
    url.host_str()
        == Some("generativelanguage.googleapis.com")
        && matches!(
            url.path(),
            "/v1beta/openai/chat/completions"
                | "/v1/openai/chat/completions"
        )
}

// Only send routing hints to a known endpoint. A key never replaces history.
pub(super) fn prompt_cache_key(
    url: &reqwest::Url,
    body: &Value,
) -> Option<String> {
    use sha2::{Digest, Sha256};
    if url.origin().ascii_serialization()
        != "https://api.openai.com"
        || url.path() != "/v1/chat/completions"
    {
        return None;
    }
    let first = &body["messages"][0];
    if first["role"] != "system" {
        return None;
    }
    let mut digest = Sha256::new();
    digest.update(body["model"].as_str()?.as_bytes());
    digest.update([0]);
    digest.update(first["content"].as_str()?.as_bytes());
    use base64::{
        Engine, engine::general_purpose::URL_SAFE_NO_PAD,
    };
    let hash = URL_SAFE_NO_PAD.encode(digest.finalize());
    Some(format!("xopilot-{}", &hash[..32]))
}

pub(super) fn supports_usage_option(
    url: &reqwest::Url,
) -> bool {
    url.scheme() == "https"
        && (is_google_ai_studio(url)
            || matches!(
                (url.host_str(), url.path()),
                (
                    Some(
                        "api.openai.com" | "api.onefast.ai"
                    ),
                    "/v1/chat/completions"
                ) | (
                    Some("api.deepseek.com"),
                    "/v1/chat/completions"
                        | "/chat/completions"
                ) | (
                    Some("openrouter.ai"),
                    "/api/v1/chat/completions"
                )
            ))
}

pub(super) fn retry_delay(
    headers: &reqwest::header::HeaderMap,
    backoff: u64,
) -> Option<Duration> {
    let seconds =
        match headers.get(reqwest::header::RETRY_AFTER) {
            None => backoff,
            // Не повторяем раньше указанного времени. HTTP-дата не сокращает паузу до backoff.
            Some(value) => value
                .to_str()
                .ok()?
                .parse::<u64>()
                .ok()?
                .max(backoff),
        };
    (seconds <= 10).then(|| Duration::from_secs(seconds))
}

fn is_transient_connect_error(
    error: &reqwest::Error,
) -> bool {
    if !error.is_connect() {
        return false;
    }
    let mut source = std::error::Error::source(error);
    while let Some(current) = source {
        if let Some(io) =
            current.downcast_ref::<std::io::Error>()
            && matches!(
                io.kind(),
                std::io::ErrorKind::ConnectionRefused
                    | std::io::ErrorKind::HostUnreachable
                    | std::io::ErrorKind::NetworkUnreachable
            )
        {
            return false;
        }
        source = current.source();
    }
    true
}

pub(super) async fn send_request(
    client: &reqwest::Client,
    request: reqwest::Request,
    retry_google_503: bool,
    retry_429: bool,
    cancelled: &CancellationToken,
) -> Result<reqwest::Response> {
    let mut backoffs = [1, 2].into_iter();
    loop {
        let executed = tokio::select! {
            biased;
            _ = cancelled.cancelled() => bail!("Запрос отменён"),
            response = client.execute(request.try_clone().context("Не удалось подготовить запрос API")?) => response,
        };
        let response = match executed {
            Ok(response) => response,
            Err(error) => {
                if is_transient_connect_error(&error)
                    && let Some(seconds) = backoffs.next()
                {
                    tokio::select! {
                        biased;
                        _ = cancelled.cancelled() => bail!("Запрос отменён"),
                        _ = tokio::time::sleep(Duration::from_secs(seconds)) => continue,
                    }
                }
                bail!(
                    "Не удалось подключиться к API: {}",
                    connect_reason(error)
                );
            }
        };
        let should_retry = retry_429 && response.status()
            == reqwest::StatusCode::TOO_MANY_REQUESTS
            || (retry_google_503
                && response.status()
                    == reqwest::StatusCode::SERVICE_UNAVAILABLE);
        if !should_retry {
            return Ok(response);
        }
        let Some(delay) =
            backoffs.next().and_then(|backoff| {
                retry_delay(response.headers(), backoff)
            })
        else {
            return Ok(response);
        };
        // Повторяем HTTP 429 и явный HTTP 503, пока поток ответа ещё не начался.
        drop(response);
        tokio::select! {
            biased;
            _ = cancelled.cancelled() => bail!("Запрос отменён"),
            _ = tokio::time::sleep(delay) => {},
        }
    }
}

/// Принимает поток Chat Completions с отменой и сетевыми таймаутами.
pub async fn generate_reply(
    config: ApiConfig,
    messages: Vec<Value>,
    cancelled: CancellationToken,
    updates: tokio::sync::mpsc::UnboundedSender<String>,
) -> Result<String> {
    Ok(generate_chat_reply(
        config, messages, cancelled, updates, false, None,
    )
    .await?
    .text)
}

/// Диагностика подключения: URL, сервер, авторизация и совместимый список моделей.
/// Реальный чат не выполняется, поэтому проверка не расходует токены модели.
pub async fn check_connection(
    config: &ApiConfig,
) -> Result<Vec<String>> {
    if super::codex_auth::is_codex_url(&config.url) {
        let store = super::REQUEST_STORE
            .try_with(Clone::clone)
            .ok();
        if let Some(store) = store
            && let Ok(models) =
                super::codex_auth::fetch_models(&store)
                    .await
        {
            return Ok(models
                .into_iter()
                .map(|m| m.id)
                .collect());
        }
        return Ok(super::codex_auth::DEFAULT_MODELS
            .iter()
            .map(|(id, _)| (*id).to_owned())
            .collect());
    }
    let config = config.validate()?;
    match list_models(
        &config,
        reqwest::redirect::Policy::limited(2),
    )
    .await?
    {
        ModelCatalog::Models(models) => {
            ensure!(
                !models.is_empty(),
                "Сервер вернул пустой список моделей"
            );
            Ok(models
                .into_iter()
                .take(64)
                .map(|model| model.id)
                .collect())
        }
        ModelCatalog::Unsupported(reason) => {
            bail!("{reason}")
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CatalogEntry {
    pub id: String,
    pub name: String,
    pub input_token_limit: Option<u64>,
    pub context_length: Option<u64>,
}

pub(super) enum ModelCatalog {
    Models(Vec<CatalogEntry>),
    Unsupported(String),
}

pub(super) async fn list_models(
    config: &ApiConfig,
    redirects: reqwest::redirect::Policy,
) -> Result<ModelCatalog> {
    if super::codex_auth::is_codex_url(&config.url) {
        let store = super::REQUEST_STORE
            .try_with(Clone::clone)
            .ok();
        if let Some(store) = store
            && let Ok(models) =
                super::codex_auth::fetch_models(&store)
                    .await
        {
            return Ok(ModelCatalog::Models(
                models
                    .into_iter()
                    .map(|m| CatalogEntry {
                        id: m.id,
                        name: m.name,
                        input_token_limit: m
                            .input_token_limit,
                        context_length: m.input_token_limit,
                    })
                    .collect(),
            ));
        }
        return Ok(ModelCatalog::Models(
            super::codex_auth::DEFAULT_MODELS
                .iter()
                .map(|(id, name)| CatalogEntry {
                    id: (*id).to_owned(),
                    name: (*name).to_owned(),
                    input_token_limit: None,
                    context_length: None,
                })
                .collect(),
        ));
    }
    let client = http_client::builder()?
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .redirect(redirects)
        .build()?;
    let url = reqwest::Url::parse(&format!(
        "{}/models",
        config.url.trim_end_matches('/')
    ))?;
    let mut request = client.get(url);
    if !config.key.is_empty() {
        request = request.bearer_auth(&config.key);
    }
    let mut response =
        request.send().await.map_err(|error| {
            anyhow::anyhow!(connect_reason(error))
        })?;
    let status = response.status();
    match status {
        status if status.is_success() => {}
        reqwest::StatusCode::UNAUTHORIZED
        | reqwest::StatusCode::FORBIDDEN => bail!(
            "Ключ не принят (HTTP {}): проверьте API-ключ",
            status.as_u16()
        ),
        reqwest::StatusCode::NOT_FOUND
        | reqwest::StatusCode::METHOD_NOT_ALLOWED
        | reqwest::StatusCode::NOT_IMPLEMENTED => {
            return Ok(ModelCatalog::Unsupported(format!(
                "Каталог /models недоступен (HTTP {}): проверьте адрес — обычно он заканчивается на /v1",
                status.as_u16()
            )));
        }
        status => bail!(
            "Сервер ответил HTTP {}: сервис модели недоступен или перегружен",
            status.as_u16()
        ),
    }
    const LIMIT: usize = 8 * 1024 * 1024;
    ensure!(
        response.content_length().unwrap_or_default()
            <= LIMIT as u64,
        "Сервер вернул слишком большой ответ"
    );
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .context("Не удалось прочитать ответ сервера")?
    {
        ensure!(
            body.len() + chunk.len() <= LIMIT,
            "Сервер вернул слишком большой ответ"
        );
        body.extend_from_slice(&chunk);
    }
    parse_models(&body, status)
}

fn parse_models(
    body: &[u8],
    status: reqwest::StatusCode,
) -> Result<ModelCatalog> {
    #[derive(Deserialize)]
    struct Response {
        data: Option<Vec<Model>>,
    }
    #[derive(Deserialize)]
    struct Model {
        id: Option<String>,
        name: Option<String>,
        #[serde(rename = "displayName")]
        display_name: Option<String>,
        #[serde(rename = "inputTokenLimit")]
        input_token_limit: Option<u64>,
        max_input_tokens: Option<u64>,
        #[serde(alias = "contextLength")]
        context_length: Option<u64>,
        #[serde(alias = "contextWindow")]
        context_window: Option<u64>,
        max_context_length: Option<u64>,
        max_model_len: Option<u64>,
    }
    let response: Response = match serde_json::from_slice(
        body,
    ) {
        Ok(response) => response,
        Err(_) => {
            return Ok(ModelCatalog::Unsupported(format!(
                "Сервер ответил HTTP {}, но тело не является JSON-каталогом моделей",
                status.as_u16()
            )));
        }
    };
    let Some(models) = response.data else {
        return Ok(ModelCatalog::Unsupported(
            "В ответе нет списка моделей OpenAI /v1/models"
                .into(),
        ));
    };
    let mut seen = std::collections::HashSet::new();
    let models = models
        .into_iter()
        .filter_map(|model| {
            let id = model.id?.trim().to_owned();
            if id.is_empty()
                || id.len() > 512
                || id.chars().any(char::is_control)
                || !seen.insert(id.clone())
            {
                return None;
            }
            let name = model
                .name
                .or(model.display_name)
                .filter(|value| !value.trim().is_empty())
                .map(|value| {
                    value
                        .trim()
                        .chars()
                        .filter(|ch| !ch.is_control())
                        .take(200)
                        .collect()
                })
                .unwrap_or_default();
            let input_token_limit = model
                .input_token_limit
                .filter(|n| *n > 0)
                .or_else(|| {
                    model
                        .max_input_tokens
                        .filter(|n| *n > 0)
                });
            let context_length = model
                .context_length
                .filter(|n| *n > 0)
                .or_else(|| {
                    model.context_window.filter(|n| *n > 0)
                })
                .or_else(|| {
                    model
                        .max_context_length
                        .filter(|n| *n > 0)
                })
                .or_else(|| {
                    model.max_model_len.filter(|n| *n > 0)
                });
            Some(CatalogEntry {
                id,
                name,
                input_token_limit,
                context_length,
            })
        })
        .collect();
    Ok(ModelCatalog::Models(models))
}

/// Различает тайм-аут, отказ соединения, недоступный адрес и остальные сетевые ошибки.
fn connect_reason(error: reqwest::Error) -> String {
    if error.is_timeout() {
        return "Сервер не ответил за отведённое время. Проверьте адрес, порт и firewall".into();
    }
    if error.is_connect() {
        let mut source = std::error::Error::source(&error);
        while let Some(error) = source {
            if let Some(io) =
                error.downcast_ref::<std::io::Error>()
            {
                match io.kind() {
                    std::io::ErrorKind::ConnectionRefused => return "Соединение отклонено: сервер не запущен или указан неверный порт".into(),
                    std::io::ErrorKind::HostUnreachable | std::io::ErrorKind::NetworkUnreachable => return "Адрес недоступен с этого устройства".into(),
                    _ => {}
                }
            }
            source = error.source();
        }
        return "Не удалось установить соединение с сервером: проверьте адрес и порт".into();
    }
    format!("Сетевая ошибка: {}", error.without_url())
}

pub(crate) async fn generate_chat_reply(
    config: ApiConfig,
    messages: Vec<Value>,
    cancelled: CancellationToken,
    updates: tokio::sync::mpsc::UnboundedSender<String>,
    allow_inline: bool,
    metrics: Option<&metrics::Accumulator>,
) -> Result<ChatReply> {
    if super::codex_auth::is_codex_url(&config.url) {
        return super::responses::generate_codex_reply(
            &config.model,
            messages,
            cancelled,
            updates,
            metrics,
        )
        .await;
    }
    receive_chat_reply(
        config,
        messages,
        cancelled,
        updates,
        ReplyKind::Chat { allow_inline },
        metrics,
    )
    .await
}

pub(crate) async fn generate_follow_ups(
    config: ApiConfig,
    messages: Vec<Value>,
    cancelled: CancellationToken,
    metrics: Option<&metrics::Accumulator>,
) -> Result<String> {
    let (updates, _) =
        tokio::sync::mpsc::unbounded_channel();
    if super::codex_auth::is_codex_url(&config.url) {
        return Ok(super::responses::generate_codex_reply(
            &config.model,
            messages,
            cancelled,
            updates,
            metrics,
        )
        .await?
        .text);
    }
    Ok(receive_chat_reply(
        config,
        messages,
        cancelled,
        updates,
        ReplyKind::FollowUps,
        metrics,
    )
    .await?
    .text)
}

pub(super) enum ReplyKind {
    Chat { allow_inline: bool },
    FollowUps,
}

#[derive(PartialEq, Eq)]
enum BadRequest {
    Key,
    Context,
    Thinking,
    Other,
}

// Only inspect a short JSON error. Never expose the provider body or retry arbitrary 400s.
async fn classify_bad_request(
    response: &mut reqwest::Response,
    cancelled: &CancellationToken,
) -> Result<BadRequest> {
    let read = async {
        let mut body = Vec::new();
        while let Some(chunk) =
            response.chunk().await.ok()?
        {
            if body.len() + chunk.len() > 16384 {
                return None;
            }
            body.extend_from_slice(&chunk);
        }
        serde_json::from_slice::<Value>(&body).ok()
    };
    let value = tokio::select! {
        biased;
        _=cancelled.cancelled()=>bail!("Запрос отменён"),
        result=tokio::time::timeout(Duration::from_secs(2),read)=>result.ok().flatten(),
    };
    let Some(value) = value else {
        return Ok(BadRequest::Other);
    };
    Ok(bad_request_kind(&value))
}

fn bad_request_kind(value: &Value) -> BadRequest {
    let value = match value.as_array().map(Vec::as_slice) {
        Some([item]) => item,
        _ => value,
    };
    let err = value.get("error").unwrap_or(value);
    let invalid_key = |v: &Value| {
        matches!(
            v.as_str(),
            Some(
                "invalid_api_key"
                    | "API_KEY_INVALID"
                    | "API_KEY_EXPIRED"
                    | "API_KEY_SERVICE_BLOCKED"
            )
        )
    };
    let message = err["message"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if invalid_key(&err["code"])
        || invalid_key(&err["type"])
        || err["details"].as_array().is_some_and(|items| {
            items
                .iter()
                .any(|item| invalid_key(&item["reason"]))
        })
        || message.starts_with("api key expired.")
        || message.starts_with("api key not valid.")
        || message.starts_with("invalid api key")
    {
        BadRequest::Key
    } else if err["code"] == "context_length_exceeded"
        || message.contains("maximum context length")
        || message.contains(
            "exceeds the maximum number of tokens",
        )
    {
        BadRequest::Context
    } else if [
        "thinking_config",
        "thinkingconfig",
        "thinking budget",
        "thinking_budget",
        "thinking level",
        "thinking_level",
        "include_thoughts",
    ]
    .iter()
    .any(|field| message.contains(field))
    {
        BadRequest::Thinking
    } else {
        BadRequest::Other
    }
}

pub(super) async fn receive_chat_reply(
    config: ApiConfig,
    messages: Vec<Value>,
    cancelled: CancellationToken,
    updates: tokio::sync::mpsc::UnboundedSender<String>,
    kind: ReplyKind,
    metrics: Option<&metrics::Accumulator>,
) -> Result<ChatReply> {
    let config = config.validate()?;
    require_chat(&config)?;
    let follow_ups = matches!(kind, ReplyKind::FollowUps);
    let client = http_client::builder()?
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(if follow_ups {
            30
        } else {
            600
        }))
        // Ключ API нельзя пересылать на адрес из редиректа.
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let url = reqwest::Url::parse(&endpoint(&config))?;
    let mut body =
        json!({"model": config.model, "stream": true});
    body["messages"] = Value::Array(messages);
    if metrics.is_some() && supports_usage_option(&url) {
        body["stream_options"] =
            json!({"include_usage": true});
    }
    if let Some(key) = prompt_cache_key(&url, &body) {
        body["prompt_cache_key"] = Value::String(key);
    }
    let gemini = if follow_ups {
        if let Some(control)=super::reasoning::Control::for_chat(&url,&config.model)
            && let Some(level)=control.levels().iter().find(|level| matches!(level,super::reasoning::Effort::Off|super::reasoning::Effort::Low|super::reasoning::Effort::Minimal)) {
            control.apply(&mut body,*level);
        }
        None
    } else if generation::ReasoningSummary::enabled() {
        configure_chat_reasoning(
            &url,
            &mut body,
            generation::ReasoningSummary::effort(),
        )
    } else {
        None
    };
    let measured = metrics.map(|accumulator| {
        let messages = body["messages"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        let tools = body["tools"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        (
            accumulator,
            metrics::estimate_input(messages, tools),
        )
    });
    let live = measured.map(|(accumulator, input)| {
        accumulator.begin(input)
    });
    let audio_input =
        body["messages"].as_array().is_some_and(|items| {
            items
                .iter()
                .filter_map(|item| {
                    item["content"].as_array()
                })
                .flatten()
                .any(|part| part["type"] == "input_audio")
        });
    let request = client.post(url).json(&body).build()?;
    drop(body);
    let google = is_google_ai_studio(request.url());
    let started = Instant::now();
    let (mut rotation, mut key) = if !config.key.is_empty()
        && let Ok(store) =
            super::REQUEST_STORE.try_with(Clone::clone)
    {
        crate::services::runtime::blocking(move || {
            super::registry::Rotation::begin(store, &config)
        })
        .await?
    } else {
        (None, config.key)
    };
    let mut attempts = 0;
    let response = loop {
        let mut next = request
            .try_clone()
            .context("Не удалось подготовить запрос API")?;
        if !key.is_empty() {
            let mut auth =
                reqwest::header::HeaderValue::from_str(
                    &format!("Bearer {key}"),
                )
                .context("Недопустимый формат API-ключа")?;
            auth.set_sensitive(true);
            next.headers_mut().insert(
                reqwest::header::AUTHORIZATION,
                auth,
            );
        }
        attempts += 1;
        let mut response = send_request(
            &client,
            next,
            google && !follow_ups,
            rotation.is_none(),
            &cancelled,
        )
        .await?;
        let status = response.status().as_u16();
        if response.status().is_success() {
            break response;
        }
        let pause = match status {
            400 => match classify_bad_request(
                &mut response,
                &cancelled,
            )
            .await?
            {
                BadRequest::Key => 300,
                BadRequest::Context => bail!(
                    "API вернул HTTP 400. Превышен размер контекста модели. Сократите историю или вложения."
                ),
                BadRequest::Thinking => bail!(
                    "API вернул HTTP 400. Модель отклонила параметры размышления. Выберите автоматический уровень или другую модель."
                ),
                BadRequest::Other => break response,
            },
            401 => 300,
            // Permission may be specific to this model, so do not block other models.
            403 => 0,
            429 => response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| {
                    value
                        .to_str()
                        .ok()?
                        .trim()
                        .parse::<u64>()
                        .ok()
                })
                .unwrap_or(60)
                .clamp(1, 86400),
            _ => break response,
        };
        ensure!(
            !cancelled.is_cancelled(),
            "Запрос отменён"
        );
        let Some(pool) = rotation else {
            if status == 400 {
                bail!(
                    "API вернул HTTP 400. Провайдер отклонил API-ключ. Проверьте ключ в настройках подключения."
                )
            }
            break response;
        };
        drop(response);
        let (pool, next_key) = pool.advance(pause).await?;
        let Some(next_key) = next_key else {
            bail!(
                "API вернул HTTP {status}. Проверено ключей: {attempts}. Нет других доступных ключей. Проверьте лимиты и права доступа к модели."
            );
        };
        rotation = Some(pool);
        key = next_key;
    };
    let status = response.status();
    if audio_input
        && matches!(status.as_u16(), 400 | 415 | 422)
    {
        bail!(
            "API вернул HTTP {}. Проверьте, принимает ли модель аудио (input_audio, WAV). Модель для звонков и диктовки можно сменить в «Персонализация» → «Модель Live».",
            status.as_u16()
        );
    }
    if matches!(status.as_u16(), 401 | 403) {
        bail!(
            "API вернул HTTP {}. Проверьте ключ и права доступа к модели.",
            status.as_u16()
        );
    }
    if google
        && status
            == reqwest::StatusCode::SERVICE_UNAVAILABLE
    {
        bail!(
            "Google AI Studio вернул HTTP 503: сервис или выбранная модель временно недоступны. Попробуйте позже или выберите другую модель в настройках API."
        );
    }
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        bail!(
            "API вернул HTTP 429: превышен лимит запросов или токенов провайдера. Подождите несколько секунд или выберите другую модель."
        );
    }
    ensure!(
        status.is_success(),
        "API вернул HTTP {}. Проверьте модель, адрес и доступ к провайдеру.",
        status.as_u16()
    );
    let mut usage = Usage {
        live,
        ..Default::default()
    };
    let ChatReply {
        text: answer,
        image,
    } = read_chat_response(
        response,
        &cancelled,
        updates,
        matches!(
            kind,
            ReplyKind::Chat { allow_inline: true }
        ),
        &mut usage,
        gemini,
    )
    .await?;
    if let Some(pool) = rotation
        && !cancelled.is_cancelled()
        && pool.accept().await.is_err()
    {
        tracing::warn!(
            "Не удалось сохранить активный ключ после успешного ответа API"
        );
    }
    if let Some((accumulator, estimate)) = measured {
        let context = usage.prompt.map_or(
            ContextTokens::EstimatedText(estimate),
            ContextTokens::Input,
        );
        let rate = usage
            .tokens_per_second
            .map(Rate::Provider)
            .or_else(|| {
                Rate::observed(
                    usage.completion,
                    &answer,
                    started.elapsed(),
                )
            });
        let output = usage
            .completion
            .map(|tokens| OutputTokens {
                tokens,
                exact: true,
            })
            .or_else(|| {
                let tokens =
                    metrics::estimate_text(&answer);
                (tokens > 0).then_some(OutputTokens {
                    tokens,
                    exact: false,
                })
            });
        accumulator.record(Metrics {
            context,
            limit: usage.context_length,
            rate,
            output,
            elapsed: Some(started.elapsed()),
            input_rate: usage.prompt_per_second,
            cached_input: usage.cached_prompt,
        });
    }
    Ok(ChatReply {
        text: answer,
        image,
    })
}

pub(super) async fn read_chat_response(
    response: reqwest::Response,
    cancelled: &CancellationToken,
    updates: tokio::sync::mpsc::UnboundedSender<String>,
    allow_inline: bool,
    usage: &mut Usage,
    mut gemini: Option<GeminiThoughts>,
) -> Result<ChatReply> {
    let is_json = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        .is_some_and(|s| s.contains("application/json"));
    let mut stream = response.bytes_stream();
    let mut decoder = EventDecoder::default();
    let mut answer = String::new();
    let mut json_body = Vec::new();
    let mut inline = InlineImage {
        allow: allow_inline,
        encoded: None,
    };
    let tail = 'stream: loop {
        let chunk = tokio::select! {
            _ = cancelled.cancelled() => bail!("Запрос отменён"),
            result = tokio::time::timeout(Duration::from_secs(300), stream.next()) => result.context("API не ответил за 300 секунд")?,
        };
        let Some(chunk) = chunk else {
            break decoder.finish()?;
        };
        let chunk =
            chunk.context("Соединение с API прервано")?;
        if is_json {
            ensure!(
                json_body.len() + chunk.len()
                    <= 8 * 1024 * 1024,
                "Ответ API превышает 8 МиБ"
            );
            json_body.extend_from_slice(&chunk);
            continue;
        }
        for line in decoder.push(&chunk)? {
            let (text, done) = decode_event(
                &line,
                usage,
                &mut inline,
                &mut gemini,
            )?;
            if let Some(text) = text {
                if let Some(stream) = &usage.live {
                    stream.push(&text);
                }
                answer.push_str(&text);
                let _ = updates.send(text);
            }
            ensure!(
                answer.len() <= 8 * 1024 * 1024,
                "Ответ API превышает 8 МиБ"
            );
            if done {
                break 'stream Vec::new();
            }
        }
    };
    if is_json {
        let value: Value =
            serde_json::from_slice(&json_body)?;
        super::messages::check_provider_error(&value)?;
        usage.update(&value);
        let message = &value["choices"][0]["message"];
        inline.capture(message)?;
        answer = reply_content(message, &mut gemini)
            .unwrap_or_default()
            .into();
        let _ = updates.send(answer.clone());
    } else {
        // После [DONE] не разбираем данные, уже буферизованные за маркером.
        for line in tail {
            if let (Some(text), _) = decode_event(
                &line,
                usage,
                &mut inline,
                &mut gemini,
            )? {
                if let Some(stream) = &usage.live {
                    stream.push(&text);
                }
                answer.push_str(&text);
                let _ = updates.send(text);
            }
        }
        ensure!(
            usage.finished,
            "Поток API завершился до конца ответа"
        );
    }
    let image = inline.finish(cancelled).await?;
    ensure!(
        !answer.trim().is_empty() || image.is_some(),
        "Модель вернула пустой ответ"
    );
    Ok(ChatReply {
        text: answer,
        image,
    })
}
