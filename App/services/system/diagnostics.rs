// Описание: Диагностический отчёт по запросу пользователя без переписок и секретов.
use anyhow::{Context, Result};
use serde_json::json;
use std::{
    io::{Cursor, Write},
    path::PathBuf,
};

const ARCHIVE_NAME: &str = "xopilot-support.zip";
const SUPPORT: &str = "support@xopilot.by";
const SUBJECT: &str = "Обращение в поддержку Xopilot";

/// Формирует технический снимок. Содержимое БД, пути пользователя и ключи не читаются.
pub fn snapshot() -> serde_json::Value {
    json!({
        "application": "Xopilot",
        "version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "architecture": std::env::consts::ARCH,
        "litert_bundled": super::litert::available(),
        "format_version": 1
    })
}

fn archive() -> Result<Vec<u8>> {
    let mut archive =
        zip::ZipWriter::new(Cursor::new(Vec::new()));
    archive.start_file(
        "diagnostics.json",
        zip::write::SimpleFileOptions::default(),
    )?;
    archive.write_all(&serde_json::to_vec_pretty(
        &snapshot(),
    )?)?;
    Ok(archive.finish()?.into_inner())
}

fn body(nick: &str) -> String {
    format!(
        "Ник: {nick}\nПричина обращения:\nЧто ожидалось:\nЧто произошло:\nШаги воспроизведения:\n1.\n2.\n\nДиагностика Xopilot приложена. Перед отправкой можно просмотреть вложение и дополнить письмо."
    )
}

/// Сохраняет архив перед открытием редактора почты. Android возвращает выбранное место через SAF.
pub(crate) fn save_and_compose(
    store: &super::db::Store,
) -> Result<Option<PathBuf>> {
    let bytes = archive()?;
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
        let root = dirs::document_dir()
            .or_else(|| {
                dirs::home_dir()
                    .map(|home| home.join("Documents"))
            })
            .context("Не найдена папка «Документы»")?;
        let path = root.join(ARCHIVE_NAME);
        write_atomic(&path, &bytes)?;
        if let Err(error) = open_draft(&path, &body) {
            let draft = root.join("xopilot-support.eml");
            let result = draft_message(&body, &bytes)
                .and_then(|message| {
                    write_atomic(&draft, &message)
                });
            result.with_context(|| format!("Диагностика сохранена в {}. Почтовый клиент недоступен: {error:#}", path.display()))?;
            return Err(error.context(format!("Диагностика сохранена в {}. Черновик с вложением сохранён в {}", path.display(), draft.display())));
        }
        Ok(Some(path))
    }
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
        ).context("Системный интерфейс MAPI недоступен")?;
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
        let bytes = archive().unwrap();
        let mut zip =
            zip::ZipArchive::new(Cursor::new(&bytes))
                .unwrap();
        assert_eq!(zip.len(), 1);
        assert_eq!(
            zip.by_index(0).unwrap().name().unwrap(),
            "diagnostics.json"
        );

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
