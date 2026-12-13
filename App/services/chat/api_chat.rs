// Файл: App/services/chat/api_chat.rs
// Описание: Потоковый совместимый API; поддерживает также локальный llama-server/Ollama.
use super::{
    attachments::build_attachment_message_parts,
    db::{Store, read_json},
    generation::metrics::{
        self, ContextTokens, Metrics, OutputTokens, Rate,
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
    pub http_private: bool,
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
                    if let Ok(config) =
                        config.validate_stored()
                    {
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
    /// Явное доверие пользователя к незашифрованному HTTP в частной сети.
    /// Проверяется при каждом обращении: сброс флага запрещает использование,
    /// но позволяет хранить и редактировать модель до повторного решения.
    pub http_private: bool,
}

/// Класс адреса. Имя хоста (включая mDNS) не считается частным без HTTPS:
/// разрешение имён меняется, поэтому для локальной сети нужно указывать IP.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HostClass {
    Local,
    Private,
    Public,
}

fn host_class(host: &str) -> HostClass {
    let normalized = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host);
    let lower = normalized.to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".localhost")
    {
        return HostClass::Local;
    }
    let Ok(address) =
        normalized.parse::<std::net::IpAddr>()
    else {
        return HostClass::Public;
    };
    match address {
        std::net::IpAddr::V4(ip) => {
            if ip.is_loopback() {
                HostClass::Local
            } else if ip.is_private() || ip.is_link_local()
            {
                HostClass::Private
            } else {
                HostClass::Public
            }
        }
        std::net::IpAddr::V6(ip) => {
            if ip.is_loopback() {
                HostClass::Local
            } else {
                let [first, ..] = ip.segments();
                // fc00::/7 — уникальные локальные адреса, fe80::/10 — link-local.
                if first & 0xfe00 == 0xfc00
                    || first & 0xffc0 == 0xfe80
                {
                    HostClass::Private
                } else {
                    HostClass::Public
                }
            }
        }
    }
}

/// Подсказка интерфейса: HTTP к частной сети требует отдельного решения.
pub fn private_http_hint(url: &str) -> bool {
    reqwest::Url::parse(url.trim()).is_ok_and(|url| {
        url.scheme() == "http"
            && url.host_str().is_some_and(|host| {
                host_class(host) == HostClass::Private
            })
    })
}

impl ApiConfig {
    /// Проверяет обязательные параметры до сетевого обращения.
    pub fn validate(&self) -> Result<Self> {
        self.validate_mode(true)
    }

    /// Хранение допускает HTTP частной сети без доверия: такую модель нельзя
    /// использовать, но можно сохранить и позже подтвердить или отозвать доверие.
    pub(crate) fn validate_stored(&self) -> Result<Self> {
        self.validate_mode(false)
    }

    fn validate_mode(
        &self,
        require_trust: bool,
    ) -> Result<Self> {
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
        let class = url
            .host_str()
            .map(host_class)
            .unwrap_or(HostClass::Public);
        match (url.scheme(), class) {
            ("https", _) | ("http", HostClass::Local) => {}
            ("http", HostClass::Private) => ensure!(
                !require_trust || self.http_private,
                "HTTP для адреса в частной сети разрешён только после явного доверия: включите «Доверять HTTP в частной сети» или используйте HTTPS"
            ),
            _ => bail!(
                "Удалённому API нужен HTTPS; HTTP разрешён для localhost и частной сети с явным доверием"
            ),
        }
        ensure!(
            url.host_str().is_some()
                && !self.model.trim().is_empty(),
            "Введите адрес и идентификатор модели"
        );
        Ok(Self {
            url: url.as_str().trim_end_matches('/').into(),
            model: self.model.trim().into(),
            key: self.key.trim().into(),
            http_private: self.http_private
                && url.scheme() == "http"
                && class == HostClass::Private,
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
    let config = config.validate_stored()?;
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
                http_private: preset.config.http_private,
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
    select_preset(store, id, None)
}

/// Доверие и выбор сохраняются вместе, только для показанного пользователю адреса.
pub fn trust_and_select_saved_model(
    store: &Store,
    id: &str,
    confirmed_url: &str,
) -> Result<String> {
    select_preset(store, id, Some(confirmed_url))
}

fn select_preset(
    store: &Store,
    id: &str,
    confirmed_url: Option<&str>,
) -> Result<String> {
    store.with(|db| {
        let mut settings = PresetSettings::load(db)?;
        let preset = settings
            .presets
            .models
            .iter_mut()
            .find(|preset| preset.id == id)
            .context("Сохранённая модель API не найдена")?;
        if let Some(url) = confirmed_url {
            ensure!(preset.config.url == url, "Адрес API изменился. Откройте список моделей и подтвердите новый адрес");
            ensure!(private_http_hint(url), "Подтверждение доступно только для HTTP в частной сети");
            preset.config.http_private = true;
        }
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
    let mut config = config.validate_stored()?;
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
        } else if let Some(reply) = &message.reply_to
            && message.reply_to_id().is_none()
        {
            text.push_str(&format!("\nОтвет на:\n{reply}"));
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
    prompt_per_second: Option<f64>,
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
        // llama-server reports prompt processing speed separately from generation.
        self.prompt_per_second =
            value["timings"]["prompt_per_second"]
                .as_f64()
                .filter(|rate| {
                    rate.is_finite() && *rate > 0.0
                })
                .or(self.prompt_per_second);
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
    decode_event(
        line,
        usage,
        &mut InlineImage::default(),
        &mut None,
    )
}

/// Разбирает SSE-событие, отличая текст, завершение и ошибку провайдера.
fn decode_event(
    line: &str,
    usage: &mut Usage,
    inline: &mut InlineImage,
    gemini: &mut Option<GeminiThoughts>,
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
    Ok((
        reply_content(delta, gemini).map(str::to_owned),
        false,
    ))
}

fn reply_content<'a>(
    message: &'a Value,
    gemini: &mut Option<GeminiThoughts>,
) -> Option<&'a str> {
    if let Some(thoughts) = gemini
        && let Some(text) = message["content"].as_str()
    {
        let flagged = message["extra_content"]["google"]["thought"]
            == true;
        if flagged {
            return thoughts.summary(text);
        }
        if thoughts.wrapped && !text.is_empty() {
            thoughts.wrapped = false;
            let answer = text
                .strip_prefix("</thought>")
                .unwrap_or(text);
            return (!answer.is_empty()).then_some(answer);
        }
    }
    report_reasoning_summary(message);
    message["content"].as_str()
}

#[derive(Default)]
struct GeminiThoughts {
    wrapped: bool,
}

impl GeminiThoughts {
    fn summary<'a>(
        &mut self,
        text: &'a str,
    ) -> Option<&'a str> {
        let text = if let Some(body) =
            text.strip_prefix("<thought>")
        {
            self.wrapped = true;
            body
        } else {
            text
        };
        // JSON-ответ может объединять сводку и ответ в одной части.
        if let Some((summary, answer)) =
            text.split_once("</thought>")
        {
            super::generation::ReasoningSummary::report(
                summary,
            );
            self.wrapped = false;
            return (!answer.is_empty()).then_some(answer);
        }
        super::generation::ReasoningSummary::report(text);
        None
    }
}

#[path = "reasoning.rs"]
pub mod reasoning;

pub(crate) fn reasoning_control(
    config: &ApiConfig,
) -> Option<reasoning::Control> {
    let url =
        reqwest::Url::parse(&endpoint(config)).ok()?;
    reasoning::Control::for_chat(&url, &config.model)
}

fn request_gemini_summaries(
    url: &reqwest::Url,
    body: &mut Value,
) -> Option<GeminiThoughts> {
    let model = body["model"].as_str().unwrap_or_default();
    if url.scheme() != "https"
        || !is_google_ai_studio(url)
        || !reasoning::gemini_summaries(model)
    {
        return None;
    }
    body["extra_body"]["google"]["thinking_config"]["include_thoughts"] =
        json!(true);
    Some(GeminiThoughts::default())
}

fn configure_chat_reasoning(
    url: &reqwest::Url,
    body: &mut Value,
    effort: Option<reasoning::Effort>,
) -> Option<GeminiThoughts> {
    if let Some(effort) = effort
        && let Some(control) = reasoning::Control::for_chat(
            url,
            body["model"].as_str().unwrap_or_default(),
        )
    {
        control.apply(body, effort);
    }
    request_gemini_summaries(url, body)
}

fn report_reasoning_summary(message: &Value) {
    // reasoning_content, reasoning и reasoning.text могут содержать приватные рассуждения.
    use super::generation::ReasoningSummary;
    if let Some(details) =
        message["reasoning_details"].as_array()
    {
        let mut has_summary = false;
        for detail in details {
            if detail["type"] == "reasoning.summary"
                && let Some(text) =
                    detail["summary"].as_str()
                && !text.is_empty()
            {
                ReasoningSummary::report(text);
                has_summary = true;
            }
        }
        if has_summary {
            return;
        }
    }
    if let Some(text) =
        message["reasoning_summary"].as_str()
    {
        ReasoningSummary::report(text);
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
                response.map_err(|error| anyhow::anyhow!("Не удалось подключиться к API: {}", connect_reason(&error)))?,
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
    let config = config.validate()?;
    let client = super::http_client::builder()?
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::limited(2))
        .build()?;
    let url = reqwest::Url::parse(&format!(
        "{}/models",
        config.url.trim_end_matches('/')
    ))?;
    let mut request = client.get(url);
    if !config.key.is_empty() {
        request = request.bearer_auth(&config.key);
    }
    let response =
        request.send().await.map_err(|error| {
            anyhow::anyhow!(connect_reason(&error))
        })?;
    let status = response.status();
    let body = response
        .bytes()
        .await
        .context("Не удалось прочитать ответ сервера")?;
    ensure!(
        body.len() <= 2 * 1024 * 1024,
        "Сервер вернул слишком большой ответ"
    );
    match status {
        status if status.is_success() => {}
        reqwest::StatusCode::UNAUTHORIZED
        | reqwest::StatusCode::FORBIDDEN => bail!(
            "Ключ не принят (HTTP {}): проверьте API-ключ",
            status.as_u16()
        ),
        reqwest::StatusCode::NOT_FOUND => bail!(
            "Путь /models не найден (HTTP 404): проверьте адрес — обычно он заканчивается на /v1"
        ),
        status => bail!(
            "Сервер ответил HTTP {}: сервис модели недоступен или перегружен",
            status.as_u16()
        ),
    }
    let value: serde_json::Value =
        serde_json::from_slice(&body).with_context(|| {
            format!(
                "Сервер ответил HTTP {}, но тело не является JSON: вероятно, это не OpenAI-совместимый API",
                status.as_u16()
            )
        })?;
    let models = value["data"]
        .as_array()
        .context(
            "В ответе нет списка моделей: API не похож на OpenAI /v1/models",
        )?
        .iter()
        .filter_map(|model| model["id"].as_str().map(str::to_owned))
        .take(64)
        .collect::<Vec<_>>();
    ensure!(
        !models.is_empty(),
        "Сервер вернул пустой список моделей (HTTP {})",
        status.as_u16()
    );
    Ok(models)
}

/// Различает тайм-аут, отказ соединения, недоступный адрес и остальные сетевые ошибки.
fn connect_reason(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        return "Сервер не ответил за отведённое время. Проверьте адрес, порт и firewall".into();
    }
    if error.is_connect() {
        let mut source = std::error::Error::source(error);
        while let Some(error) = source {
            if let Some(io) =
                error.downcast_ref::<std::io::Error>()
            {
                return match io.raw_os_error() {
                    Some(libc::ECONNREFUSED) => "Соединение отклонено: сервер не запущен или указан неверный порт".into(),
                    Some(libc::EHOSTUNREACH) | Some(libc::ENETUNREACH) => "Адрес недоступен с этого устройства".into(),
                    _ => "Не удалось установить соединение с сервером: проверьте адрес и порт".into(),
                };
            }
            source = error.source();
        }
        return "Не удалось установить соединение с сервером: проверьте адрес и порт".into();
    }
    format!("Сетевая ошибка: {error}")
}

pub(crate) async fn generate_chat_reply(
    config: ApiConfig,
    messages: Vec<Value>,
    cancelled: CancellationToken,
    updates: tokio::sync::mpsc::UnboundedSender<String>,
    allow_inline: bool,
    metrics: Option<&metrics::Accumulator>,
) -> Result<ChatReply> {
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

enum ReplyKind {
    Chat { allow_inline: bool },
    FollowUps,
}

async fn receive_chat_reply(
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
    let client = super::http_client::builder()?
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
    let gemini = if !follow_ups
        && super::generation::ReasoningSummary::enabled()
    {
        configure_chat_reasoning(
            &url,
            &mut body,
            super::generation::ReasoningSummary::effort(),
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
    let mut request = client.post(url).json(&body);
    drop(body);
    if !config.key.is_empty() {
        request = request.bearer_auth(&config.key);
    }
    let request = request.build()?;
    let google = is_google_ai_studio(request.url());
    let started = Instant::now();
    let response = send_request(
        &client,
        request,
        google && !follow_ups,
        &cancelled,
    )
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
    let mut usage = Usage::default();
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
        });
    }
    Ok(ChatReply {
        text: answer,
        image,
    })
}

async fn read_chat_response(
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
                usage,
                &mut inline,
                &mut gemini,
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

#[cfg(test)]
#[path = "inline_png_tests.rs"]
mod inline_png_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_reasoning_sets_supported_provider_parameters_only()
     {
        use reasoning::Effort::{High, Low, Medium};
        let google = "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions".parse().unwrap();
        let openai =
            "https://api.openai.com/v1/chat/completions"
                .parse()
                .unwrap();
        let compatible =
            "https://example.com/v1/chat/completions"
                .parse()
                .unwrap();
        for (url, model, effort, options) in [
            (
                &google,
                "gemini-2.5-flash",
                Some(Medium),
                json!({"include_thoughts":true,"thinking_budget":8192}),
            ),
            (
                &google,
                "gemini-3.1-pro-preview",
                Some(High),
                json!({"include_thoughts":true,"thinking_level":"high"}),
            ),
            (
                &google,
                "gemini-3-pro-preview",
                Some(Medium),
                json!({"include_thoughts":true}),
            ),
            (
                &google,
                "gemini-3-pro-preview",
                None,
                json!({"include_thoughts":true}),
            ),
            (
                &google,
                "gemini-2.5-flash-image",
                Some(Low),
                Value::Null,
            ),
            (
                &compatible,
                "gemini-3.1-pro-preview",
                Some(High),
                Value::Null,
            ),
        ] {
            let mut body = json!({"model":model});
            configure_chat_reasoning(
                url, &mut body, effort,
            );
            assert_eq!(
                body["extra_body"]["google"]["thinking_config"],
                options
            );
            assert!(body.get("reasoning_effort").is_none());
        }
        for (model, expected) in [
            ("gpt-5.4-mini-2026-03-17", Some("low")),
            ("gpt-5.3-chat-latest", None),
            ("gpt-4.1", None),
            ("-20", None),
        ] {
            let mut body = json!({"model":model});
            configure_chat_reasoning(
                &openai,
                &mut body,
                Some(Low),
            );
            assert_eq!(
                body["reasoning_effort"].as_str(),
                expected
            );
            assert!(body.get("extra_body").is_none());
        }
    }

    #[test]
    fn gemini_summary_request_targets_only_supported_google_chat()
     {
        let google = "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions";
        for (endpoint, model, expected) in [
            (google, "gemini-2.5-flash", true),
            (google, "gemini-3.1-pro-preview", true),
            (google, "gemini-4-neon", true),
            (google, "gemini-2.5-flash-image", false),
            (google, "gemini-2.0-flash", false),
            (
                "https://example.com/v1/chat/completions",
                "gemini-3.1-pro-preview",
                false,
            ),
        ] {
            let mut body =
                json!({"model": model, "stream": true});
            let enabled = request_gemini_summaries(
                &endpoint.parse().unwrap(),
                &mut body,
            );
            assert_eq!(enabled.is_some(), expected);
            if expected {
                assert_eq!(
                    body["extra_body"]["google"]["thinking_config"],
                    json!({"include_thoughts":true})
                );
            } else {
                assert!(body.get("extra_body").is_none());
            }
        }
    }

    #[tokio::test]
    async fn gemini_sse_delivers_summaries_before_the_final_answer()
    -> Result<()> {
        use super::super::generation::ReasoningSummary;
        use tokio::{
            io::{
                AsyncBufReadExt, AsyncWriteExt, BufReader,
            },
            sync::{mpsc, oneshot},
        };

        let listener =
            tokio::net::TcpListener::bind("127.0.0.1:0")
                .await?;
        let address = listener.local_addr()?;
        let (release_answer, wait) = oneshot::channel();
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await?;
            let mut socket = BufReader::new(socket);
            let mut line = String::new();
            loop {
                line.clear();
                ensure!(
                    socket.read_line(&mut line).await? > 0,
                    "Incomplete HTTP request headers"
                );
                if line == "\r\n" {
                    break;
                }
            }
            let mut socket = socket.into_inner();
            let summary = concat!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"<thought>Проверяю \",\"extra_content\":{\"google\":{\"thought\":true}}}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"условия.\",\"extra_content\":{\"google\":{\"thought\":true}}}}]}\n\n",
            );
            socket.write_all(summary.as_bytes()).await?;
            wait.await?;
            socket.write_all(concat!(
                "data: {\"choices\":[{\"delta\":{\"content\":\"</thought>Ответ.\"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"extra_content\":{\"google\":{\"thought_signature\":\"opaque\"}}},\"finish_reason\":\"stop\"}]}\n\n",
                "data: [DONE]\n\n",
            ).as_bytes()).await?;
            Ok::<_, anyhow::Error>(())
        });
        let (summaries, mut summary_rx) =
            mpsc::unbounded_channel();
        let (updates, mut answer_rx) =
            mpsc::unbounded_channel();
        let reader = tokio::spawn(async move {
            let response =
                reqwest::get(format!("http://{address}"))
                    .await?;
            ReasoningSummary::scope(
                None,
                move |text| {
                    let _ =
                        summaries.send(text.to_string());
                },
                read_chat_response(
                    response,
                    &CancellationToken::new(),
                    updates,
                    false,
                    &mut Usage::default(),
                    Some(GeminiThoughts::default()),
                ),
            )
            .await
        });
        tokio::time::timeout(
            Duration::from_secs(3),
            async {
                assert_eq!(
                    summary_rx.recv().await.as_deref(),
                    Some("Проверяю ")
                );
                assert_eq!(
                    summary_rx.recv().await.as_deref(),
                    Some("условия.")
                );
                assert!(answer_rx.try_recv().is_err());
            },
        )
        .await?;
        release_answer.send(()).map_err(|_| {
            anyhow::anyhow!("Стенд закрыл соединение")
        })?;
        assert_eq!(reader.await??.text, "Ответ.");
        assert_eq!(
            answer_rx.recv().await.as_deref(),
            Some("Ответ.")
        );
        assert_eq!(summary_rx.recv().await, None);
        server.await??;
        Ok(())
    }

    #[tokio::test]
    async fn gemini_json_keeps_unmarked_answer_and_ignores_signatures()
    -> Result<()> {
        use super::super::generation::ReasoningSummary;
        for (body, expected_summary, expected_answer) in [
            (
                r#"{"choices":[{"message":{"content":"<thought>Сводка.</thought>Ответ.","extra_content":{"google":{"thought":true,"thought_signature":"opaque"}}}}]}"#,
                Some("Сводка."),
                "Ответ.",
            ),
            (
                r#"{"choices":[{"message":{"content":"<thought>пример XML</thought>","extra_content":{"google":{"thought_signature":"opaque"}}}}]}"#,
                None,
                "<thought>пример XML</thought>",
            ),
        ] {
            let address =
                spawn_reply(200, "application/json", body)
                    .await;
            let response =
                reqwest::get(format!("http://{address}"))
                    .await?;
            let (summaries, mut summary_rx) =
                tokio::sync::mpsc::unbounded_channel();
            let reply = ReasoningSummary::scope(
                None,
                move |text| {
                    let _ =
                        summaries.send(text.to_string());
                },
                read_chat_response(
                    response,
                    &CancellationToken::new(),
                    tokio::sync::mpsc::unbounded_channel()
                        .0,
                    false,
                    &mut Usage::default(),
                    Some(GeminiThoughts::default()),
                ),
            )
            .await?;
            assert_eq!(reply.text, expected_answer);
            assert_eq!(
                summary_rx.recv().await.as_deref(),
                expected_summary
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn only_public_reasoning_summaries_reach_the_work_log()
     {
        let (summaries, mut received) =
            tokio::sync::mpsc::unbounded_channel();
        super::super::generation::ReasoningSummary::scope(
            None,
            move |text| { let _ = summaries.send(text.to_owned()); },
            async {
                let mut usage = Usage::default();
                let (content, _) = decode_line(
                    r#"data: {"choices":[{"delta":{"reasoning_content":"private","reasoning":"also private","reasoning_details":[{"type":"reasoning.text","text":"hidden"},{"type":"reasoning.summary","summary":"Проверяю "}]}}]}"#,
                    &mut usage,
                )
                .unwrap();
                assert_eq!(content, None);
                report_reasoning_summary(&json!({"reasoning_summary": "данные."}));
                report_reasoning_summary(&json!({"reasoning_details":[{"type":"reasoning.text","text":"private only"}]}));
            },
        )
        .await;
        assert_eq!(
            received.recv().await.as_deref(),
            Some("Проверяю ")
        );
        assert_eq!(
            received.recv().await.as_deref(),
            Some("данные.")
        );
        assert_eq!(received.recv().await, None);
    }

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
            http_private: false,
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
                http_private: false,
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
                    key: String::new(),
                    http_private: false
                }
                .validate()
                .is_err()
            );
        }
        assert!(
            ApiConfig {
                url: "http://localhost:8080/v1".into(),
                model: "m".into(),
                key: String::new(),
                http_private: false
            }
            .validate()
            .is_ok()
        );
    }

    /// Частная сеть: HTTP только после явного доверия; публичный HTTP и имена
    /// хостов запрещены даже с флагом.
    #[test]
    fn http_requires_explicit_trust_outside_loopback() {
        let ok = |url: &str, trust: bool| {
            ApiConfig {
                url: url.into(),
                model: "m".into(),
                key: String::new(),
                http_private: trust,
            }
            .validate()
        };
        assert!(
            ok("https://example.com/v1", false).is_ok()
        );
        for url in [
            "http://localhost:8080/v1",
            "http://127.0.0.1:8080/v1",
            "http://[::1]:8080/v1",
        ] {
            assert!(ok(url, false).is_ok(), "{url}");
        }
        for url in [
            "http://10.42.0.2:8080/v1",
            "http://192.168.1.5:8080/v1",
            "http://172.16.0.9/v1",
            "http://172.31.255.1/v1",
            "http://169.254.3.2/v1",
            "http://[fd00::1]:8080/v1",
        ] {
            assert!(ok(url, false).is_err(), "{url}");
            let validated = ok(url, true).unwrap();
            assert_eq!(
                validated.url,
                url.trim_end_matches('/')
            );
            assert!(validated.http_private, "{url}");
        }
        assert!(ok("http://8.8.8.8/v1", true).is_err());
        assert!(
            ok("http://server.local:8080/v1", true)
                .is_err()
        );
        let https = ApiConfig {
            url: "https://example.com/v1".into(),
            model: "m".into(),
            key: String::new(),
            http_private: true,
        };
        assert!(!https.validate().unwrap().http_private);
        assert!(private_http_hint(
            "http://10.42.0.2:8080/v1"
        ));
        assert!(!private_http_hint(
            "http://127.0.0.1:8080/v1"
        ));
        assert!(!private_http_hint(
            "https://example.com/v1"
        ));
    }

    /// Недоверенная модель хранится, но не используется; доверие отзывается сбросом флага.
    #[test]
    fn stored_private_http_stays_usable_only_after_trust() {
        let store = test_store();
        let untrusted = ApiConfig {
            url: "http://10.42.0.2:8080/v1".into(),
            model: "lan".into(),
            key: String::new(),
            http_private: false,
        };
        save_configuration(&store, &untrusted).unwrap();
        let error = selected_configuration(&store)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("явного доверия"),
            "{error}"
        );
        let trusted = ApiConfig {
            http_private: true,
            ..untrusted
        };
        save_configuration(&store, &trusted).unwrap();
        let selected =
            selected_configuration(&store).unwrap();
        assert_eq!(
            selected.url,
            "http://10.42.0.2:8080/v1"
        );
        assert!(selected.http_private);
        assert!(
            saved_models(&store).unwrap()[0].http_private
        );
    }
    #[test]
    fn quick_http_confirmation_only_trusts_the_displayed_preset()
     {
        let store = test_store();
        let local = config(
            "http://10.42.0.1:8080/v1",
            "lan",
            "lan-key",
        );
        let cloud = config(
            "https://example.com/v1",
            "cloud",
            "cloud-key",
        );
        save_configuration(&store, &local).unwrap();
        save_configuration(&store, &cloud).unwrap();
        let models = saved_models(&store).unwrap();
        let id = &models[0].id;
        assert!(select_saved_model(&store, id).is_err());
        assert!(
            trust_and_select_saved_model(
                &store,
                id,
                "http://10.42.0.2:8080/v1"
            )
            .is_err()
        );
        assert!(
            trust_and_select_saved_model(
                &store,
                &models[1].id,
                &cloud.url
            )
            .is_err()
        );
        assert_eq!(
            selected_configuration(&store).unwrap(),
            cloud
        );
        assert_eq!(saved_models(&store).unwrap(), models);
        assert_eq!(
            trust_and_select_saved_model(
                &store, id, &local.url
            )
            .unwrap(),
            "lan"
        );
        let mut trusted = local;
        trusted.http_private = true;
        assert_eq!(
            selected_configuration(&store).unwrap(),
            trusted
        );
        let models = saved_models(&store).unwrap();
        assert!(models[0].http_private);
        assert!(!models[1].http_private);
        select_saved_model(&store, &models[1].id).unwrap();
        assert_eq!(
            select_saved_model(&store, id).unwrap(),
            "lan"
        );
    }

    /// Мини-сервер для диагностики: один запрос, фиксированный ответ.
    async fn spawn_reply(
        status: u16,
        content_type: &'static str,
        body: &'static str,
    ) -> std::net::SocketAddr {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener =
            tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut stream, _) =
                listener.accept().await.unwrap();
            let mut buffer = [0u8; 4096];
            let _ = stream.read(&mut buffer).await;
            let response = format!(
                "HTTP/1.1 {status} T\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ =
                stream.write_all(response.as_bytes()).await;
        });
        address
    }

    #[tokio::test]
    async fn usage_is_recorded_once_per_reply_across_model_steps()
     {
        let usage = metrics::Accumulator::default();
        let sse = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"Step one\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":1}}\n\n",
            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":3}}\n\n",
            "data: [DONE]\n\n",
        );
        let json = r#"{"choices":[{"message":{"content":"Step two"}}],"usage":{"prompt_tokens":20,"completion_tokens":5}}"#;
        for (kind, body) in [
            ("text/event-stream", sse),
            ("application/json", json),
        ] {
            let address =
                spawn_reply(200, kind, body).await;
            let accumulator = usage.clone();
            tokio::spawn(async move {
                let (updates, _) = tokio::sync::mpsc::unbounded_channel();
                generate_chat_reply(
                    config(&format!("http://{address}/v1"), "m", ""),
                    vec![json!({"role":"user","content":"Next step"})],
                    CancellationToken::new(), updates, false, Some(&accumulator),
                ).await.unwrap()
            }).await.unwrap();
        }
        let (last, totals) = usage.snapshot();
        assert_eq!(
            (totals.calls, totals.input, totals.output),
            (2, 30, 8)
        );
        assert!(totals.exact());
        assert!(matches!(
            last.unwrap().context,
            ContextTokens::Input(20)
        ));
    }

    #[tokio::test]
    async fn check_connection_reports_models_auth_and_incompatible_api()
     {
        let address = spawn_reply(
            200,
            "application/json",
            r#"{"data":[{"id":"qwen"},{"id":"llama"}]}"#,
        )
        .await;
        let models = check_connection(&config(
            &format!("http://{address}/v1"),
            "qwen",
            "",
        ))
        .await
        .unwrap();
        assert_eq!(models, ["qwen", "llama"]);

        let address = spawn_reply(
            401,
            "application/json",
            r#"{"error":"bad key"}"#,
        )
        .await;
        let error = check_connection(&config(
            &format!("http://{address}/v1"),
            "m",
            "",
        ))
        .await
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("Ключ не принят"),
            "{error}"
        );

        let address = spawn_reply(
            200,
            "text/html",
            "<html>hi</html>",
        )
        .await;
        let error = check_connection(&config(
            &format!("http://{address}/v1"),
            "m",
            "",
        ))
        .await
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("не является JSON"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn check_connection_reports_refused_connection() {
        let listener =
            tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let error = check_connection(&config(
            &format!("http://{address}/v1"),
            "m",
            "",
        ))
        .await
        .unwrap_err()
        .to_string();
        assert!(error.contains("отклонено"), "{error}");
    }

    /// Публичный HTTP не проверяется сетью: отклоняется валидацией.
    #[tokio::test]
    async fn check_connection_never_contacts_a_disallowed_host()
     {
        let error = check_connection(&config(
            "http://8.8.8.8/v1",
            "m",
            "",
        ))
        .await
        .unwrap_err()
        .to_string();
        assert!(error.contains("HTTPS"), "{error}");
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
