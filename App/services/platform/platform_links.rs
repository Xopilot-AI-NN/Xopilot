// Описание: Открываем проверенные HTTPS/локальные ссылки в системном браузере.
use anyhow::{Result, ensure};
fn browser_url(input: &str) -> Result<reqwest::Url> {
    ensure!(
        !input.chars().any(char::is_control),
        "Недопустимая ссылка"
    );
    let parsed = reqwest::Url::parse(input)?;
    ensure!(
        parsed.has_host()
            && parsed.username().is_empty()
            && parsed.password().is_none(),
        "Ссылка не должна содержать данные входа"
    );
    ensure!(
        parsed.scheme() == "https"
            || (parsed.scheme() == "http"
                && matches!(
                    parsed.host_str(),
                    Some(
                        "127.0.0.1" | "localhost" | "[::1]"
                    )
                )),
        "Недопустимая ссылка"
    );
    Ok(parsed)
}

/// Передаём системе именно тот URL, который прошёл проверку.
pub fn open(url: &str) -> Result<()> {
    let parsed = browser_url(url)?;
    let url = parsed.as_str();
    #[cfg(target_os = "android")]
    {
        super::android::open_url(url)?;
    }
    #[cfg(target_os = "linux")]
    {
        let mut child =
            super::external_editor::desktop_command(
                std::path::Path::new("/usr/bin/xdg-open"),
                &[url.into()],
                |key| std::env::var_os(key),
            )?
            .spawn()?;
        super::runtime::runtime().spawn_blocking(move || {
            match child.wait() {
                Ok(status) if status.success() => {}
                Ok(status) => tracing::warn!(%status, "Browser launcher failed"),
                Err(error) => tracing::warn!(%error, "Cannot wait for browser launcher"),
            }
        });
    }
    #[cfg(target_os = "windows")]
    {
        use windows::{
            Win32::UI::{
                Shell::ShellExecuteW,
                WindowsAndMessaging::SW_SHOWNORMAL,
            },
            core::{PCWSTR, w},
        };
        let wide: Vec<u16> =
            url.encode_utf16().chain([0]).collect();
        // SAFETY: the validated URL stays NUL-terminated through the call.
        let result = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        ensure!(
            result.0 as isize > 32,
            "Не удалось открыть браузер"
        );
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/open")
            .arg(url)
            .spawn()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_and_local_preview_urls() {
        for input in [
            "https://example.org/help",
            "http://127.0.0.1:5173/",
            "http://[::1]:8000/",
            "http://localhost/",
        ] {
            assert!(browser_url(input).is_ok());
        }
        for input in [
            "file:///tmp/index.html",
            "http://example.org",
            "https://user:pass@example.org",
            "https://example.org/\n",
            "javascript:void(0)",
        ] {
            assert!(browser_url(input).is_err());
        }
    }
}
