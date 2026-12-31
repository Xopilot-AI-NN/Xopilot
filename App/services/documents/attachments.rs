// Файл: App/services/documents/attachments.rs
// Разработчик: DenBroLiik
// Описание: Чтение изображений, текста, PDF и DOCX в Rust.
use anyhow::{Context, Result, ensure};
use image::{ImageReader, codecs::jpeg::JpegEncoder};
use std::{
    io::{Cursor, Read},
    path::Path,
};

pub const MAX_TEXT_CHARS: usize = 20_000;
pub const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
pub const MAX_IMAGE_SIDE: u32 = 1024;
pub const THUMBNAIL_SIDE: u32 = 160;

const IMAGE_EXTENSIONS: &[&str] =
    &["jpg", "jpeg", "png", "webp", "bmp", "gif"];
const VIDEO_EXTENSIONS: &[&str] =
    &["mp4", "m4v", "mov", "avi", "mkv", "webm"];

pub fn is_image_name(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            IMAGE_EXTENSIONS.contains(
                &ext.to_ascii_lowercase().as_str(),
            )
        })
}

pub fn is_video_name(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            VIDEO_EXTENSIONS.contains(
                &ext.to_ascii_lowercase().as_str(),
            )
        })
}

/// Извлекает один кадр из локального видеофайла через ffmpeg и возвращает JPEG data URL.
#[cfg(not(target_os = "android"))]
pub fn video_thumbnail_data_url(
    path: &Path,
) -> Result<String> {
    use base64::{Engine, prelude::BASE64_STANDARD};
    use std::process::{Command, Stdio};

    const MAX_THUMB_BYTES: u64 = 512 * 1024;
    ensure!(path.is_file(), "Файл недоступен на диске");
    ensure!(
        path.metadata()?.len() <= MAX_FILE_BYTES,
        "Размер вложения превышает 32 МиБ"
    );

    let extract = |seek: &str| -> Result<Vec<u8>> {
        let mut child = Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-ss",
                seek,
                "-i",
            ])
            .arg(path)
            .args([
                "-frames:v",
                "1",
                "-vf",
                "scale='min(320,iw)':'-2'",
                "-f",
                "image2pipe",
                "-vcodec",
                "mjpeg",
                "-q:v",
                "4",
                "-",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context(
                "ffmpeg недоступен для генерации миниатюры",
            )?;
        let mut bytes = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            stdout
                .take(MAX_THUMB_BYTES + 1)
                .read_to_end(&mut bytes)?;
        }
        let status = child.wait()?;
        ensure!(
            status.success(),
            "ffmpeg не смог извлечь кадр"
        );
        ensure!(
            !bytes.is_empty()
                && bytes.len() as u64 <= MAX_THUMB_BYTES,
            "Некорректный размер миниатюры видео"
        );
        Ok(bytes)
    };

    let bytes = extract("0.5").or_else(|_| extract("0"))?;
    Ok(format!(
        "data:image/jpeg;base64,{}",
        BASE64_STANDARD.encode(bytes)
    ))
}

#[cfg(target_os = "android")]
pub fn video_thumbnail_data_url(
    _path: &Path,
) -> Result<String> {
    anyhow::bail!("Миниатюры видео недоступны на Android")
}

/// Возвращает data URL миниатюры для изображения или видеофайла.
pub fn preview_thumbnail_data_url(
    name: &str,
    path: &Path,
) -> Result<String> {
    if is_image_name(name) {
        thumbnail_data_url(path)
    } else if is_video_name(name) {
        video_thumbnail_data_url(path)
    } else {
        anyhow::bail!("Формат не поддерживает миниатюру")
    }
}

/// Читает локальное изображение с диска и формирует компактный JPEG data URL для миниатюры.
pub fn thumbnail_data_url(path: &Path) -> Result<String> {
    use base64::{Engine, prelude::BASE64_STANDARD};
    ensure!(path.is_file(), "Файл недоступен на диске");
    ensure!(
        path.metadata()?.len() <= MAX_FILE_BYTES,
        "Размер вложения превышает 32 МиБ"
    );
    let mut raw = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut raw)?;
    ensure!(
        raw.len() as u64 <= MAX_FILE_BYTES,
        "Файл увеличился сверх лимита"
    );
    let mut reader = ImageReader::new(Cursor::new(&raw))
        .with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode()?;
    let thumb = if image.width() > THUMBNAIL_SIDE
        || image.height() > THUMBNAIL_SIDE
    {
        image.thumbnail(THUMBNAIL_SIDE, THUMBNAIL_SIDE)
    } else {
        image
    };
    let rgb = thumb.to_rgb8();
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 82)
        .encode_image(&rgb)?;
    Ok(format!(
        "data:image/jpeg;base64,{}",
        BASE64_STANDARD.encode(bytes)
    ))
}

#[derive(Default, Debug)]
pub struct AttachmentParts {
    pub text_notes: Vec<String>,
    pub images: Vec<Vec<u8>>,
    pub audio: Vec<Vec<u8>>,
}

/// Ограничивает текст по символам, не разрезая UTF-8.
pub fn truncate(text: &str, limit: usize) -> String {
    let mut chars = text.chars();
    let mut value: String =
        chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        value.push_str("\n…[обрезано]");
    }
    value
}

/// Декодирует ограниченное изображение и уменьшает его перед передачей модели.
pub fn downscale_image_bytes(
    raw: &[u8],
) -> Result<Vec<u8>> {
    let mut reader = ImageReader::new(Cursor::new(raw))
        .with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode()?;
    let image = if image.width() > MAX_IMAGE_SIDE
        || image.height() > MAX_IMAGE_SIDE
    {
        image.thumbnail(MAX_IMAGE_SIDE, MAX_IMAGE_SIDE)
    } else {
        image
    };
    let image = image.to_rgb8();
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 87)
        .encode_image(&image)?;
    Ok(bytes)
}

/// Извлекает текст DOCX из XML внутри архива без выполнения содержимого.
fn read_docx(raw: &[u8]) -> Result<String> {
    let mut archive =
        zip::ZipArchive::new(Cursor::new(raw))?;
    let mut document =
        archive.by_name("word/document.xml")?;
    ensure!(
        document.size() <= 4 * 1024 * 1024,
        "DOCX содержит слишком много текста"
    );
    let mut xml = String::new();
    document
        .by_ref()
        .take(4 * 1024 * 1024 + 1)
        .read_to_string(&mut xml)?;
    ensure!(
        xml.len() <= 4 * 1024 * 1024,
        "DOCX превышает лимит распаковки"
    );
    let mut reader = quick_xml::Reader::from_str(&xml);
    let mut text = String::new();
    let mut in_text = false;
    loop {
        use quick_xml::events::Event;
        match reader.read_event()? {
            Event::Start(tag)
                if tag.name().as_ref() == "w:t" =>
            {
                in_text = true
            }
            Event::End(tag)
                if tag.name().as_ref() == "w:t" =>
            {
                in_text = false
            }
            Event::End(tag)
                if tag.name().as_ref() == "w:p" =>
            {
                text.push('\n')
            }
            Event::Text(value) if in_text => {
                text.push_str(&value.xml10_content())
            }
            Event::GeneralRef(value) if in_text => {
                let name = value.xml10_content();
                text.push_str(
                    &quick_xml::escape::unescape(
                        &format!("&{name};"),
                    )?,
                );
            }
            Event::Eof => break,
            _ => {}
        }
        if text.len() > MAX_TEXT_CHARS * 4 {
            break;
        }
    }
    Ok(truncate(text.trim(), MAX_TEXT_CHARS))
}

/// Подготавливает содержимое вложения по его типу и ограничениям размера.
fn read_attachment(path: &Path) -> Result<AttachmentParts> {
    ensure!(path.is_file(), "Файл недоступен на диске");
    ensure!(
        path.metadata()?.len() <= MAX_FILE_BYTES,
        "Размер вложения превышает 32 МиБ"
    );
    let mut raw = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut raw)?;
    ensure!(
        raw.len() as u64 <= MAX_FILE_BYTES,
        "Файл увеличился сверх лимита"
    );
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let mut result = AttachmentParts::default();
    if ["jpg", "jpeg", "png", "webp", "bmp", "gif"]
        .contains(&ext.as_str())
    {
        result.images.push(downscale_image_bytes(&raw)?);
        return Ok(result);
    }
    let text = match ext.as_str() {
        "pdf" => truncate(
            &pdf_extract::extract_text_from_mem(&raw)
                .context("Не удалось прочитать PDF")?,
            MAX_TEXT_CHARS,
        ),
        "docx" => read_docx(&raw)?,
        "xlsx" => super::spreadsheets::read(&raw)?,
        "mp4" | "m4v" | "mov" | "avi" | "mkv" | "webm"
        | "wav" | "mp3" | "ogg" | "oga" | "opus"
        | "flac" | "m4a" | "aac" => {
            return super::media::read(path, &raw);
        }
        _ => {
            ensure!(
                !raw.iter().take(8192).any(|b| *b == 0),
                "Двоичный формат не поддерживается для анализа"
            );
            truncate(
                &String::from_utf8_lossy(
                    &raw[..raw
                        .len()
                        .min(MAX_TEXT_CHARS * 4)],
                ),
                MAX_TEXT_CHARS,
            )
        }
    };
    result.text_notes.push(text);
    Ok(result)
}

/// Ошибка одного вложения становится пометкой и не прерывает остальные.
pub fn build_attachment_message_parts(
    attachments: &[(String, String)],
) -> AttachmentParts {
    let mut parts = AttachmentParts::default();
    for (name, path) in attachments.iter().take(10) {
        match read_attachment(Path::new(path)) {
            Ok(item) => {
                parts.text_notes.extend(
                    item.text_notes.into_iter().map(|s| {
                        format!(
                            "--- Файл «{name}» ---\n{s}"
                        )
                    }),
                );
                parts.images.extend(item.images);
                parts.audio.extend(item.audio);
            }
            Err(error) => parts.text_notes.push(format!(
                "[Ошибка чтения «{name}»: {error}]"
            )),
        }
    }
    parts
}

/// Собственная копия нужна для Android content:// и для истории после удаления исходника.
pub fn store_material(
    name: &str,
    bytes: &[u8],
) -> Result<(String, String)> {
    ensure!(
        bytes.len() as u64 <= MAX_FILE_BYTES,
        "Размер вложения превышает 32 МиБ"
    );
    let name = Path::new(name)
        .file_name()
        .context("У файла нет имени")?
        .to_string_lossy()
        .into_owned();
    let dir = super::paths::app_data_dir()?
        .join("materials")
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(&name);
    std::fs::write(&path, bytes)?;
    Ok((name, path.to_string_lossy().into_owned()))
}

/// Копирует выбранный материал в каталог данных текущего профиля.
pub fn import_material(
    name: &str,
    path: &Path,
) -> Result<(String, String)> {
    ensure!(
        path.is_file()
            && path.metadata()?.len() <= MAX_FILE_BYTES,
        "Выберите файл до 32 МиБ"
    );
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    store_material(name, &bytes)
}

/// Собирает пути вложений и черновика одного чата перед его удалением.
pub fn collect_chat_paths(
    db: &advanced_xopilot::db::Database,
    chat_id: i64,
) -> Result<Vec<String>> {
    let mut paths = db.chat_attachment_paths(chat_id)?;
    if let Ok(draft) =
        super::drafts::read_draft(db, chat_id)
    {
        for (_, path) in draft.files {
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
    }
    Ok(paths)
}

/// Собирает все пути вложений, которые всё ещё используются в оставшихся чатах, черновиках и проектах.
pub fn collect_referenced_paths(
    db: &advanced_xopilot::db::Database,
) -> Result<std::collections::HashSet<String>> {
    let mut referenced = std::collections::HashSet::new();
    for (_, path) in db.list_materials()? {
        referenced.insert(path);
    }
    for raw in db.setting_values_with_prefix("draft:")? {
        if let Ok(draft) = serde_json::from_str::<
            super::drafts::Draft,
        >(&raw)
        {
            for (_, path) in draft.files {
                referenced.insert(path);
            }
        }
    }
    if let Ok(workspaces) =
        super::workspaces::read_workspaces(db)
    {
        for workspace in workspaces.items {
            for entry in workspace.materials {
                if let Some(path) = entry.as_str() {
                    referenced.insert(path.to_owned());
                } else if let Some(path) = entry
                    .get("path")
                    .and_then(|v| v.as_str())
                {
                    referenced.insert(path.to_owned());
                }
            }
        }
    }
    Ok(referenced)
}

fn is_within_dir(
    root: &Path,
    candidate: &Path,
) -> Option<std::path::PathBuf> {
    let canonical_root =
        std::fs::canonicalize(root).ok()?;
    let canonical_candidate =
        std::fs::canonicalize(candidate).ok()?;
    if canonical_candidate != canonical_root
        && canonical_candidate.starts_with(&canonical_root)
    {
        Some(canonical_candidate)
    } else {
        None
    }
}

/// Удаляет только непривязанные копии вложений из `materials/` и соответствующий медиакэш.
/// Никогда не удаляет внешние оригиналы и файлы, используемые другими чатами или проектами.
pub fn cleanup_unreferenced_chat_files(
    app_data_dir: &Path,
    candidates: &[String],
    still_referenced: &std::collections::HashSet<String>,
) {
    let materials_root = app_data_dir.join("materials");
    let canonical_materials_root =
        std::fs::canonicalize(&materials_root).ok();
    let referenced_caches: std::collections::HashSet<
        std::path::PathBuf,
    > = still_referenced
        .iter()
        .filter_map(|p| {
            super::media::cache_path_for_existing_file(
                app_data_dir,
                Path::new(p),
            )
        })
        .collect();

    for candidate in candidates {
        if still_referenced.contains(candidate) {
            continue;
        }
        let path = Path::new(candidate);
        let cache_candidate =
            super::media::cache_path_for_existing_file(
                app_data_dir,
                path,
            );

        if let Some(canonical_file) =
            is_within_dir(&materials_root, path)
        {
            if let Err(error) =
                std::fs::remove_file(&canonical_file)
                && error.kind()
                    != std::io::ErrorKind::NotFound
            {
                tracing::warn!(%error, path = %canonical_file.display(), "Не удалось удалить копию вложения");
            } else if let (Some(root), Some(parent)) = (
                &canonical_materials_root,
                canonical_file.parent(),
            ) && parent != root
                && parent.starts_with(root)
            {
                let _ = std::fs::remove_dir(parent);
            }
        }

        if let Some(cache_path) = cache_candidate
            && !referenced_caches.contains(&cache_path)
            && let Err(error) =
                std::fs::remove_file(&cache_path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(%error, path = %cache_path.display(), "Не удалось удалить кеш медиа");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Проверяет корректную границу UTF-8 при ограничении текста.
    #[test]
    fn unicode_limit_does_not_cut_a_codepoint() {
        assert_eq!(
            truncate("Привет", 3),
            "При\n…[обрезано]"
        );
    }
    /// Проверяет обработку отсутствующего файла без потери остальных вложений.
    #[test]
    fn missing_file_does_not_hide_other_attachments() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("code.rs");
        std::fs::write(&path, "fn main() {}").unwrap();
        let result = build_attachment_message_parts(&[
            ("lost".into(), "/missing/xopilot".into()),
            (
                "code".into(),
                path.to_string_lossy().into_owned(),
            ),
        ]);
        assert_eq!(result.text_notes.len(), 2);
        assert!(result.text_notes[1].contains("fn main"));
    }
    /// Проверяет отказ от отправки повреждённого изображения модели.
    #[test]
    fn invalid_image_is_not_sent_to_a_model() {
        assert!(
            downscale_image_bytes(b"not an image").is_err()
        );
    }

    /// Удаляет только непривязанные копии вложений и медиакэш, не трогая чужие чаты и оригиналы.
    #[test]
    fn cleanup_on_chat_delete_preserves_shared_files_and_external_originals()
     {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let external_dir = dir.path().join("external");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::create_dir_all(&external_dir).unwrap();

        let db = advanced_xopilot::db::Database::open(
            data_dir.join("xopilot.db"),
            &"c".repeat(64),
        )
        .unwrap();
        let chat_deleted =
            db.create_chat("Удаляемый").unwrap();
        let chat_kept = db.create_chat("Соседний").unwrap();

        // 1. Уникальная копия в materials + её медиакэш -> должны удалиться.
        let unique_dir =
            data_dir.join("materials").join("u1");
        std::fs::create_dir_all(&unique_dir).unwrap();
        let unique_file = unique_dir.join("clip.mp3");
        std::fs::write(&unique_file, b"unique-audio-bytes")
            .unwrap();
        let unique_cache =
            super::super::media::cache_path_for_existing_file(&data_dir, &unique_file).unwrap();
        std::fs::create_dir_all(
            unique_cache.parent().unwrap(),
        )
        .unwrap();
        std::fs::write(&unique_cache, b"{}").unwrap();

        // 2. Общая копия в materials + её медиакэш -> должны остаться.
        let shared_dir =
            data_dir.join("materials").join("u2");
        std::fs::create_dir_all(&shared_dir).unwrap();
        let shared_file = shared_dir.join("shared.mp3");
        std::fs::write(&shared_file, b"shared-audio-bytes")
            .unwrap();
        let shared_cache =
            super::super::media::cache_path_for_existing_file(&data_dir, &shared_file).unwrap();
        std::fs::write(&shared_cache, b"{}").unwrap();

        // 3. Внешний оригинал -> сам оригинал никогда не удаляется, его уникальный кэш удаляется.
        let external_file =
            external_dir.join("original.wav");
        std::fs::write(
            &external_file,
            b"external-wav-bytes",
        )
        .unwrap();
        let external_cache =
            super::super::media::cache_path_for_existing_file(&data_dir, &external_file).unwrap();
        std::fs::write(&external_cache, b"{}").unwrap();

        db.append_chat_message(
            chat_deleted,
            "user",
            "Файлы",
            None,
            &[
                (
                    "clip.mp3".into(),
                    unique_file
                        .to_string_lossy()
                        .into_owned(),
                ),
                (
                    "shared.mp3".into(),
                    shared_file
                        .to_string_lossy()
                        .into_owned(),
                ),
                (
                    "original.wav".into(),
                    external_file
                        .to_string_lossy()
                        .into_owned(),
                ),
            ],
            None,
            false,
        )
        .unwrap();
        db.append_chat_message(
            chat_kept,
            "user",
            "Общий файл",
            None,
            &[(
                "shared.mp3".into(),
                shared_file.to_string_lossy().into_owned(),
            )],
            None,
            false,
        )
        .unwrap();

        let candidates =
            collect_chat_paths(&db, chat_deleted).unwrap();
        assert!(db.delete_chat(chat_deleted).unwrap());
        let still_referenced =
            collect_referenced_paths(&db).unwrap();
        cleanup_unreferenced_chat_files(
            &data_dir,
            &candidates,
            &still_referenced,
        );

        assert!(!unique_file.exists());
        assert!(!unique_dir.exists());
        assert!(!unique_cache.exists());

        assert!(shared_file.exists());
        assert!(shared_cache.exists());

        assert!(external_file.exists());
        assert!(!external_cache.exists());
    }
}
