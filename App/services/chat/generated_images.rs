//! Local, normalized PNG attachments for generated images.
use super::{
    super::{db::Store, paths},
    image_generation::{
        GeneratedPng, MAX_PNG_BYTES, decode_png,
    },
};
use advanced_xopilot::db::StoredMessage;
use anyhow::{Context, Result, ensure};
use base64::{Engine, prelude::BASE64_STANDARD};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
use tokio_util::sync::CancellationToken;

const DIR: &str = "generated-images";
const FILE: &str = "image.png";
const NAME: &str = "Сгенерированное изображение.png";

fn asset_id(path: &Path) -> Option<&str> {
    if path.file_name()?.to_str()? != FILE {
        return None;
    }
    let parent = path.parent()?;
    if parent.parent()?.file_name()?.to_str()? != DIR {
        return None;
    }
    let id = parent.file_name()?.to_str()?;
    (id.len() == 32
        && id.bytes().all(|b| b.is_ascii_alphanumeric()))
    .then_some(id)
}

pub(crate) fn is_generated(path: &str) -> bool {
    asset_id(Path::new(path)).is_some()
}

pub(crate) fn append(
    store: &Store,
    chat: i64,
    prompt_id: i64,
    png: GeneratedPng,
    seconds: f64,
    token: &CancellationToken,
) -> Result<StoredMessage> {
    append_reply(
        store,
        chat,
        Some(prompt_id),
        ("Изображение создано.".into(), png),
        seconds,
        token,
        &[],
    )
}

pub(crate) fn append_reply(
    store: &Store,
    chat: i64,
    reply_to: Option<i64>,
    reply: (String, GeneratedPng),
    seconds: f64,
    token: &CancellationToken,
    requests: &[i64],
) -> Result<StoredMessage> {
    append_at(
        &paths::app_data_dir()?,
        store,
        chat,
        reply_to,
        reply,
        seconds,
        token,
        requests,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn append_at(
    root: &Path,
    store: &Store,
    chat: i64,
    reply_to: Option<i64>,
    (text, png): (String, GeneratedPng),
    seconds: f64,
    token: &CancellationToken,
    requests: &[i64],
) -> Result<StoredMessage> {
    ensure!(!token.is_cancelled(), "Генерация отменена");
    fs::create_dir_all(root)?;
    let root = root.canonicalize()?.join(DIR);
    fs::create_dir_all(&root)?;
    ensure!(
        !root.is_symlink(),
        "Небезопасный каталог изображений"
    );
    let dir = tempfile::Builder::new()
        .prefix("")
        .rand_bytes(32)
        .tempdir_in(root)?;
    let path = dir.path().join(FILE);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    file.write_all(png.bytes())?;
    file.sync_all()?;
    drop(file);
    let path = path
        .to_str()
        .context("Путь изображения не является UTF-8")?;
    let attachments = [(NAME.into(), path.into())];
    let message = store.with(|db| {
        ensure!(
            !token.is_cancelled(),
            "Генерация отменена"
        );
        db.append_chat_message_with(
            chat,
            "ai",
            &text,
            reply_to,
            &attachments,
            Some(seconds),
            false,
            |reply| crate::services::task_history::RequestStatus::Completed.save_all(db, requests, Some(reply)),
        )
    })?;
    // Until the transaction commits, TempDir removes the file on failure.
    let _ = dir.keep();
    Ok(message)
}

fn load_at(root: &Path, path: &str) -> Result<Vec<u8>> {
    let path = Path::new(path);
    let id = asset_id(path)
        .context("Неизвестное вложение изображения")?;
    let expected =
        root.canonicalize()?.join(DIR).join(id).join(FILE);
    ensure!(
        path == expected
            && path.canonicalize()? == expected,
        "Изображение находится вне каталога истории"
    );
    ensure!(
        fs::symlink_metadata(path)?.is_file(),
        "Файл изображения недоступен"
    );
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(
            libc::O_NOFOLLOW | libc::O_NONBLOCK,
        );
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file()
            && metadata.len() <= MAX_PNG_BYTES as u64,
        "Недоступный файл или превышен лимит 16 МиБ"
    );
    let mut bytes = Vec::new();
    file.take(MAX_PNG_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= MAX_PNG_BYTES,
        "Изображение превышает 16 МиБ"
    );
    Ok(bytes)
}

fn read_image(path: &str) -> Result<image::DynamicImage> {
    let bytes = load_at(&paths::app_data_dir()?, path)
        .context(
            "Не удалось прочитать изображение из истории",
        )?;
    decode_png(&bytes)
}

pub(crate) fn data_url(
    path: &str,
    thumbnail: bool,
) -> Result<String> {
    let image = read_image(path)?;
    let image = if thumbnail {
        image.thumbnail(360, 360)
    } else {
        image
    };
    let png = GeneratedPng::from_image(image)?;
    Ok(format!(
        "data:image/png;base64,{}",
        BASE64_STANDARD.encode(png.bytes())
    ))
}

pub(crate) fn download(path: &str) -> Result<PathBuf> {
    let png = GeneratedPng::from_image(read_image(path)?)?;
    let name = format!(
        "xopilot-image-{}.png",
        uuid::Uuid::new_v4()
    );
    #[cfg(target_os = "android")]
    if !cfg!(feature = "dev-test")
        && super::super::android_exports::publish_png(
            &name,
            png.bytes(),
        )?
    {
        return Ok(
            PathBuf::from("Download/Xopilot").join(name)
        );
    }
    #[cfg(not(target_os = "android"))]
    if !cfg!(feature = "dev-test") {
        let dir = super::super::exports::export_dir()?;
        return save_download(&dir, &name, &png);
    }
    save_download(
        &paths::app_data_dir()?.join("exports"),
        &name,
        &png,
    )
}

fn save_download(
    dir: &Path,
    name: &str,
    png: &GeneratedPng,
) -> Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let path = dir.join(name);
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(png.bytes())?;
    file.persist_noclobber(&path)?;
    Ok(path)
}

#[cfg(test)]
#[path = "generated_images_tests.rs"]
mod tests;
