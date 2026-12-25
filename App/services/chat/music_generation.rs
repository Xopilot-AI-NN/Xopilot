//! Контракт генерации музыки для совместимых API (Lyria / MusicGen / Suno-совместимые прокси).
use super::super::http_client;
use super::ApiConfig;
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, prelude::BASE64_STANDARD};
use serde::Deserialize;
use serde_json::json;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

const MAX_PROMPT_CHARS: usize = 8_000;
const MAX_AUDIO_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneratedTrack {
    pub path: PathBuf,
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// Определяет модели генерации музыки по имени или идентификатору.
pub fn is_music_model(model: &str) -> bool {
    let normalized = model.trim().to_ascii_lowercase();
    let base = normalized
        .rsplit('/')
        .next()
        .unwrap_or(&normalized);
    if base.is_empty() {
        return false;
    }
    const PREFIXES: &[&str] = &[
        "lyria",
        "musicgen",
        "suno",
        "udio",
        "riffusion",
        "stable-audio",
        "ace-step",
        "audiocraft",
    ];
    PREFIXES.iter().any(|prefix| base.starts_with(prefix))
        || base.contains("music-generation")
        || base.ends_with("-music")
}

/// Возвращает безопасное расширение файла по MIME-типу аудио.
pub fn extension_for_mime(mime: &str) -> &'static str {
    let mime = mime.trim().to_ascii_lowercase();
    if mime.contains("wav") {
        "wav"
    } else if mime.contains("ogg") || mime.contains("opus")
    {
        "ogg"
    } else if mime.contains("flac") {
        "flac"
    } else {
        "mp3"
    }
}

/// Формирует data URL для встроенного `<audio controls>` плеера в чате.
pub fn data_url(
    bytes: &[u8],
    mime: &str,
) -> Result<String> {
    ensure!(
        !bytes.is_empty() && bytes.len() <= MAX_AUDIO_BYTES,
        "Некорректный размер аудиофайла"
    );
    Ok(format!(
        "data:{mime};base64,{}",
        BASE64_STANDARD.encode(bytes)
    ))
}

#[derive(Deserialize)]
struct MusicResponse {
    #[serde(default)]
    data: Vec<MusicItem>,
}

#[derive(Deserialize)]
struct MusicItem {
    b64_json: Option<String>,
    audio: Option<String>,
    mime_type: Option<String>,
}

/// Генерирует трек через совместимый endpoint `{base_url}/audio/generations`.
pub async fn generate(
    config: &ApiConfig,
    prompt: &str,
    duration_seconds: Option<u32>,
    token: &CancellationToken,
) -> Result<GeneratedTrack> {
    let prompt = prompt.trim();
    ensure!(!prompt.is_empty(), "Введите описание трека");
    ensure!(
        prompt.chars().count() <= MAX_PROMPT_CHARS,
        "Описание трека слишком длинное"
    );
    let endpoint = format!(
        "{}/audio/generations",
        config.url.trim_end_matches('/')
    );
    let mut body = json!({
        "model": config.model,
        "prompt": prompt,
        "response_format": "b64_json",
    });
    if let Some(duration) = duration_seconds {
        body["duration_seconds"] =
            json!(duration.clamp(5, 180));
    }
    let client = http_client::builder()?
        .timeout(Duration::from_secs(180))
        .build()?;
    let request = client
        .post(&endpoint)
        .bearer_auth(&config.key)
        .json(&body)
        .send();
    let response = tokio::select! {
        _ = token.cancelled() => bail!("Генерация музыки отменена"),
        result = request => result.context("Не удалось отправить запрос генерации музыки")?,
    };
    let status = response.status();
    if !status.is_success() {
        bail!(
            "Провайдер музыки вернул HTTP {}",
            status.as_u16()
        );
    }
    let parsed: MusicResponse =
        response.json().await.context(
            "Не удалось разобрать ответ генерации музыки",
        )?;
    let item = parsed
        .data
        .into_iter()
        .next()
        .context("Провайдер не вернул аудиоданные")?;
    let encoded = item
        .b64_json
        .or(item.audio)
        .context("Ответ не содержит аудио в base64")?;
    let bytes = BASE64_STANDARD
        .decode(encoded.trim())
        .context("Некорректные base64-данные аудио")?;
    ensure!(
        !bytes.is_empty() && bytes.len() <= MAX_AUDIO_BYTES,
        "Аудиофайл превышает допустимый лимит"
    );
    let mime = item
        .mime_type
        .unwrap_or_else(|| "audio/mpeg".to_owned());
    let ext = extension_for_mime(&mime);
    let dir = super::super::exports::export_dir()?;
    let name = format!(
        "xopilot-music-{}.{ext}",
        uuid::Uuid::new_v4()
    );
    let path = save_track(&dir, &name, &bytes)?;
    Ok(GeneratedTrack { path, mime, bytes })
}

fn save_track(
    dir: &Path,
    name: &str,
    bytes: &[u8],
) -> Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let path = dir.join(name);
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(bytes)?;
    file.persist_noclobber(&path)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_music_generation_models() {
        assert!(is_music_model("lyria-2"));
        assert!(is_music_model("google/lyria-realtime"));
        assert!(is_music_model("musicgen-large"));
        assert!(is_music_model("suno-v4"));
        assert!(!is_music_model("gpt-4o"));
        assert!(!is_music_model("imagen-3"));
    }

    #[test]
    fn maps_mime_to_extension_and_data_url() {
        assert_eq!(extension_for_mime("audio/wav"), "wav");
        assert_eq!(extension_for_mime("audio/ogg"), "ogg");
        assert_eq!(
            extension_for_mime("audio/flac"),
            "flac"
        );
        assert_eq!(extension_for_mime("audio/mpeg"), "mp3");
        let url = data_url(b"ID3", "audio/mpeg").unwrap();
        assert!(url.starts_with("data:audio/mpeg;base64,"));
    }
}
