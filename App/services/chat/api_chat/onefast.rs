use super::registry;
use crate::services::db::Store;
use anyhow::{Context, Result, ensure};

pub(crate) const ENDPOINT: &str =
    "https://api.onefast.ai/v1";
pub(crate) const CONSOLE: &str =
    "https://platform.onefast.ai/login";
pub(crate) const REGISTER: &str =
    "https://platform.onefast.ai/register";
pub(crate) const PRICES: &str = "https://onefast.ai/models";

#[derive(Clone, PartialEq)]
pub(crate) struct Connection {
    pub models: Vec<String>,
}

fn connected_provider(
    store: &Store,
) -> Result<Option<registry::ProviderSummary>> {
    Ok(registry::providers(store)?.into_iter().find(
        |provider| {
            provider.url == ENDPOINT && provider.has_key
        },
    ))
}

pub(crate) fn connection(
    store: &Store,
) -> Result<Option<Connection>> {
    let Some(provider) = connected_provider(store)? else {
        return Ok(None);
    };
    let models = registry::catalog_models(store, false)?
        .into_iter()
        .filter(|model| model.provider_id == provider.id)
        .map(|model| model.name)
        .collect();
    Ok(Some(Connection { models }))
}

pub(crate) fn disconnect(store: &Store) -> Result<()> {
    let provider = connected_provider(store)?
        .context("OneFast не подключён")?;
    registry::disconnect_provider(store, &provider.id)
}

pub(crate) async fn refresh(
    store: Store,
) -> Result<Option<Vec<String>>> {
    let read = store.clone();
    let provider =
        crate::services::runtime::blocking(move || {
            connected_provider(&read)
        })
        .await?
        .context("OneFast не подключён")?;
    if let registry::ConnectResult::Unsupported(reason) =
        registry::refresh_provider(
            store.clone(),
            provider.id,
        )
        .await?
    {
        anyhow::bail!("{reason}");
    }
    crate::services::runtime::blocking(move || {
        Ok(connection(&store)?
            .map(|connection| connection.models))
    })
    .await
}

#[derive(Clone, PartialEq)]
pub(crate) struct Balance {
    pub available_usd: f64,
    pub used_usd: Option<f64>,
    pub account_wide: bool,
    pub frozen_usd: Option<f64>,
}

pub(crate) async fn balance(
    store: Store,
) -> Result<Option<Balance>> {
    let secret =
        crate::services::runtime::blocking(move || {
            connected_provider(&store)?
                .map(|provider| {
                    registry::provider_key(
                        &store,
                        &provider.id,
                    )
                })
                .transpose()
        })
        .await?;
    let Some(secret) = secret else {
        return Ok(None);
    };
    balance_for_key(secret).await
}

pub(crate) async fn balance_for_key(
    secret: String,
) -> Result<Option<Balance>> {
    let client = crate::services::http_client::builder()?
        .timeout(std::time::Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let mut response = client
        .get("https://api.onefast.ai/api/usage/token")
        .bearer_auth(secret)
        .send()
        .await
        .context("Не удалось получить баланс OneFast")?;
    ensure!(
        response.status().is_success(),
        "Баланс OneFast недоступен (HTTP {})",
        response.status().as_u16()
    );
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            body.len() + chunk.len() <= 65536,
            "OneFast вернул слишком большой ответ о балансе"
        );
        body.extend_from_slice(&chunk);
    }
    parse_balance(
        &serde_json::from_slice(&body).context(
            "Не удалось разобрать баланс OneFast",
        )?,
    )
}

fn parse_balance(
    value: &serde_json::Value,
) -> Result<Option<Balance>> {
    ensure!(
        value["code"] == true,
        "OneFast не предоставил данные о балансе"
    );
    let data = &value["data"];
    Ok(data["available_usd"]
        .as_f64()
        .filter(|amount| {
            amount.is_finite() && *amount >= 0.0
        })
        .map(|available_usd| Balance {
            available_usd,
            used_usd: data["total_used"]
                .as_u64()
                .map(|v| v as f64 / 500_000.0),
            account_wide: data["unlimited_quota"]
                .as_bool()
                .unwrap_or(false),
            frozen_usd: data["frozen_usd"].as_f64().filter(
                |amount| {
                    amount.is_finite() && *amount >= 0.0
                },
            ),
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn available_balance_is_optional_and_respects_the_key_limit()
     {
        let example = serde_json::json!({"code":true,"data":{"available_usd":9.35,"frozen_usd":0.65,"balance_usd":10,"total_used":325000}});
        let balance =
            parse_balance(&example).unwrap().unwrap();
        assert_eq!(balance.available_usd, 9.35);
        assert_eq!(balance.used_usd, Some(0.65));
        assert_eq!(balance.frozen_usd, Some(0.65));
        assert!(parse_balance(&serde_json::json!({"code":true,"data":{"total_available":100}})).unwrap().is_none());
    }
}
