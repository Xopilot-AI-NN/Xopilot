#[cfg(target_os = "linux")]
use anyhow::Context;
use anyhow::{Result, ensure};
use reqwest::Url;
use std::{net::IpAddr, path::Path};

pub(super) const MAX_BYTES: usize =
    crate::services::attachments::MAX_FILE_BYTES as usize;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Format {
    Mp3,
    Wav,
    Ogg,
    Flac,
    M4a,
    Mp4,
    Webm,
}

impl Format {
    pub(super) fn from_name(name: &str) -> Option<Self> {
        let ext = Path::new(name)
            .extension()?
            .to_str()?
            .to_ascii_lowercase();
        Some(match ext.as_str() {
            "mp3" => Self::Mp3,
            "wav" => Self::Wav,
            "ogg" | "oga" | "opus" => Self::Ogg,
            "flac" => Self::Flac,
            "m4a" => Self::M4a,
            "mp4" | "m4v" => Self::Mp4,
            "webm" => Self::Webm,
            _ => return None,
        })
    }

    pub(super) fn mime(self) -> &'static str {
        match self {
            Self::Mp3 => "audio/mpeg",
            Self::Wav => "audio/wav",
            Self::Ogg => "audio/ogg",
            Self::Flac => "audio/flac",
            Self::M4a => "audio/mp4",
            Self::Mp4 => "video/mp4",
            Self::Webm => "video/webm",
        }
    }

    #[cfg(all(target_os = "linux", feature = "desktop"))]
    pub(super) fn video(self) -> bool {
        matches!(self, Self::Mp4 | Self::Webm)
    }

    fn accepts_mime(self, header: &str) -> bool {
        let mime = header
            .split(';')
            .next()
            .unwrap_or_default()
            .trim();
        mime.eq_ignore_ascii_case(self.mime())
            || match self {
                Self::Wav => ["audio/x-wav", "audio/wave"]
                    .iter()
                    .any(|alias| {
                        mime.eq_ignore_ascii_case(alias)
                    }),
                Self::Flac => mime
                    .eq_ignore_ascii_case("audio/x-flac"),
                Self::M4a => {
                    mime.eq_ignore_ascii_case("audio/x-m4a")
                }
                Self::Ogg => mime.eq_ignore_ascii_case(
                    "application/ogg",
                ),
                _ => false,
            }
    }

    fn matches_bytes(self, bytes: &[u8]) -> bool {
        match self {
            Self::Mp3 => {
                (bytes.starts_with(b"ID3")
                    && bytes.len() > 10)
                    || matches!(bytes, [0xff, b, c, _, ..] if b & 0xe6 == 0xe2 && c & 0xf0 != 0xf0 && c & 0x0c != 0x0c)
            }
            Self::Wav => {
                bytes.starts_with(b"RIFF")
                    && bytes.get(8..12) == Some(b"WAVE")
            }
            Self::Ogg => {
                bytes.starts_with(b"OggS\0")
                    && bytes.get(26).is_some_and(|count| {
                        bytes
                            .get(27 + usize::from(*count)..)
                            .is_some_and(|packet| {
                                packet.starts_with(
                                    b"OpusHead",
                                ) || packet.starts_with(
                                    b"\x01vorbis",
                                ) || packet.starts_with(
                                    b"\x7fFLAC",
                                )
                            })
                    })
            }
            Self::Flac => {
                bytes.starts_with(b"fLaC")
                    && bytes.len() > 8
            }
            Self::M4a | Self::Mp4 => {
                bytes.get(..16).is_some_and(|header| {
                    let size = u32::from_be_bytes(
                        header[..4].try_into().unwrap(),
                    )
                        as usize;
                    size >= 16
                        && size <= bytes.len()
                        && &header[4..8] == b"ftyp"
                })
            }
            Self::Webm => {
                bytes.starts_with(b"\x1a\x45\xdf\xa3")
                    && bytes[..bytes.len().min(64)]
                        .windows(7)
                        .any(|window| {
                            window == b"\x42\x82\x84webm"
                        })
            }
        }
    }

    fn check_bytes(self, bytes: &[u8]) -> Result<()> {
        ensure!(
            bytes.len() <= MAX_BYTES,
            "Медиа превышает 32 МиБ"
        );
        ensure!(
            self.matches_bytes(bytes),
            "Содержимое не похоже на ожидаемый аудио- или видеофайл"
        );
        Ok(())
    }
}

pub(super) fn direct_https(
    raw: &str,
) -> Option<(Url, Format)> {
    let authority = raw
        .strip_prefix("https://")?
        .split(['/', '?', '#'])
        .next()?;
    let domain =
        authority.strip_suffix(":443").unwrap_or(authority);
    if !domain.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.bytes().all(|b| {
                b.is_ascii_alphanumeric() || b == b'-'
            })
    }) || raw.contains(['\\', '#'])
        || raw
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    let host = url.domain()?;
    if url.port().is_some()
        || !host.contains('.')
        || host.ends_with('.')
        || [
            ".localhost",
            ".local",
            ".internal",
            ".home.arpa",
        ]
        .iter()
        .any(|suffix| host.ends_with(suffix))
    {
        return None;
    }
    let format =
        Format::from_name(url.path().rsplit('/').next()?)?;
    Some((url, format))
}

pub(super) fn markdown_media(
    text: &str,
) -> Vec<(Url, Format)> {
    use pulldown_cmark::{Event, Parser, Tag};
    let mut seen = std::collections::HashSet::new();
    Parser::new_ext(
        text,
        crate::services::code_blocks::MARKDOWN_OPTIONS,
    )
    .filter_map(|event| match event {
        Event::Start(Tag::Link { dest_url, .. }) => {
            direct_https(&dest_url)
        }
        _ => None,
    })
    .filter(|(url, _)| seen.insert(url.clone()))
    .take(8)
    .collect()
}

fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => !matches!(
            ip.octets(),
            [0 | 10 | 127 | 224..=255, ..]
                | [100, 64..=127, ..]
                | [169, 254, ..]
                | [172, 16..=31, ..]
                | [192, 0, 0 | 2, _]
                | [192, 88, 99, _]
                | [192, 168, ..]
                | [198, 18 | 19, ..]
                | [198, 51, 100, _]
                | [203, 0, 113, _]
        ),
        IpAddr::V6(ip) => {
            matches!(ip.segments(), [0x2000..=0x3fff, ..])
                && !matches!(
                    ip.segments(),
                    [0x2001, 0..=0x01ff | 0x0db8, ..]
                        | [0x2002 | 0x3fff, ..]
                )
        }
    }
}

#[cfg(all(target_os = "linux", feature = "desktop"))]
pub(super) async fn download(
    url: Url,
    format: Format,
) -> Result<Vec<u8>> {
    use reqwest::{
        Client, StatusCode, header, redirect::Policy,
    };
    use std::time::Duration;

    let host = url.domain().context("Нет домена медиа")?;
    let addresses: Vec<_> = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::net::lookup_host((host, 443)),
    )
    .await
    .context("Истекло время проверки адреса медиа")?
    .context("Не удалось определить адрес медиа")?
    .collect();
    ensure!(
        !addresses.is_empty()
            && addresses
                .iter()
                .all(|address| public_ip(address.ip())),
        "Медиа недоступно: разрешены только публичные адреса"
    );
    // Connect only to the addresses we vetted, with normal TLS hostname verification.
    let client = Client::builder()
        .no_proxy()
        .https_only(true)
        .redirect(Policy::none())
        .resolve_to_addrs(host, &addresses)
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(30))
        .build()
        .context("Не удалось настроить загрузку медиа")?;
    let response = client
        .get(url)
        .header(header::ACCEPT_ENCODING, "identity")
        .send()
        .await
        .map_err(|error| error.without_url())
        .context("Не удалось загрузить медиа по HTTPS")?;
    ensure!(
        response.status() == StatusCode::OK,
        "Сервер медиа вернул HTTP {} (перенаправления не поддерживаются)",
        response.status().as_u16()
    );
    ensure!(
        response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|mime| format.accepts_mime(mime)),
        "Сервер не вернул ожидаемый тип медиа"
    );
    ensure!(response.content_length().is_none_or(|length| length <= MAX_BYTES as u64), "Медиа превышает 32 МиБ");
    let mut response = response;
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| error.without_url())
        .context("Загрузка медиа прервалась")?
    {
        ensure!(
            chunk.len() <= MAX_BYTES - bytes.len(),
            "Медиа превышает 32 МиБ"
        );
        bytes.extend_from_slice(&chunk);
    }
    format.check_bytes(&bytes)?;
    Ok(bytes)
}

#[cfg(target_os = "linux")]
pub(super) fn read_local(
    root: &Path,
    name: &str,
    path: &Path,
    format: Format,
) -> Result<Vec<u8>> {
    use std::path::Component;
    use std::{
        ffi::CString,
        fs::{File, OpenOptions},
        io::Read,
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::{
                ffi::OsStrExt,
                fs::{MetadataExt, OpenOptionsExt},
            },
        },
    };

    fn child(
        parent: &File,
        name: &std::ffi::OsStr,
        flags: i32,
    ) -> Result<File> {
        let name = CString::new(name.as_bytes())?;
        // Each component is opened relative to its already verified directory descriptor.
        let fd = unsafe {
            libc::openat(
                parent.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY
                    | libc::O_NOFOLLOW
                    | libc::O_CLOEXEC
                    | flags,
            )
        };
        if fd < 0 {
            return Err(std::io::Error::last_os_error())
                .context(
                    "Сохранённое вложение недоступно",
                );
        }
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    let relative = path
        .strip_prefix(root)
        .context("Вложение вне каталога материалов")?;
    let components: Vec<_> =
        relative.components().collect();
    let [Component::Normal(id), Component::Normal(file)] =
        components.as_slice()
    else {
        anyhow::bail!("Недопустимый путь вложения");
    };
    ensure!(
        path == root.join(id).join(file)
            && id
                .to_str()
                .and_then(|value| uuid::Uuid::parse_str(
                    value
                )
                .ok())
                .is_some_and(
                    |uuid| uuid.get_version_num() == 4
                )
            && *file == std::ffi::OsStr::new(name)
            && Format::from_name(name) == Some(format),
        "Недопустимый путь вложения"
    );
    let root = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
        .open(root)
        .context("Каталог материалов недоступен")?;
    let directory = child(&root, id, libc::O_DIRECTORY)?;
    let file = child(&directory, file, libc::O_NONBLOCK)?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file() && metadata.nlink() == 1,
        "Вложение не является обычным сохранённым файлом"
    );
    ensure!(
        metadata.len() <= MAX_BYTES as u64,
        "Медиа превышает 32 МиБ"
    );
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .context("Не удалось прочитать вложение")?;
    format.check_bytes(&bytes)?;
    Ok(bytes)
}

#[cfg(test)]
#[path = "chat_media_tests.rs"]
mod tests;
