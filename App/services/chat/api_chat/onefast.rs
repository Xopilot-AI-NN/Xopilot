use super::{ApiConfig, client, config};
use crate::services::db::Store;
use anyhow::{Context, Result, ensure};

pub(crate) const ENDPOINT: &str =
    "https://api.onefast.ai/v1";
const CONNECTION_KEY: &str = "api_onefast_key_v1";

pub(crate) fn is_connected(store: &Store) -> Result<bool> {
    store.with(|db| {
        Ok(db.get_setting(CONNECTION_KEY)?.is_some())
    })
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
    let previous =
        crate::services::runtime::blocking(move || {
            read.with(|db| {
                Ok(db.get_setting(CONNECTION_KEY)?)
            })
        })
        .await?;
    let entered_key = entered_key.trim();
    let key = if entered_key.is_empty() {
        let Some(key) = previous.as_deref() else {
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
    if Some(key) != previous.as_deref() {
        let key = key.to_owned();
        crate::services::runtime::blocking(move || {
            store.with(|db| {
                ensure!(db.apply_sync_settings(&[(CONNECTION_KEY.into(), previous)], &[(CONNECTION_KEY.into(), key)])?,
                    "Подключение OneFast уже изменилось. Обновите список моделей");
                Ok(())
            })
        }).await?;
    }
    Ok(Some(models))
}

pub(crate) fn select(
    store: &Store,
    model: String,
) -> Result<ApiConfig> {
    let key = store
        .with(|db| Ok(db.get_setting(CONNECTION_KEY)?))?
        .context(
            "Сначала подключите OneFast по API-ключу",
        )?;
    let config = configuration(key, model);
    config::save_configuration(store, &config)?;
    Ok(config)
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
    }
}
