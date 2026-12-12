// Файл: App/services/chat/api_chat.rs
// Описание: Потоковый совместимый API; поддерживает также локальный llama-server/Ollama.
use super::{
    attachments::build_attachment_message_parts,
    db::{Store, read_json},
    generation::metrics::{
        self, ContextTokens, Metrics, Rate,
    },
};
use advanced_xopilot::db::{Database, StoredMessage};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, prelude::BASE64_STANDARD};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

#[path = "generated_images.rs"]
pub(crate) mod generated_images;
#[path = "image_generation.rs"]
pub(crate) mod image_generation;

pub const KEY: &str = "api_config_v1";
const SAVED_MODELS_KEY: &str = "api_saved_models_v1";
const PROVIDER_KEY: &str = "chat_provider";

#[derive(Clone, Debug, PartialEq)]
pub struct SavedApiModel {
    pub id: String,
    pub url: String,
    pub model: String,
    pub selected: bool,
}

#[derive(Serialize, Deserialize)]
struct ApiPreset {
    id: String,
    config: ApiConfig,
}

#[derive(Default, Serialize, Deserialize)]
struct ApiPresets {
    current: Option<String>,
    models: Vec<ApiPreset>,
}

impl ApiPresets {
    fn save(&mut self, config: ApiConfig) {
        if let Some(preset) =
            self.models.iter_mut().find(|preset| {
                preset.config.url == config.url
                    && preset.config.model == config.model
            })
        {
            preset.config = config;
            self.current = Some(preset.id.clone());
        } else {
            let id = uuid::Uuid::new_v4().to_string();
            self.current = Some(id.clone());
            self.models.push(ApiPreset { id, config });
        }
    }

    fn is_current(&self, id: &str) -> bool {
        self.current.as_deref() == Some(id)
    }
}

struct PresetSettings {
    presets: ApiPresets,
    stored: Option<String>,
    legacy: Option<String>,
    provider: Option<String>,
}

impl PresetSettings {
    fn load(db: &Database) -> Result<Self> {
        let stored = db.get_setting(SAVED_MODELS_KEY)?;
        let legacy = db.get_setting(KEY)?;
        let presets = match &stored {
            Some(raw) => decode_presets(raw)?,
            None => {
                let mut presets = ApiPresets::default();
                if let Some(raw) = &legacy {
                    let config: ApiConfig = serde_json::from_str(raw)
                        .with_context(|| format!("Повреждена настройка {KEY}"))?;
                    if let Ok(config) = config.validate() {
                        presets.save(config);
                    }
                }
                presets
            }
        };
        Ok(Self {
            presets,
            stored,
            legacy,
            provider: db.get_setting(PROVIDER_KEY)?,
        })
    }

    fn persist(
        self,
        db: &Database,
        select_api: bool,
    ) -> Result<()> {
        let mut updates = vec![(
            SAVED_MODELS_KEY.into(),
            serde_json::to_string(&self.presets)?,
        )];
        if self
            .legacy
            .as_deref()
            .is_some_and(|raw| raw != "{}")
        {
            updates.push((KEY.into(), "{}".into()));
        }
        if select_api {
            updates
                .push((PROVIDER_KEY.into(), "api".into()));
        }
        ensure!(
            db.apply_sync_settings(
                &[
                    (SAVED_MODELS_KEY.into(), self.stored),
                    (KEY.into(), self.legacy),
                    (PROVIDER_KEY.into(), self.provider),
                ],
                &updates,
            )?,
            "Настройки API изменились. Повторите операцию"
        );
        Ok(())
    }
}

fn decode_presets(raw: &str) -> Result<ApiPresets> {
    serde_json::from_str(raw).with_context(|| {
        format!("Повреждена настройка {SAVED_MODELS_KEY}")
    })
}

#[derive(
    Clone, Debug, Default, PartialEq, Serialize, Deserialize,
)]
#[serde(default)]
pub struct ApiConfig {
    pub url: String,
    pub model: String,
    pub key: String,
}

impl ApiConfig {
    /// Проверяет обязательные параметры до сохранения или сетевого обращения.
    pub fn validate(&self) -> Result<Self> {
        let url = reqwest::Url::parse(self.url.trim())
            .context(
                "Введите URL API: https://example.com/v1",
            )?;
        ensure!(
            url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "URL не должен содержать пароль или параметры"
        );
        let local = matches!(
            url.host_str(),
            Some(
                "localhost" | "127.0.0.1" | "[::1]" | "::1"
            )
        );
        ensure!(
            url.scheme() == "https"
                || (url.scheme() == "http" && local),
            "Удалённому API нужен HTTPS; HTTP разрешён для localhost"
        );
        ensure!(
            url.host_str().is_some()
                && !self.model.trim().is_empty(),
            "Введите адрес и идентификатор модели"
        );
        Ok(Self {
            url: url.as_str().trim_end_matches('/').into(),
            model: self.model.trim().into(),
            key: self.key.trim().into(),
        })
    }
}

/// Читает выбранные параметры API из защищённой базы.
pub fn configuration(store: &Store) -> Result<ApiConfig> {
    store.with(configuration_in)
}

fn configuration_in(db: &Database) -> Result<ApiConfig> {
    let Some(raw) = db.get_setting(SAVED_MODELS_KEY)?
    else {
        return read_json(db, KEY);
    };
    let presets = decode_presets(&raw)?;
    Ok(presets
        .models
        .iter()
        .find(|preset| presets.is_current(&preset.id))
        .map(|preset| preset.config.clone())
        .unwrap_or_default())
}

/// Проверяет явный выбор API, не переключая локальный чат по наличию ключа.
pub fn is_api_selected(store: &Store) -> Result<bool> {
    store.with(|db| {
        Ok(db.get_setting(PROVIDER_KEY)?.as_deref()
            == Some("api"))
    })
}

/// Сам факт сохранённого ключа не разрешает переключать прежний локальный чат на сеть.
pub fn selected_configuration(
    store: &Store,
) -> Result<ApiConfig> {
    store.with(|db| {
        ensure!(
            db.get_setting(PROVIDER_KEY)?.as_deref() == Some("api"),
            "API не выбран. Выберите локальную модель или сохраните подключение API"
        );
        configuration_in(db)?.validate()
    })
}

/// Проверяет адрес и сохраняет провайдера, модель и ключ API.
pub fn save_configuration(
    store: &Store,
    config: &ApiConfig,
) -> Result<()> {
    let config = config.validate()?;
    store.with(|db| {
        let mut settings = PresetSettings::load(db)?;
        settings.presets.save(config);
        settings.persist(db, true)
    })
}

pub fn saved_models(
    store: &Store,
) -> Result<Vec<SavedApiModel>> {
    store.with(|db| {
        let settings = PresetSettings::load(db)?;
        let api_selected =
            settings.provider.as_deref() == Some("api");
        let models = settings
            .presets
            .models
            .iter()
            .map(|preset| SavedApiModel {
                id: preset.id.clone(),
                url: preset.config.url.clone(),
                model: preset.config.model.clone(),
                selected: api_selected
                    && settings
                        .presets
                        .is_current(&preset.id),
            })
            .collect::<Vec<_>>();
        // Наличие реестра завершает миграцию даже после удаления последней модели.
        if settings.stored.is_none() && !models.is_empty() {
            settings.persist(db, false)?;
        }
        Ok(models)
    })
}

pub fn select_saved_model(
    store: &Store,
    id: &str,
) -> Result<String> {
    store.with(|db| {
        let mut settings = PresetSettings::load(db)?;
        let preset = settings
            .presets
            .models
            .iter()
            .find(|preset| preset.id == id)
            .context("Сохранённая модель API не найдена")?;
        let model = preset.config.validate()?.model;
        settings.presets.current = Some(preset.id.clone());
        settings.persist(db, true)?;
        Ok(model)
    })
}

/// Изменяет подключение на месте, сохраняя его ID и выбор активной модели.
pub fn update_saved_model(
    store: &Store,
    id: &str,
    config: &ApiConfig,
) -> Result<Option<String>> {
    let mut config = config.validate()?;
    store.with(|db| {
        let mut settings = PresetSettings::load(db)?;
        ensure!(
            !settings.presets.models.iter().any(|preset| {
                preset.id != id && preset.config.url == config.url && preset.config.model == config.model
            }),
            "Модель с таким адресом и идентификатором уже добавлена"
        );
        let selected = settings.provider.as_deref() == Some("api")
            && settings.presets.is_current(id);
        let preset = settings.presets.models.iter_mut()
            .find(|preset| preset.id == id)
            .context("Сохранённая модель API не найдена")?;
        if config.key.is_empty() {
            // Старый ключ нельзя автоматически передавать на изменённый адрес.
            ensure!(
                preset.config.url == config.url || preset.config.key.is_empty(),
                "Введите ключ для нового адреса API"
            );
            config.key = preset.config.key.clone();
        }
        let model = config.model.clone();
        preset.config = config;
        settings.persist(db, false)?;
        Ok(selected.then_some(model))
    })
}

pub fn remove_saved_model(
    store: &Store,
    id: &str,
) -> Result<()> {
    store.with(|db| {
        let mut settings = PresetSettings::load(db)?;
        let index = settings
            .presets
            .models
            .iter()
            .position(|preset| preset.id == id)
            .context("Сохранённая модель API не найдена")?;
        if settings.presets.is_current(id) {
            ensure!(
                settings.provider.as_deref() != Some("api"),
                "Сначала выберите другую модель"
            );
            settings.presets.current = None;
        }
        settings.presets.models.remove(index);
        settings.persist(db, false)
    })
}

/// Определяет адрес сервиса для текущего запроса.
pub fn endpoint(config: &ApiConfig) -> String {
    format!(
        "{}/chat/completions",
        config.url.trim_end_matches('/')
    )
}

pub(crate) fn require_chat(
    config: &ApiConfig,
) -> Result<()> {
    ensure!(
        !image_generation::is_image_model(&config.model),
        "GPT Image не поддерживает текстовый чат. Используйте «Создать изображение» с поддерживаемым адресом OpenAI или явно выберите модель чата"
    );
    Ok(())
}

/// Пользовательские вложения входят в контекст; сгенерированные файлы остаются только в истории.
pub fn build_messages(
    history: &[StoredMessage],
    instructions: &str,
) -> Vec<Value> {
    let mut messages = vec![
        json!({"role": "system", "content": format!(
        "Ты Xopilot, полезный ИИ-помощник. Отвечай на языке пользователя. Выводи примеры кода в отдельных блоках Markdown с языком, например rhai или rust. Не утверждай, что выполнил действие, если у тебя нет результата инструмента. Видеовложения представлены выбранными кадрами с временными отметками: используй указанное число кадров, учитывай их порядок и не делай выводов о пропущенных промежутках. Если переданы и звук, и изображения, анализируй оба вида данных. Не выдумывай речь, которую не слышишь.\n{instructions}")}),
    ];
    for message in history {
        let role = if message.role == "ai"
            || message.role == "assistant"
        {
            "assistant"
        } else {
            "user"
        };
        let has_generated =
            message.attachments.iter().any(|(_, path)| {
                generated_images::is_generated(path)
            });
        let parts = if has_generated {
            let inputs = message
                .attachments
                .iter()
                .filter(|(_, path)| {
                    !generated_images::is_generated(path)
                })
                .cloned()
                .collect::<Vec<_>>();
            build_attachment_message_parts(&inputs)
        } else {
            build_attachment_message_parts(
                &message.attachments,
            )
        };
        let mut text = message.content.clone();
        if role == "assistant"
            && has_generated
            && text.trim().is_empty()
        {
            text = "[Изображение сохранено в истории, не передано модели]".into();
        }
        if let Some(quote) = &message.quote {
            text.push_str(&format!("\nЦитата:\n{quote}"));
        }
        if let Some(original) =
            message.reply_original(history)
        {
            text.push_str(&format!(
                "\nОтвет на сообщение:\n{}",
                original.content
            ));
        } else if let Some(reply) = &message.reply_to {
            if message.reply_to_id().is_none() {
                text.push_str(&format!(
                    "\nОтвет на:\n{reply}"
                ));
            }
        }
        for note in parts.text_notes {
            text.push('\n');
            text.push_str(&note);
        }
        let mut content =
            vec![json!({"type":"text", "text":text})];
        for image in parts.images {
            content.push(json!({"type":"image_url", "image_url":{"url":format!("data:image/jpeg;base64,{}", BASE64_STANDARD.encode(image))}}));
        }
        for audio in parts.audio {
            content.push(json!({"type":"input_audio","input_audio":{"data":BASE64_STANDARD.encode(audio),"format":"wav"}}));
        }
        messages.push(json!({"role": role, "content": if content.len() == 1 { content[0]["text"].clone() } else { json!(content) }}));
    }
    messages
}

#[derive(Default)]
pub struct EventDecoder {
    buffer: Vec<u8>,
}

impl EventDecoder {
    /// SSE может разбить UTF-8, JSON и CRLF между любыми сетевыми чанками.
    pub fn push(
        &mut self,
        chunk: &[u8],
    ) -> Result<Vec<String>> {
        self.buffer.extend_from_slice(chunk);
        ensure!(
            self.buffer.len() <= 4 * 1024 * 1024,
            "Слишком большое событие API"
        );
        let mut lines = Vec::new();
        while let Some(end) =
            self.buffer.iter().position(|b| *b == b'\n')
        {
            let mut line: Vec<u8> =
                self.buffer.drain(..=end).collect();
            while line
                .last()
                .is_some_and(|b| *b == b'\n' || *b == b'\r')
            {
                line.pop();
            }
            lines
                .push(String::from_utf8(line).context(
                    "API вернул неверный UTF-8",
                )?);
        }
        Ok(lines)
    }

    /// Завершает разбор оставшейся SSE-строки после конца сетевого потока.
    pub fn finish(&mut self) -> Result<Vec<String>> {
        if self.buffer.is_empty() {
            return Ok(vec![]);
        }
        self.push(b"\n")
    }
}

#[derive(Default)]
struct Usage {
    finished: bool,
    prompt: Option<u64>,
    completion: Option<u64>,
    context_length: Option<u64>,
    tokens_per_second: Option<f64>,
}

impl Usage {
    fn update(&mut self, value: &Value) {
        self.finished |=
            value["choices"][0]["finish_reason"]
                .as_str()
                .is_some_and(|reason| !reason.is_empty());
        let usage = &value["usage"];
        self.prompt =
            usage["prompt_tokens"].as_u64().or(self.prompt);
        self.completion = usage["completion_tokens"]
            .as_u64()
            .or(self.completion);
        // Some compatible servers expose the window explicitly; usage.total_tokens is not a limit.
        self.context_length = value["context_length"]
            .as_u64()
            .filter(|limit| *limit > 0)
            .or(self.context_length);
        // llama-server can report decoding speed independently of the HTTP stream cadence.
        self.tokens_per_second =
            value["timings"]["predicted_per_second"]
                .as_f64()
                .filter(|rate| {
                    rate.is_finite() && *rate > 0.0
                })
                .or(self.tokens_per_second);
    }
}

fn has_image_parts(message: &Value) -> bool {
    message["content"].as_array().is_some_and(|parts| {
        parts.iter().any(|part| {
            matches!(
                part["type"].as_str(),
                Some(
                    "image" | "image_url" | "output_image"
                )
            )
        })
    })
}

fn reject_chat_images(message: &Value) -> Result<()> {
    let images = &message["images"];
    ensure!(
        images.is_null()
            || images.as_array().is_some_and(Vec::is_empty),
        "Изображения в этом режиме Chat Completions не поддерживаются"
    );
    ensure!(
        !has_image_parts(message),
        "Картинные части content в Chat Completions не поддерживаются"
    );
    Ok(())
}

const MAX_INLINE_PNG_BYTES: usize = 2 * 1024 * 1024;

#[derive(Default)]
struct InlineImage {
    allow: bool,
    encoded: Option<String>,
}

impl InlineImage {
    fn capture(&mut self, message: &Value) -> Result<()> {
        if !self.allow {
            return reject_chat_images(message);
        }
        ensure!(
            !has_image_parts(message),
            "Картинные части content в Chat Completions не поддерживаются"
        );
        let images = &message["images"];
        if images.is_null() {
            return Ok(());
        }
        let images = images.as_array().context(
            "Ожидался массив images в Chat Completions",
        )?;
        if images.is_empty() {
            return Ok(());
        }
        ensure!(
            images.len() == 1 && self.encoded.is_none(),
            "Chat Completions поддерживает один целый PNG на ответ"
        );
        let image = &images[0];
        ensure!(
            image["type"] == "image_url",
            "Ожидалось изображение типа image_url в images"
        );
        let encoded = image["image_url"]["url"].as_str()
            .and_then(|url| url.strip_prefix("data:image/png;base64,"))
            .context("Chat Completions принимает только встроенный PNG data:image/png;base64; ссылки не загружаются")?;
        image_generation::check_base64_size(
            encoded,
            MAX_INLINE_PNG_BYTES,
        )?;
        self.encoded = Some(encoded.into());
        Ok(())
    }

    async fn finish(
        self,
        cancelled: &CancellationToken,
    ) -> Result<Option<image_generation::GeneratedPng>>
    {
        let Some(encoded) = self.encoded else {
            return Ok(None);
        };
        let task = tokio::task::spawn_blocking(move || {
            image_generation::normalize_base64_png(
                &encoded,
                MAX_INLINE_PNG_BYTES,
            )
        });
        tokio::select! {
            biased;
            _ = cancelled.cancelled() => bail!("Запрос отменён"),
            result = task => Ok(Some(result??)),
        }
    }
}

pub(crate) struct ChatReply {
    pub text: String,
    pub image: Option<image_generation::GeneratedPng>,
}

impl From<String> for ChatReply {
    fn from(text: String) -> Self {
        Self { text, image: None }
    }
}

#[cfg(test)]
fn decode_line(
    line: &str,
    usage: &mut Usage,
) -> Result<(Option<String>, bool)> {
    decode_event(line, usage, &mut InlineImage::default())
}

/// Разбирает SSE-событие, отличая текст, завершение и ошибку провайдера.
fn decode_event(
    line: &str,
    usage: &mut Usage,
    inline: &mut InlineImage,
) -> Result<(Option<String>, bool)> {
    let Some(data) = line.strip_prefix("data:") else {
        return Ok((None, false));
    };
    let data = data.trim();
    if data == "[DONE]" {
        usage.finished = true;
        return Ok((None, true));
    }
    if data.is_empty() {
        return Ok((None, false));
    }
    let value: Value = serde_json::from_str(data)
        .context("API вернул неверное событие")?;
    if let Some(error) = value.get("error") {
        bail!(
            "Ошибка API: {}",
            error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("запрос отклонён")
        );
    }
    usage.update(&value);
    let delta = &value["choices"][0]["delta"];
    inline.capture(delta)?;
    report_reasoning(delta);
    Ok((
        delta["content"].as_str().map(str::to_owned),
        false,
    ))
}

fn report_reasoning(message: &Value) {
    // llama.cpp, DeepSeek и совместимые прокси могут называть одно поле по-разному.
    if let Some(text) = message["reasoning_content"]
        .as_str()
        .filter(|text| !text.is_empty())
        .or_else(|| message["reasoning"].as_str())
    {
        super::generation::Reasoning::report(text);
    } else if let Some(details) =
        message["reasoning_details"].as_array()
    {
        for detail in details {
            let text = match detail["type"].as_str() {
                Some("reasoning.text") => {
                    detail["text"].as_str()
                }
                Some("reasoning.summary") => {
                    detail["summary"].as_str()
                }
                _ => None,
            };
            if let Some(text) = text {
                super::generation::Reasoning::report(text);
            }
        }
    }
}

fn is_google_ai_studio(url: &reqwest::Url) -> bool {
    url.host_str()
        == Some("generativelanguage.googleapis.com")
        && matches!(
            url.path(),
            "/v1beta/openai/chat/completions"
                | "/v1/openai/chat/completions"
        )
}

fn supports_usage_option(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        && (is_google_ai_studio(url)
            || matches!(
                (url.host_str(), url.path()),
                (
                    Some("api.openai.com"),
                    "/v1/chat/completions"
                ) | (
                    Some("openrouter.ai"),
                    "/api/v1/chat/completions"
                )
            ))
}

fn retry_delay(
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

async fn send_request(
    client: &reqwest::Client,
    request: reqwest::Request,
    retry_google_503: bool,
    cancelled: &CancellationToken,
) -> Result<reqwest::Response> {
    let mut backoffs = [1, 2].into_iter();
    loop {
        let response = tokio::select! {
            biased;
            _ = cancelled.cancelled() => bail!("Запрос отменён"),
            response = client.execute(request.try_clone().context("Не удалось подготовить запрос API")?) =>
                response.context("Не удалось подключиться к API")?,
        };
        if !retry_google_503
            || response.status()
                != reqwest::StatusCode::SERVICE_UNAVAILABLE
        {
            return Ok(response);
        }
        let Some(delay) =
            backoffs.next().and_then(|backoff| {
                retry_delay(response.headers(), backoff)
            })
        else {
            return Ok(response);
        };
        // Повторяем только явный HTTP 503, пока поток ответа ещё не начался.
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
        config, messages, cancelled, updates, false,
    )
    .await?
    .text)
}

pub(crate) async fn generate_chat_reply(
    config: ApiConfig,
    messages: Vec<Value>,
    cancelled: CancellationToken,
    updates: tokio::sync::mpsc::UnboundedSender<String>,
    allow_inline: bool,
) -> Result<ChatReply> {
    let config = config.validate()?;
    require_chat(&config)?;
    let client = super::http_client::builder()?
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(600))
        // Ключ API нельзя пересылать на адрес из редиректа.
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let estimate = metrics::enabled()
        .then(|| metrics::estimate_input(&messages));
    let url = reqwest::Url::parse(&endpoint(&config))?;
    let mut body =
        json!({"model": config.model, "stream": true});
    body["messages"] = Value::Array(messages);
    if estimate.is_some() && supports_usage_option(&url) {
        body["stream_options"] =
            json!({"include_usage": true});
    }
    let mut request = client.post(url).json(&body);
    drop(body);
    if !config.key.is_empty() {
        request = request.bearer_auth(&config.key);
    }
    let request = request.build()?;
    let google = is_google_ai_studio(request.url());
    let started = Instant::now();
    let response =
        send_request(&client, request, google, &cancelled)
            .await?;
    let status = response.status();
    if google
        && status
            == reqwest::StatusCode::SERVICE_UNAVAILABLE
    {
        bail!(
            "Google AI Studio вернул HTTP 503: сервис или выбранная модель временно недоступны. Попробуйте позже или выберите другую модель в настройках API."
        );
    }
    ensure!(
        status.is_success(),
        "API вернул HTTP {}. Проверьте модель, адрес и доступ к провайдеру.",
        status.as_u16()
    );
    let is_json = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        .is_some_and(|s| s.contains("application/json"));
    let mut stream = response.bytes_stream();
    let mut decoder = EventDecoder::default();
    let mut answer = String::new();
    let mut json_body = Vec::new();
    let mut usage = Usage::default();
    let mut inline = InlineImage {
        allow: allow_inline,
        encoded: None,
    };
    let tail = 'stream: loop {
        let chunk = tokio::select! {
            _ = cancelled.cancelled() => bail!("Запрос отменён"),
            result = tokio::time::timeout(Duration::from_secs(120), stream.next()) => result.context("API не ответил за 120 секунд")?,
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
                &mut usage,
                &mut inline,
            )?;
            if let Some(text) = text {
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
        usage.update(&value);
        let message = &value["choices"][0]["message"];
        inline.capture(message)?;
        report_reasoning(message);
        answer = message["content"]
            .as_str()
            .unwrap_or_default()
            .into();
        let _ = updates.send(answer.clone());
    } else {
        // После [DONE] не разбираем данные, уже буферизованные за маркером.
        for line in tail {
            if let (Some(text), _) = decode_event(
                &line,
                &mut usage,
                &mut inline,
            )? {
                answer.push_str(&text);
                let _ = updates.send(text);
            }
        }
        ensure!(
            usage.finished,
            "Поток API завершился до конца ответа"
        );
    }
    let image = inline.finish(&cancelled).await?;
    ensure!(
        !answer.trim().is_empty() || image.is_some(),
        "Модель вернула пустой ответ"
    );
    if let Some(estimate) = estimate {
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
        metrics::record(Metrics {
            context,
            limit: usage.context_length,
            rate,
        });
    }
    Ok(ChatReply {
        text: answer,
        image,
    })
}

#[cfg(test)]
#[path = "inline_png_tests.rs"]
mod inline_png_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn test_store() -> Store {
        Store::new(
            Database::open(":memory:", &"a".repeat(64))
                .unwrap(),
        )
    }

    fn config(
        url: &str,
        model: &str,
        key: &str,
    ) -> ApiConfig {
        ApiConfig {
            url: url.into(),
            model: model.into(),
            key: key.into(),
        }
    }

    #[test]
    fn edit_keeps_preset_selection_and_scopes_the_saved_key()
     {
        let store = test_store();
        let first = config(
            "https://first.example/v1",
            "first",
            "first-key",
        );
        let second = config(
            "https://second.example/v1",
            "second",
            "second-key",
        );
        save_configuration(&store, &first).unwrap();
        save_configuration(&store, &second).unwrap();
        let models = saved_models(&store).unwrap();
        let (first_id, second_id) =
            (&models[0].id, &models[1].id);
        let renamed = config(&first.url, "renamed", "");

        assert_eq!(
            update_saved_model(&store, first_id, &renamed)
                .unwrap(),
            None
        );
        assert_eq!(
            selected_configuration(&store).unwrap(),
            second
        );
        assert!(
            update_saved_model(
                &store,
                first_id,
                &config(
                    &second.url,
                    &second.model,
                    "different"
                )
            )
            .is_err()
        );
        assert_eq!(
            select_saved_model(&store, first_id).unwrap(),
            "renamed"
        );
        assert_eq!(
            selected_configuration(&store).unwrap().key,
            "first-key"
        );

        let moved =
            config("https://third.example/v1", "new", "");
        assert!(
            update_saved_model(&store, first_id, &moved)
                .is_err()
        );
        let moved = ApiConfig {
            key: "third-key".into(),
            ..moved
        };
        assert_eq!(
            update_saved_model(&store, first_id, &moved)
                .unwrap()
                .as_deref(),
            Some("new")
        );
        assert_eq!(
            selected_configuration(&store).unwrap(),
            moved
        );
        assert_eq!(
            saved_models(&store)
                .unwrap()
                .iter()
                .map(|model| &model.id)
                .collect::<Vec<_>>(),
            vec![first_id, second_id]
        );
    }

    #[test]
    fn same_model_on_two_providers_has_independent_presets()
    {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("presets.db");
        let db_key = "a".repeat(64);
        let store = Store::new(
            Database::open(&path, &db_key).unwrap(),
        );
        let first = config(
            " HTTPS://ONE.EXAMPLE:443/v1/// ",
            " shared ",
            " first-secret ",
        );
        let second = config(
            "https://two.example/v1",
            "shared",
            "second-secret",
        );
        save_configuration(&store, &first).unwrap();
        let first_id =
            saved_models(&store).unwrap()[0].id.clone();
        save_configuration(&store, &second).unwrap();
        drop(store);

        let store = Store::new(
            Database::open(&path, &db_key).unwrap(),
        );
        let models = saved_models(&store).unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(
            models[0],
            SavedApiModel {
                id: first_id.clone(),
                url: "https://one.example/v1".into(),
                model: "shared".into(),
                selected: false,
            }
        );
        assert_ne!(models[1].id, first_id);
        assert!(models[1].selected);
        assert_eq!(
            selected_configuration(&store).unwrap(),
            second
        );
        assert_eq!(
            select_saved_model(&store, &first_id).unwrap(),
            "shared"
        );
        assert_eq!(
            selected_configuration(&store).unwrap().key,
            "first-secret"
        );

        save_configuration(
            &store,
            &config("https://one.example/v1", "shared", ""),
        )
        .unwrap();
        let updated = saved_models(&store).unwrap();
        assert_eq!(updated.len(), 2);
        assert_eq!(updated[0].id, first_id);
        assert!(updated[0].selected);
        assert!(
            selected_configuration(&store)
                .unwrap()
                .key
                .is_empty()
        );
        select_saved_model(&store, &models[1].id).unwrap();
        assert_eq!(
            selected_configuration(&store).unwrap(),
            second
        );
    }

    #[test]
    fn legacy_migration_keeps_local_selection_until_explicit_api_selection()
     {
        let store = test_store();
        let legacy = config(
            "https://legacy.example/v1/",
            " old ",
            "legacy-secret",
        );
        store.write(KEY, &legacy).unwrap();
        assert_eq!(configuration(&store).unwrap(), legacy);
        store
            .with(|db| {
                db.set_setting(PROVIDER_KEY, "local")?;
                db.set_setting("chat_model", "local.gguf")?;
                Ok(())
            })
            .unwrap();

        let migrated = saved_models(&store).unwrap();
        assert_eq!(migrated.len(), 1);
        assert_eq!(
            migrated[0].url,
            "https://legacy.example/v1"
        );
        assert_eq!(migrated[0].model, "old");
        assert!(!migrated[0].selected);
        assert_eq!(saved_models(&store).unwrap(), migrated);
        assert_eq!(
            store.read::<ApiConfig>(KEY).unwrap(),
            ApiConfig::default()
        );
        assert!(!is_api_selected(&store).unwrap());
        assert!(selected_configuration(&store).is_err());
        assert_eq!(
            select_saved_model(&store, &migrated[0].id)
                .unwrap(),
            "old"
        );
        assert_eq!(
            selected_configuration(&store).unwrap(),
            legacy.validate().unwrap()
        );
        assert_eq!(
            store
                .with(
                    |db| Ok(db.get_setting("chat_model")?)
                )
                .unwrap()
                .as_deref(),
            Some("local.gguf")
        );
    }

    #[test]
    fn active_legacy_api_cannot_be_removed_until_switching()
    {
        let store = test_store();
        let legacy = config(
            "https://legacy.example",
            "old",
            "deleted-secret",
        );
        store.write(KEY, &legacy).unwrap();
        store
            .with(|db| {
                db.set_setting(PROVIDER_KEY, "api")?;
                Ok(())
            })
            .unwrap();
        let models = saved_models(&store).unwrap();
        assert!(models[0].selected);
        assert!(
            remove_saved_model(&store, &models[0].id)
                .is_err()
        );
        assert_eq!(
            selected_configuration(&store).unwrap(),
            legacy
        );

        let replacement =
            config("https://new.example", "new", "");
        save_configuration(&store, &replacement).unwrap();
        remove_saved_model(&store, &models[0].id).unwrap();
        assert_eq!(saved_models(&store).unwrap().len(), 1);
        assert!(
            select_saved_model(&store, &models[0].id)
                .is_err()
        );
        assert_eq!(
            selected_configuration(&store).unwrap(),
            replacement
        );
        assert_eq!(
            store.read::<ApiConfig>(KEY).unwrap(),
            ApiConfig::default()
        );
        assert!(
            !store
                .with(|db| Ok(db
                    .get_setting(SAVED_MODELS_KEY)?
                    .unwrap()))
                .unwrap()
                .contains("deleted-secret")
        );
    }

    #[test]
    fn removing_inactive_current_preset_does_not_restore_legacy()
     {
        let store = test_store();
        store
            .write(
                KEY,
                &config(
                    "https://legacy.example",
                    "old",
                    "legacy-secret",
                ),
            )
            .unwrap();
        let models = saved_models(&store).unwrap();
        assert!(!models[0].selected);
        assert!(!is_api_selected(&store).unwrap());
        remove_saved_model(&store, &models[0].id).unwrap();
        assert!(saved_models(&store).unwrap().is_empty());
        assert_eq!(
            configuration(&store).unwrap(),
            ApiConfig::default()
        );
        assert!(!is_api_selected(&store).unwrap());
        assert_eq!(
            store.read::<ApiConfig>(KEY).unwrap(),
            ApiConfig::default()
        );
    }
    /// Проверяет ограничения адреса API и запрет credentials в URL.
    #[test]
    fn url_rejects_remote_http_credentials_and_query() {
        for url in [
            "http://example.com/v1",
            "https://u:p@example.com/v1",
            "https://example.com/v1?key=secret",
        ] {
            assert!(
                ApiConfig {
                    url: url.into(),
                    model: "m".into(),
                    key: String::new()
                }
                .validate()
                .is_err()
            );
        }
        assert!(
            ApiConfig {
                url: "http://localhost:8080/v1".into(),
                model: "m".into(),
                key: String::new()
            }
            .validate()
            .is_ok()
        );
    }
    #[test]
    fn retry_is_scoped_to_google_and_respects_retry_after()
    {
        let google = "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions";
        assert!(is_google_ai_studio(
            &google.parse().unwrap()
        ));
        let other = google.replace(
            "googleapis.com",
            "googleapis.com.example.org",
        );
        assert!(!is_google_ai_studio(
            &other.parse().unwrap()
        ));

        let mut headers = reqwest::header::HeaderMap::new();
        assert_eq!(
            retry_delay(&headers, 1),
            Some(Duration::from_secs(1))
        );
        headers.insert(
            reqwest::header::RETRY_AFTER,
            "5".parse().unwrap(),
        );
        assert_eq!(
            retry_delay(&headers, 2),
            Some(Duration::from_secs(5))
        );
        headers.insert(
            reqwest::header::RETRY_AFTER,
            "60".parse().unwrap(),
        );
        assert_eq!(retry_delay(&headers, 2), None);
    }

    #[test]
    fn final_stream_event_can_carry_usage_without_choices()
    -> Result<()> {
        let mut usage = Usage::default();
        let (text, done) = decode_line(
            r#"data: {"choices":[{"delta":{"content":"Привет"}}],"usage":null}"#,
            &mut usage,
        )?;
        assert_eq!(text.as_deref(), Some("Привет"));
        assert!(!done);
        assert!(usage.prompt.is_none());

        let (text, done) = decode_line(
            r#"data: {"choices":[],"usage":{"prompt_tokens":128,"completion_tokens":9,"total_tokens":137},"timings":{"predicted_per_second":12.5}}"#,
            &mut usage,
        )?;
        assert!(text.is_none());
        assert!(!done);
        assert!(decode_line("data: [DONE]", &mut usage)?.1);
        assert_eq!(usage.prompt, Some(128));
        assert_eq!(usage.completion, Some(9));
        assert_eq!(usage.tokens_per_second, Some(12.5));
        assert_eq!(usage.context_length, None);
        usage.update(&json!({"context_length": 8192}));
        usage.update(&json!({"context_length": 0}));
        assert_eq!(usage.context_length, Some(8192));
        Ok(())
    }

    #[test]
    fn only_known_endpoints_are_sent_the_usage_option() {
        for (url, supported) in [
            (
                "https://api.openai.com/v1/chat/completions",
                true,
            ),
            (
                "https://openrouter.ai/api/v1/chat/completions",
                true,
            ),
            (
                "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
                true,
            ),
            (
                "https://api.openai.com.example.org/v1/chat/completions",
                false,
            ),
            (
                "http://127.0.0.1:8080/v1/chat/completions",
                false,
            ),
        ] {
            assert_eq!(
                supports_usage_option(
                    &url.parse().unwrap()
                ),
                supported,
                "{url}"
            );
        }
    }

    #[tokio::test]
    async fn temporary_503_is_retried_before_streaming() {
        use tokio::io::{
            AsyncBufReadExt, AsyncWriteExt, BufReader,
        };

        let server =
            tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .unwrap();
        let url = format!(
            "http://{}/chat/completions",
            server.local_addr().unwrap()
        );
        let mock = tokio::spawn(async move {
            for status in [
                "503 Service Unavailable",
                "503 Service Unavailable",
                "200 OK",
            ] {
                let (socket, _) =
                    server.accept().await.unwrap();
                let mut socket = BufReader::new(socket);
                loop {
                    let mut line = String::new();
                    assert_ne!(
                        socket
                            .read_line(&mut line)
                            .await
                            .unwrap(),
                        0
                    );
                    if line == "\r\n" {
                        break;
                    }
                }
                socket.get_mut().write_all(format!(
                    "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                ).as_bytes()).await.unwrap();
            }
        });
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let request = client.post(url).build().unwrap();
        let response = send_request(
            &client,
            request,
            true,
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(
            response.status(),
            reqwest::StatusCode::OK
        );
        mock.await.unwrap();
    }

    /// Проверяет разбор фрагментированного UTF-8 и переводов CRLF в SSE.
    #[test]
    fn stream_survives_fragmented_unicode_and_crlf() {
        let raw = "data: {\"choices\":[{\"delta\":{\"content\":\"Привет\"}}]}\r\n\r\ndata: [DONE]";
        let mut decoder = EventDecoder::default();
        let mut lines = Vec::new();
        for byte in raw.as_bytes() {
            lines.extend(decoder.push(&[*byte]).unwrap());
        }
        lines.extend(decoder.finish().unwrap());
        let mut usage = Usage::default();
        assert_eq!(
            decode_line(&lines[0], &mut usage)
                .unwrap()
                .0
                .as_deref(),
            Some("Привет")
        );
        assert!(
            decode_line(&lines[2], &mut usage).unwrap().1
        );
    }
}
