// Описание: Конфигурация API, сохранённые модели, пресеты и проверка хостов.
use super::image_generation;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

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

/// Определяет адрес сервиса для текущего запроса.
pub fn endpoint(config: &ApiConfig) -> String {
    if super::codex_auth::is_codex_url(&config.url) {
        return super::codex_auth::CODEX_RESPONSES_URL
            .to_owned();
    }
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
