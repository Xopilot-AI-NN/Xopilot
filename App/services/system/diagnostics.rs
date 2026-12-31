// Описание: Диагностический отчёт с журналом приложения, без переписок и секретов.
use anyhow::{Context, Result};
use serde_json::json;
use std::{
    io::{Cursor, Write},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

const ARCHIVE_NAME: &str = "xopilot-support.zip";
const SUPPORT: &str = "support@xopilot.by";
const SUBJECT: &str = "Обращение в поддержку Xopilot";
const MAX_CURRENT_LOG_BYTES: usize = 256 * 1024;
const MAX_PREVIOUS_LOG_BYTES: usize = 128 * 1024;

/// Формирует технический снимок. Содержимое переписок, ключи и пароли не читаются.
pub fn snapshot() -> serde_json::Value {
    snapshot_with_model(None)
}

fn snapshot_with_model(
    active_model: Option<(String, bool)>,
) -> serde_json::Value {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let data_dir_exists = super::paths::app_data_dir()
        .map(|path| path.exists())
        .unwrap_or(false);
    let active_model_json =
        active_model.map(|(label, is_local)| {
            json!({
                "label": super::app_log::sanitize(&label),
                "local": is_local,
            })
        });
    json!({
        "application": "Xopilot",
        "version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "architecture": std::env::consts::ARCH,
        "format_version": 2,
        "timestamp_unix": ts,
        "uptime_secs": super::app_log::uptime_secs(),
        "litert_bundled": super::litert::available(),
        "build": {
            "debug": cfg!(debug_assertions),
            "desktop": cfg!(feature = "desktop"),
            "mobile": cfg!(feature = "mobile"),
            "dev_test": cfg!(feature = "dev-test"),
            "pid": std::process::id(),
        },
        "storage": {
            "data_dir_exists": data_dir_exists,
            "log_file_bytes": super::app_log::current_log_bytes(),
            "log_entries_in_memory": super::app_log::memory_entry_count(),
        },
        "active_model": active_model_json,
        "last_error": super::app_log::last_error(),
    })
}

fn archive(
    active_model: Option<(String, bool)>,
) -> Result<Vec<u8>> {
    let mut archive =
        zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();

    let current_log = super::app_log::read_current_tail(
        MAX_CURRENT_LOG_BYTES,
    );
    let previous_log = super::app_log::read_previous_tail(
        MAX_PREVIOUS_LOG_BYTES,
    );
    let mut log_files = Vec::new();
    if !current_log.is_empty() {
        log_files.push("logs/xopilot.log");
    }
    if previous_log.is_some() {
        log_files.push("logs/xopilot.old.log");
    }

    let mut snap = snapshot_with_model(active_model);
    if let Some(obj) = snap.as_object_mut() {
        obj.insert(
            "included_logs".to_owned(),
            json!(log_files),
        );
    }

    archive.start_file("diagnostics.json", options)?;
    archive
        .write_all(&serde_json::to_vec_pretty(&snap)?)?;

    if !current_log.is_empty() {
        archive.start_file("logs/xopilot.log", options)?;
        archive.write_all(&current_log)?;
    }
    if let Some(prev) = previous_log {
        archive
            .start_file("logs/xopilot.old.log", options)?;
        archive.write_all(&prev)?;
    }

    archive.start_file("README.txt", options)?;
    archive.write_all(
        "Диагностический архив Xopilot.\nСодержит diagnostics.json и обезличенный хвост журнала приложения (logs/).\nПереписки, API-ключи и пароли не включаются.\n"
            .as_bytes(),
    )?;

    Ok(archive.finish()?.into_inner())
}

fn body(nick: &str) -> String {
    format!(
        "Ник: {nick}\nПричина обращения:\nЧто ожидалось:\nЧто произошло:\nШаги воспроизведения:\n1.\n2.\n\nДиагностика Xopilot приложена. Перед отправкой можно просмотреть вложение и дополнить письмо."
    )
}

#[cfg(target_os = "windows")]
fn encode_mailto_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'~' => {
                out.push(byte as char);
            }
            b'\n' => out.push_str("%0D%0A"),
            b'\r' => {}
            _ => {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    out
}

/// Сохраняет архив перед открытием редактора почты. Android возвращает выбранное место через SAF.
pub(crate) fn save_and_compose(
    store: &super::db::Store,
) -> Result<Option<PathBuf>> {
    super::app_log::record(
        "INFO",
        "diagnostics",
        "Generating support archive",
    );
    let active_model = super::generation::label(store).ok();
    let bytes = archive(active_model)?;
    let local = super::profile::read(store)?;
    let account = super::cloud_account::state(store)?;
    let nick = account
        .as_ref()
        .and_then(|account| account["username"].as_str())
        .or_else(|| local["name"].as_str())
        .filter(|name| *name != "Пользователь")
        .unwrap_or("");
    let body = body(nick);
    if cfg!(feature = "dev-test") {
        let output = super::paths::app_data_dir()?
            .join("exports")
            .join(ARCHIVE_NAME);
        write_atomic(&output, &bytes)?;
        return Ok(Some(output));
    }

    #[cfg(target_os = "android")]
    {
        super::android::save_support_archive(
            &bytes, SUPPORT, SUBJECT, &body,
        )?;
        Ok(None)
    }
    #[cfg(not(target_os = "android"))]
    {
        let root = super::exports::export_dir()
            .context("Не найдена папка «Документы»")?;
        let path = root.join(ARCHIVE_NAME);
        write_atomic(&path, &bytes)?;
        super::app_log::record(
            "INFO",
            "diagnostics",
            &format!(
                "Saved support archive ({} bytes) as {ARCHIVE_NAME}",
                bytes.len()
            ),
        );
        if let Err(error) = open_draft(&path, &body) {
            super::app_log::record(
                "WARN",
                "diagnostics.mail",
                &format!(
                    "Failed to open mail client directly: {error:#}"
                ),
            );
            reveal_in_file_manager(&path);
            let draft = root.join("xopilot-support.eml");
            let result = draft_message(&body, &bytes)
                .and_then(|message| {
                    write_atomic(&draft, &message)
                });
            result.with_context(|| {
                format!(
                    "Диагностика сохранена в {}. Почтовый клиент недоступен: {error:#}",
                    path.display()
                )
            })?;
            return Err(error.context(format!(
                "Диагностика сохранена в {}. Черновик с вложением сохранён в {}",
                path.display(),
                draft.display()
            )));
        }
        Ok(Some(path))
    }
}

#[cfg(not(target_os = "android"))]
fn reveal_in_file_manager(path: &std::path::Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer.exe")
            .arg(format!("/select,{}", path.display()))
            .spawn();
    }
    #[cfg(not(target_os = "windows"))]
    let _ = path;
}

fn write_atomic(
    output: &std::path::Path,
    bytes: &[u8],
) -> Result<()> {
    let root = output
        .parent()
        .context("Нет родительской папки")?;
    std::fs::create_dir_all(root)?;
    let mut temporary =
        tempfile::NamedTempFile::new_in(root)?;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    temporary
        .persist(output)
        .map_err(|error| error.error)?;
    Ok(())
}

#[cfg(not(target_os = "android"))]
fn draft_message(
    body: &str,
    archive: &[u8],
) -> Result<Vec<u8>> {
    use base64::{Engine, prelude::BASE64_STANDARD};
    let mut message = Vec::new();
    let subject = BASE64_STANDARD.encode(SUBJECT);
    let boundary = uuid::Uuid::new_v4();
    write!(
        message,
        "To: {SUPPORT}\r\nSubject: =?UTF-8?B?{subject}?=\r\nX-Unsent: 1\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"{boundary}\"\r\n\r\n"
    )?;
    for (headers, content) in [
        (
            "Content-Type: text/plain; charset=UTF-8"
                .to_owned(),
            body.replace('\n', "\r\n").into_bytes(),
        ),
        (
            format!(
                "Content-Type: application/zip\r\nContent-Disposition: attachment; filename=\"{ARCHIVE_NAME}\""
            ),
            archive.to_vec(),
        ),
    ] {
        write!(
            message,
            "--{boundary}\r\n{headers}\r\nContent-Transfer-Encoding: base64\r\n\r\n"
        )?;
        for line in BASE64_STANDARD
            .encode(content)
            .as_bytes()
            .chunks(76)
        {
            message.write_all(line)?;
            message.write_all(b"\r\n")?;
        }
    }
    write!(message, "--{boundary}--\r\n")?;
    Ok(message)
}

#[cfg(target_os = "linux")]
fn open_draft(
    path: &std::path::Path,
    body: &str,
) -> Result<()> {
    let result = std::process::Command::new("xdg-email")
        .args([
            "--utf8",
            "--subject",
            SUBJECT,
            "--body",
            body,
            "--attach",
        ])
        .arg(path)
        .arg(SUPPORT)
        .status()
        .context("Не удалось открыть почтовый клиент")?;
    anyhow::ensure!(
        result.success(),
        "Почтовый клиент не открыл окно письма"
    );
    Ok(())
}

#[cfg(target_os = "windows")]
fn open_draft(
    path: &std::path::Path,
    body: &str,
) -> Result<()> {
    match open_draft_mapi(path, body) {
        Ok(()) => Ok(()),
        Err(mapi_err) => {
            super::app_log::record(
                "WARN",
                "diagnostics.mail",
                &format!(
                    "MAPI compose unavailable, falling back to mailto: {mapi_err:#}"
                ),
            );
            let fallback_body = format!(
                "{body}\n\n(Вложите файл вручную: {})",
                path.display()
            );
            let mailto = format!(
                "mailto:{SUPPORT}?subject={}&body={}",
                encode_mailto_component(SUBJECT),
                encode_mailto_component(&fallback_body),
            );
            let spawned =
                std::process::Command::new("rundll32")
                    .args([
                        "url.dll,FileProtocolHandler",
                        &mailto,
                    ])
                    .spawn()
                    .context(
                        "Не удалось открыть mailto-ссылку",
                    )?;
            let _ = spawned;
            reveal_in_file_manager(path);
            Ok(())
        }
    }
}

#[cfg(target_os = "windows")]
fn open_draft_mapi(
    path: &std::path::Path,
    body: &str,
) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::System::Mapi::{
        MAPI_DIALOG, MAPI_E_USER_ABORT, MAPI_LOGON_UI,
        MAPI_TO, MapiFileDescW, MapiMessageW,
        MapiRecipDescW, SUCCESS_SUCCESS,
    };
    use windows::core::PWSTR;
    let mut subject: Vec<_> =
        SUBJECT.encode_utf16().chain([0]).collect();
    let mut body: Vec<_> = body
        .replace('\n', "\r\n")
        .encode_utf16()
        .chain([0])
        .collect();
    let mut address: Vec<_> = format!("SMTP:{SUPPORT}")
        .encode_utf16()
        .chain([0])
        .collect();
    let mut file: Vec<_> =
        path.as_os_str().encode_wide().chain([0]).collect();
    let mut name: Vec<_> =
        ARCHIVE_NAME.encode_utf16().chain([0]).collect();
    let mut recipient = MapiRecipDescW {
        ulRecipClass: MAPI_TO,
        lpszAddress: PWSTR(address.as_mut_ptr()),
        ..Default::default()
    };
    let mut attachment = MapiFileDescW {
        nPosition: u32::MAX,
        lpszPathName: PWSTR(file.as_mut_ptr()),
        lpszFileName: PWSTR(name.as_mut_ptr()),
        ..Default::default()
    };
    let message = MapiMessageW {
        lpszSubject: PWSTR(subject.as_mut_ptr()),
        lpszNoteText: PWSTR(body.as_mut_ptr()),
        nRecipCount: 1,
        lpRecips: &mut recipient,
        nFileCount: 1,
        lpFiles: &mut attachment,
        ..Default::default()
    };

    // Load MAPI from System32 and keep all UTF-16 buffers alive through the compose dialog.
    unsafe {
        let mapi = libloading::os::windows::Library::load_with_flags(
            "MAPI32.dll",
            libloading::os::windows::LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
        .context("Системный интерфейс MAPI недоступен")?;
        let send =
            mapi.get::<unsafe extern "system" fn(
                usize,
                usize,
                *const MapiMessageW,
                u32,
                u32,
            )
                -> u32>(b"MAPISendMailW\0")?;
        let result = send(
            0,
            0,
            &message,
            MAPI_DIALOG | MAPI_LOGON_UI,
            0,
        );
        anyhow::ensure!(
            matches!(
                result,
                SUCCESS_SUCCESS | MAPI_E_USER_ABORT
            ),
            "Почтовый клиент вернул MAPI {result}"
        );
    }
    Ok(())
}

#[cfg(not(any(
    target_os = "android",
    target_os = "linux",
    target_os = "windows"
)))]
fn open_draft(_: &std::path::Path, _: &str) -> Result<()> {
    anyhow::bail!(
        "Почтовый клиент не подключён на этой платформе"
    )
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use super::*;
    use base64::{Engine, prelude::BASE64_STANDARD};

    #[test]
    fn support_draft_contains_template_and_the_actual_zip()
    {
        super::super::app_log::record(
            "INFO",
            "tests",
            "diagnostic archive smoke entry",
        );
        let bytes =
            archive(Some(("test-model".to_owned(), true)))
                .unwrap();
        let mut zip =
            zip::ZipArchive::new(Cursor::new(&bytes))
                .unwrap();
        let names: Vec<String> = (0..zip.len())
            .map(|i| {
                zip.by_index(i)
                    .unwrap()
                    .name()
                    .unwrap()
                    .into_owned()
            })
            .collect();
        assert!(
            names.contains(&"diagnostics.json".to_owned())
        );
        assert!(
            names.contains(&"logs/xopilot.log".to_owned())
        );
        assert!(names.contains(&"README.txt".to_owned()));

        let body = body("Имя");
        let draft = String::from_utf8(
            draft_message(&body, &bytes).unwrap(),
        )
        .unwrap();
        assert!(
            draft.contains("To: support@xopilot.by\r\n")
        );
        assert!(draft.contains("X-Unsent: 1\r\n"));
        assert!(
            draft.contains(
                "filename=\"xopilot-support.zip\""
            )
        );
        for expected in
            [body.replace('\n', "\r\n").into_bytes(), bytes]
        {
            let encoded = BASE64_STANDARD.encode(expected);
            assert!(encoded.as_bytes().chunks(76).all(
                |line| draft.contains(
                    std::str::from_utf8(line).unwrap()
                )
            ));
        }
    }
}
