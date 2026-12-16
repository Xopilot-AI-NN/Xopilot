//! The OpenAI Images generations contract. No chat, edits, URL results or provider fallback.
use super::super::{db::Store, http_client};
use super::ApiConfig;
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, prelude::BASE64_STANDARD};
use futures_util::StreamExt;
use image::{DynamicImage, ImageFormat, ImageReader};
use serde::Deserialize;
use serde_json::json;
use std::{io::Cursor, time::Duration};
use tokio_util::sync::CancellationToken;

#[path = "compatible_images.rs"]
pub(crate) mod compatible;

const OPENAI_API: &str = "https://api.openai.com/v1";
const MAX_PROMPT_CHARS: usize = 32_000;
pub(super) const MAX_PNG_BYTES: usize = 16 * 1024 * 1024;
const MAX_BASE64_BYTES: usize =
    MAX_PNG_BYTES.div_ceil(3) * 4;
const MAX_RESPONSE_BYTES: usize =
    MAX_BASE64_BYTES + 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImageInput {
    ChatVision,
    ProviderDependent,
    NotSupportedByRoute,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImageReturn {
    NotSupportedByApp,
    PngBase64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ImageCapabilities {
    pub input: ImageInput,
    pub returns: ImageReturn,
    pub generation: bool,
}

pub(crate) fn is_official_openai(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|url| {
        matches!(
            url.as_str(),
            OPENAI_API | "https://api.openai.com/v1/"
        )
    })
}

pub(crate) fn capabilities(
    url: &str,
    model: &str,
) -> ImageCapabilities {
    let official = is_official_openai(url);
    let generation = is_image_model(model);
    ImageCapabilities {
        input: if generation {
            ImageInput::NotSupportedByRoute
        } else if official
            && matches!(
                model,
                "gpt-4o"
                    | "gpt-4o-mini"
                    | "gpt-4.1"
                    | "gpt-4.1-mini"
                    | "gpt-4.1-nano"
            )
        {
            ImageInput::ChatVision
        } else {
            ImageInput::ProviderDependent
        },
        returns: if generation {
            ImageReturn::PngBase64
        } else {
            ImageReturn::NotSupportedByApp
        },
        generation,
    }
}

pub(crate) fn is_image_model(model: &str) -> bool {
    let normalized = model.trim().to_ascii_lowercase();
    let base = normalized
        .rsplit('/')
        .next()
        .unwrap_or(&normalized);
    if base.is_empty() {
        return false;
    }
    const PREFIXES: &[&str] = &[
        "gpt-image",
        "dall-e",
        "imagen",
        "flux",
        "stable-diffusion",
        "sdxl",
        "sd3",
        "ideogram",
        "recraft",
        "midjourney",
        "kandinsky",
        "seedream",
        "qwen-image",
        "wanx",
        "grok-2-image",
    ];
    if PREFIXES
        .iter()
        .any(|prefix| base.starts_with(prefix))
    {
        return true;
    }
    const SUFFIXES: &[&str] = &[
        "-image",
        "-image-preview",
        "-image-generation",
        "-image-gen",
    ];
    SUFFIXES.iter().any(|suffix| base.ends_with(suffix))
        && !base.contains("vision")
        && !base.contains("-vl")
}

pub(crate) fn selected(store: &Store) -> Result<ApiConfig> {
    let config = super::selected_configuration(store)?;
    supports_generation(&config)?;
    Ok(config)
}

fn supports_generation(config: &ApiConfig) -> Result<()> {
    ensure!(
        capabilities(&config.url, &config.model).generation,
        "Выбранная модель не поддерживает генерацию изображений"
    );
    Ok(())
}

fn supports_openai_generation(
    config: &ApiConfig,
) -> Result<()> {
    ensure!(
        is_official_openai(&config.url)
            && is_image_model(&config.model),
        "Генерация изображений доступна только для поддерживаемой модели GPT Image на api.openai.com/v1"
    );
    Ok(())
}

pub(crate) fn validate_prompt(prompt: &str) -> Result<()> {
    ensure!(
        !prompt.trim().is_empty(),
        "Введите описание изображения"
    );
    ensure!(
        prompt.len() <= MAX_PROMPT_CHARS * 4
            && prompt.chars().count() <= MAX_PROMPT_CHARS,
        "Описание изображения не должно превышать {MAX_PROMPT_CHARS} символов"
    );
    Ok(())
}

pub(crate) struct GeneratedPng(Vec<u8>);

impl GeneratedPng {
    pub(super) fn from_image(
        image: DynamicImage,
    ) -> Result<Self> {
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, ImageFormat::Png)?;
        let bytes = bytes.into_inner();
        ensure!(
            bytes.len() <= MAX_PNG_BYTES,
            "Изображение превышает 16 МиБ"
        );
        Ok(Self(bytes))
    }

    pub(super) fn bytes(&self) -> &[u8] {
        &self.0
    }
}

pub(super) fn decode_png(
    bytes: &[u8],
) -> Result<DynamicImage> {
    ensure!(
        bytes.len() <= MAX_PNG_BYTES,
        "Изображение превышает 16 МиБ"
    );
    let mut reader = ImageReader::with_format(
        Cursor::new(bytes),
        ImageFormat::Png,
    );
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1536);
    limits.max_image_height = Some(1536);
    limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().context("Ожидалось корректное PNG размером не более 1536 × 1536")
}

#[derive(Deserialize)]
struct ImagesResponse<'a> {
    #[serde(borrow)]
    data: [ImageResponse<'a>; 1],
}

#[derive(Deserialize)]
struct ImageResponse<'a> {
    #[serde(borrow)]
    b64_json: Option<std::borrow::Cow<'a, str>>,
}

fn decode_response(body: &[u8]) -> Result<GeneratedPng> {
    let response: ImagesResponse =
        serde_json::from_slice(body).map_err(|_| {
            anyhow::anyhow!(
                "Некорректный JSON ответа Images API"
            )
        })?;
    let encoded = response.data[0].b64_json.as_deref()
        .context("Images API не вернул b64_json; ссылки на изображения не поддерживаются")?;
    normalize_base64_png(encoded, MAX_PNG_BYTES)
}

pub(super) fn check_base64_size(
    encoded: &str,
    max_bytes: usize,
) -> Result<()> {
    ensure!(
        encoded.len() <= max_bytes.div_ceil(3) * 4,
        "Изображение превышает лимит размера"
    );
    Ok(())
}

pub(super) fn normalize_base64_png(
    encoded: &str,
    max_bytes: usize,
) -> Result<GeneratedPng> {
    check_base64_size(encoded, max_bytes)?;
    let bytes = BASE64_STANDARD
        .decode(encoded)
        .context("Некорректный base64 изображения")?;
    ensure!(
        bytes.len() <= max_bytes,
        "Изображение превышает лимит размера"
    );
    // Re-encode pixels, not provider metadata, extra chunks or trailing bytes.
    let png =
        GeneratedPng::from_image(decode_png(&bytes)?)?;
    ensure!(
        png.bytes().len() <= max_bytes,
        "Изображение после нормализации превышает лимит размера"
    );
    Ok(png)
}

pub(crate) async fn generate(
    config: ApiConfig,
    prompt: String,
    token: CancellationToken,
) -> Result<GeneratedPng> {
    let config = config.validate()?;
    supports_openai_generation(&config)?;
    ensure!(
        !config.key.is_empty(),
        "Укажите ключ OpenAI API в настройках модели"
    );
    validate_prompt(&prompt)?;
    let body = request(
        OPENAI_API,
        &config.model,
        &config.key,
        prompt.trim(),
        &token,
    )
    .await?;
    decode_result(body, token).await
}

async fn decode_result(
    body: Vec<u8>,
    token: CancellationToken,
) -> Result<GeneratedPng> {
    let worker_token = token.clone();
    let task = tokio::task::spawn_blocking(move || {
        ensure!(
            !worker_token.is_cancelled(),
            "Генерация отменена"
        );
        decode_response(&body)
    });
    tokio::select! {
        biased;
        _ = token.cancelled() => bail!("Генерация отменена"),
        result = task => result?,
    }
}

async fn request(
    base: &str,
    model: &str,
    key: &str,
    prompt: &str,
    token: &CancellationToken,
) -> Result<Vec<u8>> {
    let client = client_builder()?.build()?;
    let url = reqwest::Url::parse(&format!(
        "{base}/images/generations"
    ))?;
    send(&client, url, model, key, prompt, token).await
}

fn client_builder() -> Result<reqwest::ClientBuilder> {
    Ok(http_client::builder()?
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .no_proxy()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(300)))
}

async fn send(
    client: &reqwest::Client,
    url: reqwest::Url,
    model: &str,
    key: &str,
    prompt: &str,
    token: &CancellationToken,
) -> Result<Vec<u8>> {
    let response = tokio::select! {
        biased;
        _ = token.cancelled() => bail!("Генерация отменена"),
        response = client.post(url).bearer_auth(key)
            .json(&json!({"model": model, "prompt": prompt, "n": 1, "size": "1024x1024", "output_format": "png"})).send() =>
            response.context("Не удалось получить ответ Images API")?,
    };
    ensure!(
        response.status().is_success(),
        "Images API вернул HTTP {}. Проверьте доступ, ключ и модель; запрос не повторён.",
        response.status().as_u16()
    );
    ensure!(
        response
            .content_length()
            .is_none_or(|n| n <= MAX_RESPONSE_BYTES as u64),
        "Ответ Images API слишком большой"
    );
    let mut stream = response.bytes_stream();
    let mut body = Vec::new();
    loop {
        let chunk = tokio::select! {
            biased;
            _ = token.cancelled() => bail!("Генерация отменена"),
            chunk = stream.next() => chunk,
        };
        let Some(chunk) = chunk else { break };
        let chunk = chunk
            .context("Соединение с Images API прервано")?;
        ensure!(
            chunk.len() <= MAX_RESPONSE_BYTES - body.len(),
            "Ответ Images API слишком большой"
        );
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
#[path = "image_generation_tests.rs"]
mod tests;
