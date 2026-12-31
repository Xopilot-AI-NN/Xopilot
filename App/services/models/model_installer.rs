// Описание: Потоковая загрузка с паузой/продолжением, межпроцессной блокировкой и SHA-256.
use super::db::Store;
use anyhow::{Context, Result, ensure};
#[cfg(any(not(target_os = "android"), test))]
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::Read,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::SystemTime,
};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy)]
pub struct Model {
    pub id: &'static str,
    pub name: &'static str,
    pub filename: &'static str,
    pub size: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
}
// Each download pins the repository commit and LFS digest together.
// Explicit updates select another verified pair via model_updates::source.
pub const MODELS: &[Model] = &[
    Model {
        id: "gemma-4-e2b",
        name: "Gemma4-e2b",
        filename: "gemma-4-E2B-it.litertlm",
        size: "2.48 GB",
        url: "https://huggingface.co/litert-community/gemma-4-E2B-it-litert-lm/resolve/c6a1202a829ddd234650c1adaebfa7215c935c8b/gemma-4-E2B-it.litertlm?download=true",
        sha256: "3bbd6af6e175fec302cf1a0ebbbf13a0dd15a446215e20abec980042d9f27415",
    },
    Model {
        id: "gemma-4-e4b",
        name: "Gemma4-e4b",
        filename: "gemma-4-E4B-it.litertlm",
        size: "3.49 GB",
        url: "https://huggingface.co/litert-community/gemma-4-E4B-it-litert-lm/resolve/b36a48015f01c40eb6f973fc4dd3b7e67d1f734e/gemma-4-E4B-it.litertlm?download=true",
        sha256: "5fe10535721076d52470ace26f54952b1648fbbaf5e56f707e5432a74dc5bd1d",
    },
    // Универсальный артефакт CPU/GPU, отдельная GPU-only сборка не подходит fallback CPU.
    Model {
        id: "gemma4:12b",
        name: "Gemma 4 12B",
        filename: "gemma-4-12B-it.litertlm",
        size: "6.88 GB",
        url: "https://huggingface.co/litert-community/gemma-4-12B-it-litert-lm/resolve/df3ff553432f708b7a32cf47246e275a5a7274a8/gemma-4-12B-it.litertlm?download=true",
        sha256: "58fd31b778ca2c21c80d634fb34fc5a89d11d563a38dfd3cbf1b40dbf252a8b6",
    },
    Model {
        id: "gemma4:31b",
        name: "Gemma 4 31B GPU",
        filename: "gemma-4-31B-it-gpu.litertlm",
        size: "20.13 GB",
        url: "https://huggingface.co/litert-community/gemma-4-31B-it-litert-lm/resolve/186f98b1433bff6a2e53acc57cd76a6531821d23/gemma-4-31B-it-gpu.litertlm?download=true",
        sha256: "637f04f465ed1d3210cedeabce124b8e12fb660c76e2755f53793430700e31d2",
    },
];
/// Находит поддерживаемую модель по ID или имени файла.
pub fn model(id: &str) -> Result<Model> {
    MODELS
        .iter()
        .find(|m| m.id == id || m.filename == id)
        .copied()
        .context("Модель отсутствует в каталоге")
}
/// Находит установленный файл, включая совместимый прежний каталог.
pub fn installed_path(spec: Model) -> Result<PathBuf> {
    installed_path_in(&super::paths::models_dir()?, spec)
}

fn installed_path_in(
    root: &Path,
    spec: Model,
) -> Result<PathBuf> {
    let path = root.join(spec.filename);
    if path.is_file() {
        return Ok(path);
    }
    let legacy = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("data/models")
        .join(spec.filename);
    if legacy.is_file() {
        return Ok(legacy);
    }
    anyhow::bail!("Сначала скачайте {}", spec.name)
}

// Метка описывает конкретный установленный файл, а не целевую версию загрузки.
#[derive(Deserialize, Serialize, PartialEq)]
struct ImportStamp {
    size: u64,
    modified: SystemTime,
}

impl ImportStamp {
    fn new(metadata: std::fs::Metadata) -> Result<Self> {
        Ok(Self {
            size: metadata.len(),
            modified: metadata.modified()?,
        })
    }
}

fn import_stamp_path(path: &Path) -> PathBuf {
    path.with_extension("litertlm.import.json")
}

fn imported_file(path: &Path) -> Result<bool> {
    let metadata = path.metadata()?;
    if !metadata.is_file() {
        return Ok(false);
    }
    let stamp: ImportStamp = serde_json::from_reader(
        std::fs::File::open(import_stamp_path(path))?
            .take(512),
    )?;
    Ok(stamp == ImportStamp::new(metadata)?)
}

/// Отличает проверенный пользовательский импорт от загрузки и старых установок.
pub fn is_imported(spec: Model) -> bool {
    super::paths::models_dir()
        .and_then(|root| {
            imported_file(&root.join(spec.filename))
        })
        .unwrap_or(false)
}

fn clear_import_stamp(path: &Path) {
    if let Err(error) =
        std::fs::remove_file(import_stamp_path(path))
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(
            "Не удалось удалить метку импорта: {error}"
        );
    }
}

fn publish_download(
    staged: &Path,
    destination: &Path,
) -> Result<()> {
    std::fs::rename(staged, destination)?;
    clear_import_stamp(destination);
    Ok(())
}

/// Вычисляет SHA-256 потоком, проверяя отмену между блоками.
pub fn digest_file(
    path: &Path,
    token: &CancellationToken,
) -> Result<String> {
    let mut source = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        ensure!(
            !token.is_cancelled(),
            "Операция приостановлена"
        );
        let count = source.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(hex::encode(hash.finalize()))
}
#[derive(
    Clone, Default, Debug, PartialEq, Serialize, Deserialize,
)]
pub struct Progress {
    pub phase: String,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub error: String,
}
struct Job {
    progress: Progress,
    token: CancellationToken,
}
static JOBS: OnceLock<Mutex<HashMap<String, Job>>> =
    OnceLock::new();
/// Лениво создаёт общий реестр фоновых загрузок.
fn jobs() -> &'static Mutex<HashMap<String, Job>> {
    JOBS.get_or_init(|| Mutex::new(HashMap::new()))
}
/// Публикует снимок прогресса для окна и общей полосы состояния.
fn notify(
    id: &str,
    phase: &str,
    downloaded: u64,
    total: Option<u64>,
    error: String,
) {
    if let Ok(mut jobs) = jobs().lock()
        && let Some(job) = jobs.get_mut(id)
    {
        job.progress = Progress {
            phase: phase.into(),
            downloaded,
            total,
            error,
        };
    }
}
/// Возвращает текущую фазу, объём и ошибку операции.
pub fn progress(id: &str) -> Progress {
    #[cfg(target_os = "android")]
    if let Some(progress) =
        super::android_downloads::progress(id)
    {
        if progress.phase != "installed"
            || model(id).is_ok_and(|spec| {
                installed_path(spec).is_ok()
            })
        {
            return progress;
        }
    }
    if let Ok(jobs) = jobs().lock()
        && let Some(job) = jobs.get(id)
    {
        return job.progress.clone();
    }
    let mut result = Progress::default();
    if let Ok(spec) = model(id) {
        if installed_path(spec).is_ok() {
            result.phase = "installed".into();
        } else if let Ok(root) = super::paths::models_dir()
            && let Ok(metadata) = root
                .join(format!("{}.part", spec.filename))
                .metadata()
        {
            result.phase = "paused".into();
            result.downloaded = metadata.len();
        }
    }
    result
}
/// Запрашивает остановку загрузки с сохранением частичного файла.
pub fn pause(id: &str) {
    if let Ok(jobs) = jobs().lock()
        && let Some(job) = jobs.get(id)
    {
        job.token.cancel();
    }
}
/// Начинает операцию после проверки размера и исключения параллельной записи.
pub fn start(id: &str) -> Result<()> {
    let spec = model(id)?;
    #[cfg(target_os = "android")]
    return super::android_downloads::start(spec);
    #[cfg(not(target_os = "android"))]
    start_native(spec)
}

/// Настольная потоковая загрузка сохраняет прежнюю ручную паузу и Range-продолжение.
#[cfg(not(target_os = "android"))]
fn start_native(spec: Model) -> Result<()> {
    let token = CancellationToken::new();
    {
        let mut jobs = jobs().lock().map_err(|_| {
            anyhow::anyhow!("Ошибка загрузчика")
        })?;
        ensure!(
            !jobs.get(spec.id).is_some_and(|j| [
                "downloading",
                "verifying"
            ]
            .contains(&j.progress.phase.as_str())),
            "Загрузка уже идёт"
        );
        jobs.insert(
            spec.id.into(),
            Job {
                progress: Progress {
                    phase: "downloading".into(),
                    ..Default::default()
                },
                token: token.clone(),
            },
        );
    }
    super::runtime::runtime().spawn(async move {
        let result = download(spec, token.clone()).await;
        if let Err(error) = result {
            let current = progress(spec.id);
            notify(
                spec.id,
                if token.is_cancelled() {
                    "paused"
                } else {
                    "error"
                },
                current.downloaded,
                current.total,
                if token.is_cancelled() {
                    String::new()
                } else {
                    format!("{error:#}")
                },
            );
        }
    });
    Ok(())
}
/// Не допускает одновременной установки одной модели несколькими процессами.
fn lock(root: &Path, spec: Model) -> Result<std::fs::File> {
    std::fs::create_dir_all(root)?;
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join(format!(
            "{}.part.lock",
            spec.filename
        )))?;
    fs2::FileExt::try_lock_exclusive(&lock)
        .context("Модель занята другим процессом")?;
    Ok(lock)
}
/// Отменяет системную Android-загрузку; на ПК оставляет совместимую паузу.
pub fn cancel(id: &str) -> Result<()> {
    #[cfg(target_os = "android")]
    return super::android_downloads::cancel(id);
    #[cfg(not(target_os = "android"))]
    {
        pause(id);
        Ok(())
    }
}
/// Запускает сетевую загрузку и отражает её завершение в реестре.
#[cfg(not(target_os = "android"))]
async fn download(
    spec: Model,
    token: CancellationToken,
) -> Result<()> {
    let root = super::paths::models_dir()?;
    download_to(spec, token, root).await
}
/// Продолжает частичный файл и публикует его только после проверки SHA-256.
#[cfg(any(not(target_os = "android"), test))]
async fn download_to(
    spec: Model,
    token: CancellationToken,
    root: PathBuf,
) -> Result<()> {
    let _lease = lock(&root, spec)?;
    let part = root.join(format!("{}.part", spec.filename));
    let mut offset =
        part.metadata().map(|m| m.len()).unwrap_or(0);
    let (url, expected_digest) =
        super::model_updates::source(spec)?;
    let client = super::http_client::builder()?
        .connect_timeout(std::time::Duration::from_secs(15))
        .build()?;
    let mut request = client
        .get(url)
        .header("Accept-Encoding", "identity");
    if offset > 0 {
        request = request
            .header("Range", format!("bytes={offset}-"));
    }
    let response = tokio::select! { _=token.cancelled()=>anyhow::bail!("Пауза"), response=tokio::time::timeout(std::time::Duration::from_secs(60),request.send())=>response.context("Сервер модели не ответил; загруженная часть сохранена")?.context("Нет соединения; загруженная часть сохранена")? };
    let total;
    if response.status()
        == reqwest::StatusCode::RANGE_NOT_SATISFIABLE
        && offset > 0
    {
        total = Some(offset);
    } else {
        ensure!(
            response.status().is_success(),
            "Сервер модели вернул HTTP {}",
            response.status()
        );
        if response.status()
            == reqwest::StatusCode::PARTIAL_CONTENT
        {
            let range = response
                .headers()
                .get("Content-Range")
                .and_then(|s| s.to_str().ok())
                .context("Не указан диапазон загрузки")?;
            let (start, limit) = range
                .strip_prefix("bytes ")
                .and_then(|s| s.split_once('/'))
                .context("Неверный диапазон загрузки")?;
            let start = start
                .split_once('-')
                .context("Неверное начало диапазона")?
                .0
                .parse::<u64>()?;
            ensure!(
                start == offset,
                "Сервер вернул чужой диапазон"
            );
            total = Some(limit.parse::<u64>()?);
        } else {
            offset = 0;
            total = response.content_length();
        }
        const MAX: u64 = 8 * 1024 * 1024 * 1024;
        ensure!(
            total.is_none_or(|n| n <= MAX),
            "Модель больше 8 ГиБ"
        );
        if let Some(total) = total {
            ensure!(
                fs2::available_space(&root)?
                    > total.saturating_sub(offset)
                        + 64 * 1024 * 1024,
                "Недостаточно места для модели"
            );
        }
        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(offset > 0)
            .truncate(offset == 0)
            .open(&part)
            .await?;
        let mut stream = response.bytes_stream();
        use tokio::io::AsyncWriteExt;
        let mut last = std::time::Instant::now();
        loop {
            let chunk = tokio::select! { _=token.cancelled()=>anyhow::bail!("Пауза"), chunk=tokio::time::timeout(std::time::Duration::from_secs(60),stream.next())=>chunk.context("Соединение прервано. Можно продолжить загрузку")? };
            let Some(chunk) = chunk else {
                break;
            };
            let chunk = chunk?;
            ensure!(
                offset + chunk.len() as u64 <= MAX,
                "Модель больше 8 ГиБ"
            );
            file.write_all(&chunk).await?;
            offset += chunk.len() as u64;
            if last.elapsed().as_millis() > 200 {
                notify(
                    spec.id,
                    "downloading",
                    offset,
                    total,
                    String::new(),
                );
                last = std::time::Instant::now();
            }
        }
        file.sync_all().await?;
    }
    ensure!(
        total.is_none_or(|n| n == offset),
        "Загрузка оборвалась. Продолжите её"
    );
    notify(
        spec.id,
        "verifying",
        offset,
        total,
        String::new(),
    );
    let verified_part = part.clone();
    let verify_token = token.clone();
    let digest = super::runtime::blocking(move || {
        digest_file(&verified_part, &verify_token)
    })
    .await?;
    if digest != expected_digest {
        let _ = std::fs::remove_file(&part);
        anyhow::bail!(
            "SHA-256 не совпадает. Повреждённая модель удалена"
        );
    }
    ensure!(!token.is_cancelled(), "Пауза");
    publish_download(&part, &root.join(spec.filename))?;
    notify(
        spec.id,
        "installed",
        offset,
        total,
        String::new(),
    );
    Ok(())
}
/// Проверяет и публикует файл системной загрузки Android, а не пользовательский импорт.
pub fn import(spec: Model, source: &Path) -> Result<()> {
    let root = super::paths::models_dir()?;
    let _lease = lock(&root, spec)?;
    ensure!(source.is_file(), "Файл модели не найден");
    ensure!(
        fs2::available_space(&root)?
            > source.metadata()?.len() + 64 * 1024 * 1024,
        "Недостаточно места"
    );
    let temporary =
        root.join(format!("{}.importing", spec.filename));
    let result = (|| -> Result<()> {
        std::fs::copy(source, &temporary)?;
        ensure!(
            digest_file(
                &temporary,
                &CancellationToken::new()
            )? == super::model_updates::source(spec)?.1,
            "SHA-256 модели не совпадает"
        );
        publish_download(
            &temporary,
            &root.join(spec.filename),
        )?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    } else {
        let total =
            root.join(spec.filename).metadata()?.len();
        notify(
            spec.id,
            "installed",
            total,
            Some(total),
            String::new(),
        );
    }
    result
}
/// Принимает проверенный импорт; возвращает false, если модель уже установлена.
pub(crate) fn install_staged(
    spec: Model,
    file: tempfile::NamedTempFile,
) -> Result<bool> {
    install_staged_in(
        &super::paths::models_dir()?,
        spec,
        file,
    )
}

fn install_staged_in(
    root: &Path,
    spec: Model,
    file: tempfile::NamedTempFile,
) -> Result<bool> {
    let _lease = lock(root, spec)?;
    if installed_path_in(root, spec).is_ok() {
        return Ok(false);
    }
    let destination = root.join(spec.filename);
    let stamp =
        ImportStamp::new(file.as_file().metadata()?)?;
    let mut metadata =
        tempfile::NamedTempFile::new_in(root)?;
    serde_json::to_writer(&mut metadata, &stamp)?;
    metadata.as_file().sync_all()?;
    // До публикации весов метка не видна как установленная модель.
    metadata
        .persist(import_stamp_path(&destination))
        .map_err(|e| e.error)?;
    if let Err(error) = file.persist_noclobber(&destination)
    {
        clear_import_stamp(&destination);
        return Err(error.error.into());
    }
    notify(
        spec.id,
        "installed",
        stamp.size,
        Some(stamp.size),
        String::new(),
    );
    Ok(true)
}
/// Сохраняет явный выбор установленной локальной модели.
pub fn select(store: &Store, id: &str) -> Result<String> {
    let spec = model(id)?;
    installed_path(spec)?;
    ensure!(
        super::litert::available(),
        "LiteRT не включён в сборку"
    );
    store.with(|db| {
        db.set_setting("chat_model", spec.filename)?;
        db.set_setting("chat_provider", "local")?;
        Ok(())
    })?;
    Ok(spec.name.into())
}
/// Выгружает модель и удаляет только файлы выбранных весов.
pub fn remove(id: &str) -> Result<()> {
    let spec = model(id)?;
    super::litert::unload()?;
    let root = super::paths::models_dir()?;
    let _lease = lock(&root, spec)?;
    remove_model_files(&root, spec)?;
    jobs()
        .lock()
        .map_err(|_| anyhow::anyhow!("Ошибка загрузчика"))?
        .remove(spec.id);
    Ok(())
}

fn remove_model_files(
    root: &Path,
    spec: Model,
) -> Result<()> {
    let destination = root.join(spec.filename);
    if destination.is_file() {
        std::fs::remove_file(&destination)?;
    }
    clear_import_stamp(&destination);
    let part = root.join(format!("{}.part", spec.filename));
    if part.is_file() {
        std::fs::remove_file(part)?;
    }
    let revision = root
        .join(format!("{}.revision.json", spec.filename));
    if revision.is_file() {
        std::fs::remove_file(revision)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn catalog_downloads_pin_the_exact_weight_revision() {
        for spec in MODELS {
            let (commit, file) = spec
                .url
                .split_once("/resolve/")
                .unwrap()
                .1
                .split_once('/')
                .unwrap();
            assert_eq!(commit.len(), 40);
            assert!(
                commit
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit())
            );
            assert_eq!(
                file,
                format!("{}?download=true", spec.filename)
            );
            assert_eq!(spec.sha256.len(), 64);
            assert!(
                spec.sha256
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit())
            );
        }
    }

    #[test]
    fn import_provenance_preserves_existing_weights() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let spec = Model {
            id: "test-import",
            filename: "test-import.litertlm",
            ..MODELS[0]
        };
        let path = root.join(spec.filename);
        let staged = || {
            let mut file =
                tempfile::NamedTempFile::new_in(root)
                    .unwrap();
            file.write_all(b"verified import").unwrap();
            file
        };

        std::fs::write(&path, b"verified download")
            .unwrap();
        assert!(
            !install_staged_in(root, spec, staged())
                .unwrap()
        );
        assert_eq!(
            std::fs::read(&path).unwrap(),
            b"verified download"
        );
        assert!(!import_stamp_path(&path).exists());

        remove_model_files(root, spec).unwrap();
        assert!(installed_path_in(root, spec).is_err());
        assert!(
            install_staged_in(root, spec, staged())
                .unwrap()
        );
        assert_eq!(
            installed_path_in(root, spec).unwrap(),
            path
        );
        assert!(imported_file(&path).unwrap());
        assert!(
            !install_staged_in(root, spec, staged())
                .unwrap()
        );
        assert!(imported_file(&path).unwrap());
        // Веса, метка и файл блокировки; временной копии нет.
        assert_eq!(
            std::fs::read_dir(root).unwrap().count(),
            3
        );

        assert!(
            publish_download(
                &root.join("missing.part"),
                &path
            )
            .is_err()
        );
        assert!(imported_file(&path).unwrap());
        let download = staged();
        publish_download(download.path(), &path).unwrap();
        assert!(!import_stamp_path(&path).exists());
        assert_eq!(
            installed_path_in(root, spec).unwrap(),
            path
        );

        remove_model_files(root, spec).unwrap();
        assert!(
            install_staged_in(root, spec, staged())
                .unwrap()
        );
        remove_model_files(root, spec).unwrap();
        assert!(installed_path_in(root, spec).is_err());
        assert!(!import_stamp_path(&path).exists());
    }

    /// Проверяет Range-продолжение и SHA-256 до публикации файла.
    #[tokio::test]
    async fn resume_checks_range_and_hash_before_publishing()
     {
        let directory = tempfile::tempdir().unwrap();
        let payload = b"verified-model-payload";
        let server =
            tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .unwrap();
        let address = server.local_addr().unwrap();
        let worker = tokio::spawn(async move {
            let (mut stream, _) =
                server.accept().await.unwrap();
            let mut header = Vec::new();
            let mut bytes = [0; 1024];
            while !header
                .windows(4)
                .any(|w| w == b"\r\n\r\n")
            {
                let n =
                    stream.read(&mut bytes).await.unwrap();
                assert!(n > 0);
                header.extend_from_slice(&bytes[..n]);
            }
            assert!(
                String::from_utf8_lossy(&header)
                    .to_lowercase()
                    .contains("range: bytes=8-")
            );
            let tail = &payload[8..];
            let response = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 8-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload.len() - 1,
                payload.len(),
                tail.len()
            );
            stream
                .write_all(response.as_bytes())
                .await
                .unwrap();
            stream.write_all(tail).await.unwrap();
        });
        let spec = Model {
            id: "test-resume",
            name: "test",
            filename: "test.litertlm",
            size: "test",
            url: Box::leak(
                format!("http://{address}/model")
                    .into_boxed_str(),
            ),
            sha256: Box::leak(
                hex::encode(Sha256::digest(payload))
                    .into_boxed_str(),
            ),
        };
        std::fs::write(
            directory.path().join("test.litertlm.part"),
            &payload[..8],
        )
        .unwrap();
        download_to(
            spec,
            CancellationToken::new(),
            directory.path().into(),
        )
        .await
        .unwrap();
        worker.await.unwrap();
        assert_eq!(
            std::fs::read(
                directory.path().join("test.litertlm")
            )
            .unwrap(),
            payload
        );
        assert!(
            !directory
                .path()
                .join("test.litertlm.part")
                .exists()
        );
    }
    /// Запрещает выбор недокачанных или повреждённых весов.
    #[tokio::test]
    async fn incomplete_or_corrupt_download_cannot_be_selected()
     {
        // При повреждённом обновлении прежние рабочие веса должны сохраниться.
        for preserve_existing in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let payload = b"bad model";
            let listener = tokio::net::TcpListener::bind(
                "127.0.0.1:0",
            )
            .await
            .unwrap();
            let address = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let (mut stream, _) =
                    listener.accept().await.unwrap();
                let mut bytes = [0; 2048];
                let _ = stream.read(&mut bytes).await;
                stream
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        payload.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
                stream.write_all(payload).await.unwrap();
            });
            let spec = Model {
                id: "test-corrupt",
                name: "test",
                filename: "test.litertlm",
                size: "test",
                url: Box::leak(
                    format!("http://{address}/model")
                        .into_boxed_str(),
                ),
                sha256: "0000000000000000000000000000000000000000000000000000000000000000",
            };
            if preserve_existing {
                std::fs::write(
                    directory.path().join(spec.filename),
                    b"previous verified model",
                )
                .unwrap();
            }
            assert!(
                download_to(
                    spec,
                    CancellationToken::new(),
                    directory.path().into()
                )
                .await
                .unwrap_err()
                .to_string()
                .contains("SHA-256")
            );
            server.await.unwrap();
            if preserve_existing {
                assert_eq!(
                    std::fs::read(
                        directory
                            .path()
                            .join(spec.filename)
                    )
                    .unwrap(),
                    b"previous verified model"
                );
            } else {
                assert!(
                    !directory
                        .path()
                        .join(spec.filename)
                        .exists()
                );
            }
            assert!(
                !directory
                    .path()
                    .join("test.litertlm.part")
                    .exists()
            );
        }
    }
}
