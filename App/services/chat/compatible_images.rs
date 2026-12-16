use super::{
    super::super::db::Store, GeneratedPng, client_builder,
    decode_result, send, validate_prompt,
};
use anyhow::{Context, Result, bail, ensure};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use std::{
    net::{IpAddr, SocketAddr},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

#[cfg_attr(not(test), allow(dead_code))]
const KEY: &str = "explicit_images_api_v1";

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct CompatibleConfig {
    pub url: String,
    pub model: String,
    pub key: String,
}

impl CompatibleConfig {
    pub(crate) fn checked(self) -> Result<Self> {
        let raw = self.url.trim();
        ensure!(
            raw.len() <= 1024,
            "Адрес Images API слишком длинный"
        );
        let url = Url::parse(raw).map_err(|_| {
            anyhow::anyhow!(
                "Введите базовый HTTPS-адрес Images API"
            )
        })?;
        let public_domain =
            url.domain().is_some_and(|host| {
                host.contains('.')
                    && !host.ends_with('.')
                    && ![
                        ".localhost",
                        ".local",
                        ".internal",
                        ".localdomain",
                        ".home.arpa",
                    ]
                    .iter()
                    .any(|suffix| host.ends_with(suffix))
            });
        ensure!(
            url.scheme() == "https"
                && public_domain
                && url.port().is_none()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "Для Images API нужен публичный домен HTTPS на порту 443, без логина, параметров и фрагмента"
        );
        let path = url.path().trim_end_matches('/');
        ensure!(
            !path.ends_with("/images/generations")
                && path
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric()
                        || b"/._~-".contains(&b)),
            "Введите базовый адрес API без /images/generations"
        );
        let model = self.model.trim();
        ensure!(
            !model.is_empty()
                && model.len() <= 200
                && !model.chars().any(|ch| ch.is_control()
                    || ch.is_whitespace()
                    || !ch.is_ascii()),
            "Укажите идентификатор модели Images API без пробелов"
        );
        let key = self.key.trim();
        ensure!(
            !key.is_empty()
                && key.len() <= 4096
                && key
                    .bytes()
                    .all(|b| b.is_ascii_graphic()),
            "Введите отдельный ключ Images API без пробелов"
        );
        Ok(Self {
            url: url.as_str().trim_end_matches('/').into(),
            model: model.into(),
            key: key.into(),
        })
    }

    pub(crate) fn endpoint(&self) -> String {
        format!("{}/images/generations", self.url)
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn active(
    store: &Store,
) -> Result<Option<CompatibleConfig>> {
    store
        .read::<Option<CompatibleConfig>>(KEY)?
        .map(CompatibleConfig::checked)
        .transpose()
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn activate(
    store: &Store,
    config: CompatibleConfig,
) -> Result<()> {
    store.write(KEY, &Some(config.checked()?))
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn disable(store: &Store) -> Result<()> {
    store.write(KEY, &None::<CompatibleConfig>)
}

fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, _, _] = ip.octets();
            !ip.is_private()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_documentation()
                && a != 0
                && a < 224
                && !(a == 100 && (64..=127).contains(&b))
                && !(a == 198 && (18..=19).contains(&b))
                && !(a == 192 && (b == 0 || b == 88))
        }
        IpAddr::V6(ip) => {
            let [a, b, ..] = ip.segments();
            (0x2000..=0x3fff).contains(&a)
                && a != 0x2002
                && a != 0x3fff
                && !(a == 0x2001
                    && (b <= 0x1ff || b == 0xdb8))
        }
    }
}

fn public_addresses(
    addresses: impl IntoIterator<Item = SocketAddr>,
) -> Result<Vec<SocketAddr>> {
    let addresses: Vec<_> =
        addresses.into_iter().take(33).collect();
    ensure!(
        !addresses.is_empty()
            && addresses.len() <= 32
            && addresses
                .iter()
                .all(|address| address.port() == 443
                    && public_ip(address.ip())),
        "Images API должен разрешаться только в публичные интернет-адреса"
    );
    Ok(addresses)
}

pub(crate) async fn generate(
    config: CompatibleConfig,
    prompt: String,
    token: CancellationToken,
) -> Result<GeneratedPng> {
    let config = config.checked()?;
    validate_prompt(&prompt)?;
    let url = Url::parse(&config.endpoint())?;
    let host =
        url.domain().context("У Images API нет домена")?;
    let addresses = tokio::select! {
        biased;
        _ = token.cancelled() => bail!("Генерация отменена"),
        result = tokio::time::timeout(Duration::from_secs(5), tokio::net::lookup_host((host, 443))) =>
            public_addresses(result.context("Истекло время запроса DNS для Images API")?.context("Не удалось определить адрес Images API")?)?,
    };
    // Use only the validated DNS answers; TLS still verifies the configured hostname.
    let client = client_builder()?
        .https_only(true)
        .resolve_to_addrs(host, &addresses)
        .build()?;
    let body = send(
        &client,
        url,
        &config.model,
        &config.key,
        prompt.trim(),
        &token,
    )
    .await?;
    decode_result(body, token).await
}

#[cfg(test)]
#[path = "compatible_images_tests.rs"]
mod tests;
