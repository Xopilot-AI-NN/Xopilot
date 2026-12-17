// Описание: Конфигурация API, сохранённые модели, пресеты и проверка хостов.
use super::image_generation;
use crate::services::db::{Store, read_json};
use advanced_xopilot::db::Database;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

pub const KEY: &str = "api_config_v1";
pub(super) const SAVED_MODELS_KEY: &str =
    "api_saved_models_v1";
pub(super) const PROVIDER_KEY: &str = "chat_provider";

#[derive(Clone, Debug, PartialEq)]
pub struct SavedApiModel {
    pub id: String,
    pub url: String,
    pub model: String,
    pub selected: bool,
    pub http_private: bool,
}

#[derive(Serialize, Deserialize)]
struct ApiPreset {
    id: String,
    config: ApiConfig,
}

#[derive(Default, Serialize, Deserialize)]
struct ApiPresets {
    current: Option<String>,
    models: Vec<ApiPreset>,
}

impl ApiPresets {
    fn save(&mut self, config: ApiConfig) {
        if let Some(preset) =
            self.models.iter_mut().find(|preset| {
                preset.config.url == config.url
                    && preset.config.model == config.model
            })
        {
            preset.config = config;
            self.current = Some(preset.id.clone());
        } else {
            let id = uuid::Uuid::new_v4().to_string();
            self.current = Some(id.clone());
            self.models.push(ApiPreset { id, config });
        }
    }

    fn is_current(&self, id: &str) -> bool {
        self.current.as_deref() == Some(id)
    }
}

struct PresetSettings {
    presets: ApiPresets,
    stored: Option<String>,
    legacy: Option<String>,
    provider: Option<String>,
}

impl PresetSettings {
    fn load(db: &Database) -> Result<Self> {
        let stored = db.get_setting(SAVED_MODELS_KEY)?;
        let legacy = db.get_setting(KEY)?;
        let presets = match &stored {
            Some(raw) => decode_presets(raw)?,
            None => {
                let mut presets = ApiPresets::default();
                if let Some(raw) = &legacy {
                    let config: ApiConfig = serde_json::from_str(raw)
                        .with_context(|| format!("Повреждена настройка {KEY}"))?;
                    if let Ok(config) =
                        config.validate_stored()
                    {
                        presets.save(config);
                    }
                }
                presets
            }
        };
        Ok(Self {
            presets,
            stored,
            legacy,
            provider: db.get_setting(PROVIDER_KEY)?,
        })
    }

    fn persist(
        self,
        db: &Database,
        select_api: bool,
    ) -> Result<()> {
        self.persist_with(
            db,
            select_api.then_some("api"),
            &[],
        )
    }

    fn persist_with(
        self,
        db: &Database,
        provider: Option<&str>,
        extra: &[(&str, &str)],
    ) -> Result<()> {
        let mut expected = vec![
            (SAVED_MODELS_KEY.into(), self.stored),
            (KEY.into(), self.legacy.clone()),
            (PROVIDER_KEY.into(), self.provider),
        ];
        let mut updates = vec![(
            SAVED_MODELS_KEY.into(),
            serde_json::to_string(&self.presets)?,
        )];
        if self
            .legacy
            .as_deref()
            .is_some_and(|raw| raw != "{}")
        {
            updates.push((KEY.into(), "{}".into()));
        }
        if let Some(provider) = provider {
            updates.push((
                PROVIDER_KEY.into(),
                provider.into(),
            ));
        }
        for &(key, value) in extra {
            expected
                .push((key.into(), db.get_setting(key)?));
            updates.push((key.into(), value.into()));
        }
        ensure!(
            db.apply_sync_settings(&expected, &updates)?,
            "Настройки API изменились. Повторите операцию"
        );
        Ok(())
    }
}

fn decode_presets(raw: &str) -> Result<ApiPresets> {
    serde_json::from_str(raw).with_context(|| {
        format!("Повреждена настройка {SAVED_MODELS_KEY}")
    })
}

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

/// Читает выбранные параметры API из защищённой базы.
pub fn configuration(store: &Store) -> Result<ApiConfig> {
    store.with(configuration_in)
}

pub(super) fn configuration_in(
    db: &Database,
) -> Result<ApiConfig> {
    let Some(raw) = db.get_setting(SAVED_MODELS_KEY)?
    else {
        return read_json(db, KEY);
    };
    let presets = decode_presets(&raw)?;
    Ok(presets
        .models
        .iter()
        .find(|preset| presets.is_current(&preset.id))
        .map(|preset| preset.config.clone())
        .unwrap_or_default())
}

/// Проверяет явный выбор API, не переключая локальный чат по наличию ключа.
pub fn is_api_selected(store: &Store) -> Result<bool> {
    store.with(|db| {
        Ok(db.get_setting(PROVIDER_KEY)?.as_deref()
            == Some("api"))
    })
}

/// Сам факт сохранённого ключа не разрешает переключать прежний локальный чат на сеть.
pub fn selected_configuration(
    store: &Store,
) -> Result<ApiConfig> {
    store.with(|db| {
        ensure!(
            db.get_setting(PROVIDER_KEY)?.as_deref() == Some("api"),
            "API не выбран. Выберите локальную модель или сохраните подключение API"
        );
        configuration_in(db)?.validate()
    })
}

/// Проверяет адрес и сохраняет провайдера, модель и ключ API.
pub fn save_configuration(
    store: &Store,
    config: &ApiConfig,
) -> Result<()> {
    store.with(|db| save_configuration_in(db, config))
}

pub(super) fn save_configuration_in(
    db: &Database,
    config: &ApiConfig,
) -> Result<()> {
    let config = config.validate_stored()?;
    let mut settings = PresetSettings::load(db)?;
    settings.presets.save(config);
    settings.persist(db, true)
}

pub(super) fn replace_provider_key(
    db: &Database,
    endpoint: &str,
    new_key: &str,
    connection_settings: &[(&str, &str)],
) -> Result<()> {
    let mut settings = PresetSettings::load(db)?;
    for preset in &mut settings.presets.models {
        if preset.config.url == endpoint {
            preset.config.key = new_key.into();
        }
    }
    settings.persist_with(db, None, connection_settings)
}

pub(super) fn disconnect_provider(
    store: &Store,
    endpoint: &str,
    connection_settings: &[(&str, &str)],
) -> Result<()> {
    store.with(|db| {
        let mut settings = PresetSettings::load(db)?;
        let remove_current =
            settings.presets.models.iter().any(|preset| {
                preset.config.url == endpoint
                    && settings
                        .presets
                        .is_current(&preset.id)
            });
        settings
            .presets
            .models
            .retain(|preset| preset.config.url != endpoint);
        if remove_current {
            settings.presets.current = None;
        }
        let provider = (remove_current
            && settings.provider.as_deref() == Some("api"))
        .then_some("local");
        settings.persist_with(
            db,
            provider,
            connection_settings,
        )
    })
}

pub fn saved_models(
    store: &Store,
) -> Result<Vec<SavedApiModel>> {
    store.with(|db| {
        let settings = PresetSettings::load(db)?;
        let api_selected =
            settings.provider.as_deref() == Some("api");
        let models = settings
            .presets
            .models
            .iter()
            .map(|preset| SavedApiModel {
                id: preset.id.clone(),
                url: preset.config.url.clone(),
                model: preset.config.model.clone(),
                selected: api_selected
                    && settings
                        .presets
                        .is_current(&preset.id),
                http_private: preset.config.http_private,
            })
            .collect::<Vec<_>>();
        // Наличие реестра завершает миграцию даже после удаления последней модели.
        if settings.stored.is_none() && !models.is_empty() {
            settings.persist(db, false)?;
        }
        Ok(models)
    })
}

pub fn select_saved_model(
    store: &Store,
    id: &str,
) -> Result<String> {
    select_preset(store, id, None)
}

/// Доверие и выбор сохраняются вместе, только для показанного пользователю адреса.
pub fn trust_and_select_saved_model(
    store: &Store,
    id: &str,
    confirmed_url: &str,
) -> Result<String> {
    select_preset(store, id, Some(confirmed_url))
}

fn select_preset(
    store: &Store,
    id: &str,
    confirmed_url: Option<&str>,
) -> Result<String> {
    store.with(|db| {
        let mut settings = PresetSettings::load(db)?;
        let preset = settings
            .presets
            .models
            .iter_mut()
            .find(|preset| preset.id == id)
            .context("Сохранённая модель API не найдена")?;
        if let Some(url) = confirmed_url {
            ensure!(preset.config.url == url, "Адрес API изменился. Откройте список моделей и подтвердите новый адрес");
            ensure!(private_http_hint(url), "Подтверждение доступно только для HTTP в частной сети");
            preset.config.http_private = true;
        }
        let model = preset.config.validate()?.model;
        settings.presets.current = Some(preset.id.clone());
        settings.persist(db, true)?;
        Ok(model)
    })
}

/// Изменяет подключение на месте, сохраняя его ID и выбор активной модели.
pub fn update_saved_model(
    store: &Store,
    id: &str,
    config: &ApiConfig,
) -> Result<Option<String>> {
    let mut config = config.validate_stored()?;
    store.with(|db| {
        let mut settings = PresetSettings::load(db)?;
        ensure!(
            !settings.presets.models.iter().any(|preset| {
                preset.id != id && preset.config.url == config.url && preset.config.model == config.model
            }),
            "Модель с таким адресом и идентификатором уже добавлена"
        );
        let selected = settings.provider.as_deref() == Some("api")
            && settings.presets.is_current(id);
        let preset = settings.presets.models.iter_mut()
            .find(|preset| preset.id == id)
            .context("Сохранённая модель API не найдена")?;
        if config.key.is_empty() {
            // Старый ключ нельзя автоматически передавать на изменённый адрес.
            ensure!(
                preset.config.url == config.url || preset.config.key.is_empty(),
                "Введите ключ для нового адреса API"
            );
            config.key = preset.config.key.clone();
        }
        let model = config.model.clone();
        preset.config = config;
        settings.persist(db, false)?;
        Ok(selected.then_some(model))
    })
}

pub fn remove_saved_model(
    store: &Store,
    id: &str,
) -> Result<()> {
    store.with(|db| {
        let mut settings = PresetSettings::load(db)?;
        let index = settings
            .presets
            .models
            .iter()
            .position(|preset| preset.id == id)
            .context("Сохранённая модель API не найдена")?;
        if settings.presets.is_current(id) {
            ensure!(
                settings.provider.as_deref() != Some("api"),
                "Сначала выберите другую модель"
            );
            settings.presets.current = None;
        }
        settings.presets.models.remove(index);
        settings.persist(db, false)
    })
}

/// Определяет адрес сервиса для текущего запроса.
pub fn endpoint(config: &ApiConfig) -> String {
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
