use super::{ApiConfig, client, config};
use crate::services::db::Store;
use anyhow::{Context, Result, ensure};

pub(crate) const ENDPOINT: &str =
    "https://api.onefast.ai/v1";
const CONNECTION_KEY: &str = "api_onefast_key_v1";
const CATALOG_KEY: &str = "api_onefast_catalog_v1";
pub(crate) const CONSOLE: &str =
    "https://platform.onefast.ai/login";
pub(crate) const REGISTER: &str =
    "https://platform.onefast.ai/register";
pub(crate) const PRICES: &str = "https://onefast.ai/models";

#[derive(Clone, PartialEq)]
pub(crate) struct Connection {
    pub models: Vec<String>,
}

fn saved_key(
    db: &advanced_xopilot::db::Database,
    stored: Option<String>,
) -> Result<Option<String>> {
    if let Some(key) = stored {
        return Ok((!key.is_empty()).then_some(key));
    }
    let panel = config::configuration_in(db)?;
    Ok((panel.url == ENDPOINT && !panel.key.is_empty())
        .then_some(panel.key))
}

pub(crate) fn connection(
    store: &Store,
) -> Result<Option<Connection>> {
    store.with(|db| {
        if saved_key(db, db.get_setting(CONNECTION_KEY)?)?
            .is_none()
        {
            return Ok(None);
        }
        Ok(Some(Connection {
            models: crate::services::db::read_json(
                db,
                CATALOG_KEY,
            )?,
        }))
    })
}

pub(crate) fn disconnect(store: &Store) -> Result<()> {
    config::disconnect_provider(
        store,
        ENDPOINT,
        &[(CONNECTION_KEY, ""), (CATALOG_KEY, "[]")],
    )
}

fn configuration(key: String, model: String) -> ApiConfig {
    ApiConfig {
        url: ENDPOINT.into(),
        key,
        model,
        http_private: false,
    }
}

/// Проверяет ключ каталогом настроенных для него моделей, без запроса генерации.
pub(crate) async fn connect(
    store: Store,
    entered_key: String,
) -> Result<Option<Vec<String>>> {
    let read = store.clone();
    let (previous, existing) =
        crate::services::runtime::blocking(move || {
            read.with(|db| {
                let previous =
                    db.get_setting(CONNECTION_KEY)?;
                let existing =
                    saved_key(db, previous.clone())?;
                Ok((previous, existing))
            })
        })
        .await?;
    let entered_key = entered_key.trim();
    let key = if entered_key.is_empty() {
        let Some(key) = existing.as_deref() else {
            return Ok(None);
        };
        key
    } else {
        entered_key
    };
    ensure!(
        key.starts_with("sk-")
            && key.len() > 3
            && key.len() <= 512
            && key
                .bytes()
                .all(|byte| byte.is_ascii_graphic()),
        "Введите действительный API-ключ OneFast"
    );
    let config =
        configuration(key.to_owned(), String::new());
    let mut models = client::list_models(
        &config,
        usize::MAX,
        reqwest::redirect::Policy::none(),
    )
    .await?;
    models.retain(|model| {
        !model.trim().is_empty()
            && !model.chars().any(char::is_control)
    });
    models.sort_unstable();
    models.dedup();
    ensure!(
        !models.is_empty(),
        "Для ключа OneFast нет доступных моделей"
    );
    let key = key.to_owned();
    let saved_models = serde_json::to_string(&models)?;
    crate::services::runtime::blocking(move || {
        store.with(|db| {
            save_verified(db, previous, &key, &saved_models)
        })
    })
    .await?;
    Ok(Some(models))
}

fn save_verified(
    db: &advanced_xopilot::db::Database,
    previous: Option<String>,
    key: &str,
    models: &str,
) -> Result<()> {
    ensure!(
        db.get_setting(CONNECTION_KEY)? == previous,
        "Подключение OneFast уже изменилось. Обновите список моделей"
    );
    if previous.as_deref() == Some(key) {
        db.set_setting(CATALOG_KEY, models)?;
        return Ok(());
    }
    config::replace_provider_key(
        db,
        ENDPOINT,
        key,
        &[(CONNECTION_KEY, key), (CATALOG_KEY, models)],
    )
}

pub(crate) fn select(
    store: &Store,
    model: String,
) -> Result<ApiConfig> {
    store.with(|db| {
        let key = saved_key(
            db,
            db.get_setting(CONNECTION_KEY)?,
        )?
        .context(
            "Сначала подключите OneFast по API-ключу",
        )?;
        let config = configuration(key, model);
        config::save_configuration_in(db, &config)?;
        Ok(config)
    })
}

#[derive(Clone, PartialEq)]
pub(crate) struct Balance {
    pub available_usd: f64,
    pub frozen_usd: Option<f64>,
}

pub(crate) async fn balance(
    store: Store,
) -> Result<Option<Balance>> {
    let secret =
        crate::services::runtime::blocking(move || {
            store.with(|db| {
                saved_key(
                    db,
                    db.get_setting(CONNECTION_KEY)?,
                )
            })
        })
        .await?;
    let Some(secret) = secret else {
        return Ok(None);
    };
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
    fn onefast_selection_uses_the_common_saved_model_registry()
     {
        let store = Store::new(
            advanced_xopilot::db::Database::open(
                ":memory:",
                &"1".repeat(64),
            )
            .unwrap(),
        );
        let other = ApiConfig {
            url: "http://localhost:11434/v1".into(),
            model: "fixture".into(),
            ..ApiConfig::default()
        };
        config::save_configuration(&store, &other).unwrap();
        store
            .with(|db| {
                Ok(db.set_setting(
                    CONNECTION_KEY,
                    "sk-onefast-test",
                )?)
            })
            .unwrap();
        assert_eq!(
            config::selected_configuration(&store).unwrap(),
            other
        );
        let selected =
            select(&store, "claude-sonnet-4-6".into())
                .unwrap();
        assert_eq!(
            config::selected_configuration(&store).unwrap(),
            selected
        );
        assert_eq!(
            config::endpoint(&selected),
            "https://api.onefast.ai/v1/chat/completions"
        );
        assert_eq!(
            config::saved_models(&store).unwrap().len(),
            2
        );
        store
            .with(|db| {
                save_verified(
                    db,
                    Some("sk-onefast-test".into()),
                    "sk-new-test",
                    r#"["claude-sonnet-4-6"]"#,
                )
            })
            .unwrap();
        assert_eq!(
            config::selected_configuration(&store)
                .unwrap()
                .key,
            "sk-new-test"
        );
        assert_eq!(
            connection(&store).unwrap().unwrap().models,
            ["claude-sonnet-4-6"]
        );
        disconnect(&store).unwrap();
        assert!(
            store
                .with(|db| save_verified(
                    db,
                    Some("sk-new-test".into()),
                    "sk-new-test",
                    "[]",
                ))
                .is_err()
        );
        assert!(connection(&store).unwrap().is_none());
        assert!(!config::is_api_selected(&store).unwrap());
        assert!(
            select(&store, "claude-sonnet-4-6".into())
                .is_err()
        );
        let remaining =
            config::saved_models(&store).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].model, other.model);
    }

    #[test]
    fn available_balance_is_optional_and_respects_the_key_limit()
     {
        let example = serde_json::json!({"code":true,"data":{"available_usd":9.35,"frozen_usd":0.65,"balance_usd":10}});
        let balance =
            parse_balance(&example).unwrap().unwrap();
        assert_eq!(balance.available_usd, 9.35);
        assert_eq!(balance.frozen_usd, Some(0.65));
        assert!(parse_balance(&serde_json::json!({"code":true,"data":{"total_available":100}})).unwrap().is_none());
    }
}
