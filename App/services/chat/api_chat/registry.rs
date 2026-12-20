use super::{
    client::{self, CatalogEntry, ModelCatalog},
    config::{ApiConfig, private_http_hint},
    onefast,
};
use crate::services::{
    db::{Store, read_json},
    runtime,
};
use advanced_xopilot::db::Database;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const KEY: &str = "api_config_v1";
pub(super) const SAVED_MODELS_KEY: &str =
    "api_saved_models_v1";
pub(super) const PROVIDER_KEY: &str = "chat_provider";
const OLD_ONEFAST_KEY: &str = "api_onefast_key_v1";
const OLD_ONEFAST_CATALOG: &str = "api_onefast_catalog_v1";

#[derive(Clone, Debug, PartialEq)]
pub struct SavedApiModel {
    pub id: String,
    pub url: String,
    pub model: String,
    pub selected: bool,
    pub http_private: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CatalogModel {
    pub saved: SavedApiModel,
    pub provider_id: String,
    pub name: String,
    pub hidden: bool,
    pub manual: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ProviderSummary {
    pub id: String,
    pub url: String,
    pub has_key: bool,
    pub http_private: bool,
    pub catalog: Option<bool>,
    pub model_count: usize,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Provider {
    id: String,
    url: String,
    key: String,
    http_private: bool,
    catalog: Option<bool>,
    #[serde(default)]
    disconnected: bool,
    #[serde(default)]
    revision: u64,
    #[serde(default)]
    discovery_attempted: bool,
}

impl Provider {
    fn config(&self, model: &str) -> ApiConfig {
        ApiConfig {
            url: self.url.clone(),
            key: self.key.clone(),
            http_private: self.http_private,
            model: model.into(),
        }
    }

    fn matches(&self, config: &ApiConfig) -> bool {
        !self.disconnected
            && self.url == config.url
            && self.key == config.key
            && self.http_private == config.http_private
    }
}

#[derive(Serialize, Deserialize)]
struct Model {
    id: String,
    provider: String,
    model: String,
    #[serde(
        default,
        skip_serializing_if = "String::is_empty"
    )]
    name: String,
    #[serde(default)]
    manual: bool,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    unavailable: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none"
    )]
    input_token_limit: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none"
    )]
    context_length: Option<u64>,
}

#[derive(Default, Serialize, Deserialize)]
struct Registry {
    current: Option<String>,
    providers: Vec<Provider>,
    models: Vec<Model>,
}

#[derive(Default, Deserialize)]
struct Legacy {
    current: Option<String>,
    models: Vec<LegacyModel>,
}

#[derive(Deserialize)]
struct LegacyModel {
    id: String,
    config: ApiConfig,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Stored {
    Registry(Registry),
    Legacy(Legacy),
}

impl Registry {
    fn provider_or_insert(
        &mut self,
        config: &ApiConfig,
    ) -> String {
        if let Some(provider) = self
            .providers
            .iter()
            .find(|provider| provider.matches(config))
        {
            return provider.id.clone();
        }
        let id = uuid::Uuid::new_v4().to_string();
        self.providers.push(Provider {
            id: id.clone(),
            url: config.url.clone(),
            key: config.key.clone(),
            http_private: config.http_private,
            catalog: None,
            disconnected: false,
            revision: 0,
            discovery_attempted: false,
        });
        id
    }

    fn migrate(legacy: Legacy) -> Self {
        let mut registry = Self {
            current: legacy.current,
            ..Self::default()
        };
        for model in legacy.models {
            let config = model
                .config
                .validate_stored()
                .unwrap_or(model.config);
            let provider =
                registry.provider_or_insert(&config);
            registry.models.push(Model {
                id: model.id,
                provider,
                model: config.model,
                name: String::new(),
                manual: true,
                hidden: false,
                unavailable: false,
                input_token_limit: None,
                context_length: None,
            });
        }
        registry
    }

    fn provider(&self, id: &str) -> Result<&Provider> {
        self.providers
            .iter()
            .find(|provider| {
                provider.id == id && !provider.disconnected
            })
            .context("Подключение API недоступно")
    }

    fn model_index(&self, id: &str) -> Result<usize> {
        self.models
            .iter()
            .position(|model| model.id == id)
            .context("Сохранённая модель API не найдена")
    }

    fn active_config(&self) -> Option<ApiConfig> {
        let current = self.current.as_deref()?;
        let model = self.models.iter().find(|model| {
            model.id == current
                && !model.hidden
                && !model.unavailable
        })?;
        self.provider(&model.provider)
            .ok()
            .map(|provider| provider.config(&model.model))
    }

    fn merge_catalog(
        &mut self,
        provider_id: &str,
        entries: Vec<CatalogEntry>,
    ) {
        let mut incoming = entries
            .into_iter()
            .map(|entry| (entry.id.clone(), entry))
            .collect::<HashMap<_, _>>();
        self.models.retain_mut(|model| {
            if model.provider != provider_id {
                return true;
            }
            if let Some(entry) =
                incoming.remove(&model.model)
            {
                model.name = entry.name;
                model.unavailable = false;
                model.input_token_limit =
                    entry.input_token_limit;
                model.context_length = entry.context_length;
                return true;
            }
            model.unavailable = !model.manual;
            model.manual || model.hidden
        });
        self.models.extend(incoming.into_iter().map(
            |(model, entry)| Model {
                id: uuid::Uuid::new_v4().to_string(),
                provider: provider_id.into(),
                model,
                name: entry.name,
                manual: false,
                hidden: false,
                unavailable: false,
                input_token_limit: entry.input_token_limit,
                context_length: entry.context_length,
            },
        ));
    }

    fn prune_unused_legacy(&mut self, id: &str) {
        if !self
            .models
            .iter()
            .any(|model| model.provider == id)
        {
            self.providers.retain(|provider| {
                provider.id != id
                    || provider.catalog.is_some()
            });
        }
    }

    fn repair_selection(
        &mut self,
        selected: bool,
    ) -> Option<&'static str> {
        if self.current.is_some()
            && self.active_config().is_none()
        {
            self.current = None;
            if selected {
                return Some("local");
            }
        }
        None
    }
}

struct Settings {
    registry: Registry,
    raw: Option<String>,
    legacy: Option<String>,
    selection: Option<String>,
    old_onefast_key: Option<String>,
    old_onefast_catalog: Option<String>,
    migrated: bool,
}

impl Settings {
    fn load(db: &Database) -> Result<Self> {
        let raw = db.get_setting(SAVED_MODELS_KEY)?;
        let legacy = db.get_setting(KEY)?;
        let (mut registry, migrated) = match &raw {
            Some(data) => match serde_json::from_str(data)
                .with_context(|| format!("Повреждена настройка {SAVED_MODELS_KEY}"))? {
                Stored::Registry(registry) => (registry, false),
                Stored::Legacy(legacy) => (Registry::migrate(legacy), true),
            },
            None => {
                let single = match &legacy {
                    Some(raw) => serde_json::from_str::<ApiConfig>(raw)
                        .with_context(|| format!("Повреждена настройка {KEY}"))?
                        .validate_stored().ok(),
                    None => None,
                };
                let mut previous = Legacy::default();
                if let Some(config) = single {
                    let id = uuid::Uuid::new_v4().to_string();
                    previous.current = Some(id.clone());
                    previous.models.push(LegacyModel { id, config });
                }
                (Registry::migrate(previous), true)
            }
        };
        let old_onefast_key =
            db.get_setting(OLD_ONEFAST_KEY)?;
        let old_onefast_catalog =
            db.get_setting(OLD_ONEFAST_CATALOG)?;
        if let Some(key) = old_onefast_key
            .as_deref()
            .filter(|key| !key.is_empty())
        {
            let config = ApiConfig {
                url: onefast::ENDPOINT.into(),
                key: key.into(),
                ..ApiConfig::default()
            };
            let id = registry.provider_or_insert(&config);
            if let Some(raw) = &old_onefast_catalog {
                let models: Vec<String> = serde_json::from_str(raw)
                    .context("Повреждён сохранённый каталог OneFast")?;
                if !models.is_empty() {
                    registry
                        .providers
                        .iter_mut()
                        .filter(|provider| {
                            provider.id == id
                        })
                        .for_each(|provider| {
                            provider.catalog = Some(true)
                        });
                    registry.merge_catalog(
                        &id,
                        models
                            .into_iter()
                            .map(|id| CatalogEntry {
                                id,
                                name: String::new(),
                                input_token_limit: None,
                                context_length: None,
                            })
                            .collect(),
                    );
                }
            }
        }
        Ok(Self {
            registry,
            raw,
            legacy,
            selection: db.get_setting(PROVIDER_KEY)?,
            old_onefast_key,
            old_onefast_catalog,
            migrated,
        })
    }

    fn api_selected(&self) -> bool {
        self.selection.as_deref() == Some("api")
    }

    fn needs_migration(&self) -> bool {
        self.old_onefast_key
            .as_deref()
            .is_some_and(|key| !key.is_empty())
            || (self.migrated
                && (self.raw.is_some()
                    || !self.registry.models.is_empty()))
    }

    fn persist(
        self,
        db: &Database,
        selection: Option<&str>,
    ) -> Result<()> {
        let expected = [
            (SAVED_MODELS_KEY.into(), self.raw),
            (KEY.into(), self.legacy.clone()),
            (PROVIDER_KEY.into(), self.selection),
            (
                OLD_ONEFAST_KEY.into(),
                self.old_onefast_key.clone(),
            ),
            (
                OLD_ONEFAST_CATALOG.into(),
                self.old_onefast_catalog.clone(),
            ),
        ];
        let mut updates = vec![(
            SAVED_MODELS_KEY.into(),
            serde_json::to_string(&self.registry)?,
        )];
        if self
            .legacy
            .as_deref()
            .is_some_and(|legacy| legacy != "{}")
        {
            updates.push((KEY.into(), "{}".into()));
        }
        if self
            .old_onefast_key
            .as_deref()
            .is_some_and(|key| !key.is_empty())
        {
            updates.push((
                OLD_ONEFAST_KEY.into(),
                String::new(),
            ));
        }
        if self
            .old_onefast_catalog
            .as_deref()
            .is_some_and(|catalog| catalog != "[]")
        {
            updates.push((
                OLD_ONEFAST_CATALOG.into(),
                "[]".into(),
            ));
        }
        if let Some(value) = selection {
            updates
                .push((PROVIDER_KEY.into(), value.into()));
        }
        ensure!(
            db.apply_sync_settings(&expected, &updates)?,
            "Настройки API изменились. Повторите операцию"
        );
        Ok(())
    }
}

pub fn configuration(store: &Store) -> Result<ApiConfig> {
    store.with(configuration_in)
}

fn configuration_in(db: &Database) -> Result<ApiConfig> {
    if db.get_setting(SAVED_MODELS_KEY)?.is_none() {
        return read_json(db, KEY);
    }
    let settings = Settings::load(db)?;
    let config = settings
        .registry
        .active_config()
        .unwrap_or_default();
    if settings.needs_migration() {
        settings.persist(db, None)?;
    }
    Ok(config)
}

pub fn is_api_selected(store: &Store) -> Result<bool> {
    store.with(|db| {
        Ok(db.get_setting(PROVIDER_KEY)?.as_deref()
            == Some("api"))
    })
}

pub fn selected_configuration(
    store: &Store,
) -> Result<ApiConfig> {
    store.with(|db| {
        ensure!(db.get_setting(PROVIDER_KEY)?.as_deref() == Some("api"),
            "API не выбран. Выберите локальную модель или модель API");
        configuration_in(db)?.validate()
    })
}

pub fn save_configuration(
    store: &Store,
    config: &ApiConfig,
) -> Result<()> {
    let config = config.validate_stored()?;
    store.with(|db| {
        let mut settings = Settings::load(db)?;
        let existing =
            settings.registry.models.iter().position(
                |model| {
                    model.model == config.model
                        && settings
                            .registry
                            .provider(&model.provider)
                            .is_ok_and(|provider| {
                                provider.url == config.url
                            })
                },
            );
        let provider =
            settings.registry.provider_or_insert(&config);
        let id = if let Some(index) = existing {
            let old = std::mem::replace(
                &mut settings.registry.models[index]
                    .provider,
                provider,
            );
            let id =
                settings.registry.models[index].id.clone();
            settings.registry.models[index].hidden = false;
            settings.registry.models[index].unavailable =
                false;
            settings.registry.prune_unused_legacy(&old);
            id
        } else {
            let id = uuid::Uuid::new_v4().to_string();
            settings.registry.models.push(Model {
                id: id.clone(),
                provider,
                model: config.model,
                name: String::new(),
                manual: true,
                hidden: false,
                unavailable: false,
                input_token_limit: None,
                context_length: None,
            });
            id
        };
        settings.registry.current = Some(id);
        settings.persist(db, Some("api"))
    })
}

pub(crate) struct SelectedContextCache {
    pub config: ApiConfig,
    pub has_catalog: bool,
    pub input_token_limit: Option<u64>,
    pub context_length: Option<u64>,
}

pub(crate) fn selected_context_cache(
    store: &Store,
) -> Result<Option<SelectedContextCache>> {
    store.with(|db| {
        if db.get_setting(SAVED_MODELS_KEY)?.is_none() {
            return Ok(read_json::<ApiConfig>(db, KEY)
                .ok()
                .map(|config| SelectedContextCache {
                    config,
                    has_catalog: false,
                    input_token_limit: None,
                    context_length: None,
                }));
        }
        let settings = Settings::load(db)?;
        let Some(current) =
            settings.registry.current.as_deref()
        else {
            return Ok(None);
        };
        let Some(model) =
            settings.registry.models.iter().find(|model| {
                model.id == current
                    && !model.hidden
                    && !model.unavailable
            })
        else {
            return Ok(None);
        };
        let Ok(provider) =
            settings.registry.provider(&model.provider)
        else {
            return Ok(None);
        };
        Ok(Some(SelectedContextCache {
            config: provider.config(&model.model),
            has_catalog: provider.catalog == Some(true),
            input_token_limit: model.input_token_limit,
            context_length: model.context_length,
        }))
    })
}

pub(crate) fn catalog_models(
    store: &Store,
    show_hidden: bool,
) -> Result<Vec<CatalogModel>> {
    store.with(|db| {
        let settings = Settings::load(db)?;
        let enabled = settings
            .registry
            .providers
            .iter()
            .filter(|provider| !provider.disconnected)
            .map(|provider| {
                (provider.id.as_str(), provider)
            })
            .collect::<HashMap<_, _>>();
        let current = settings
            .registry
            .current
            .as_deref()
            .filter(|_| settings.api_selected());
        let models = settings
            .registry
            .models
            .iter()
            .filter_map(|model| {
                let provider =
                    enabled.get(model.provider.as_str())?;
                if model.unavailable
                    || (!show_hidden && model.hidden)
                {
                    return None;
                }
                Some(CatalogModel {
                    saved: SavedApiModel {
                        id: model.id.clone(),
                        url: provider.url.clone(),
                        model: model.model.clone(),
                        selected: current
                            == Some(model.id.as_str()),
                        http_private: provider.http_private,
                    },
                    provider_id: provider.id.clone(),
                    name: if model.name.is_empty() {
                        model.model.clone()
                    } else {
                        model.name.clone()
                    },
                    hidden: model.hidden,
                    manual: model.manual,
                })
            })
            .collect();
        if settings.needs_migration() {
            settings.persist(db, None)?;
        }
        Ok(models)
    })
}

pub fn saved_models(
    store: &Store,
) -> Result<Vec<SavedApiModel>> {
    Ok(catalog_models(store, false)?
        .into_iter()
        .map(|model| model.saved)
        .collect())
}

pub(crate) fn saved_configuration(
    store: &Store,
    id: &str,
) -> Result<ApiConfig> {
    store.with(|db| {
        let settings = Settings::load(db)?;
        let registry = &settings.registry;
        let model =
            &registry.models[registry.model_index(id)?];
        ensure!(
            !model.hidden && !model.unavailable,
            "Модель Live недоступна"
        );
        registry
            .provider(&model.provider)?
            .config(&model.model)
            .validate()
    })
}

pub fn select_saved_model(
    store: &Store,
    id: &str,
) -> Result<String> {
    select_preset(store, id, None)
}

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
        let mut settings = Settings::load(db)?;
        let model = &settings.registry.models[settings.registry.model_index(id)?];
        ensure!(!model.hidden && !model.unavailable, "Модель недоступна");
        let provider = settings.registry.providers.iter_mut()
            .find(|provider| provider.id == model.provider && !provider.disconnected)
            .context("Подключение API недоступно")?;
        if let Some(url) = confirmed_url {
            ensure!(provider.url == url, "Адрес API изменился. Подтвердите новый адрес");
            ensure!(private_http_hint(url), "Подтверждение доступно только для HTTP в частной сети");
            provider.http_private = true;
            provider.revision = provider.revision.wrapping_add(1);
        }
        let name = provider.config(&model.model).validate()?.model;
        settings.registry.current = Some(id.into());
        settings.persist(db, Some("api"))?;
        Ok(name)
    })
}

pub fn update_saved_model(
    store: &Store,
    id: &str,
    config: &ApiConfig,
) -> Result<Option<String>> {
    let mut config = config.validate_stored()?;
    store.with(|db| {
        let mut settings = Settings::load(db)?;
        let index = settings.registry.model_index(id)?;
        let model = &settings.registry.models[index];
        ensure!(model.manual, "Измените подключение в настройках провайдера");
        let provider = settings.registry.provider(&model.provider)?;
        if config.key.is_empty() {
            ensure!(provider.url == config.url || provider.key.is_empty(), "Введите ключ для нового адреса API");
            config.key = provider.key.clone();
        }
        ensure!(!settings.registry.models.iter().any(|other| other.id != id
            && other.model == config.model
            && settings.registry.provider(&other.provider).is_ok_and(|p| p.url == config.url)),
            "Модель с таким адресом и идентификатором уже добавлена");
        let provider = settings.registry.provider_or_insert(&config);
        let model = &mut settings.registry.models[index];
        let old = std::mem::replace(&mut model.provider, provider);
        model.model = config.model.clone();
        model.name.clear();
        settings.registry.prune_unused_legacy(&old);
        let active = settings.api_selected() && settings.registry.current.as_deref() == Some(id);
        settings.persist(db, None)?;
        Ok(active.then_some(config.model))
    })
}

pub fn remove_saved_model(
    store: &Store,
    id: &str,
) -> Result<()> {
    store.with(|db| {
        let mut settings = Settings::load(db)?;
        let index = settings.registry.model_index(id)?;
        if settings.registry.current.as_deref() == Some(id)
        {
            ensure!(
                !settings.api_selected(),
                "Сначала выберите другую модель"
            );
            settings.registry.current = None;
        }
        ensure!(
            settings.registry.models[index].manual,
            "Модель из каталога можно скрыть"
        );
        let model = settings.registry.models.remove(index);
        settings
            .registry
            .prune_unused_legacy(&model.provider);
        settings.persist(db, None)
    })
}

pub(crate) fn set_model_hidden(
    store: &Store,
    id: &str,
    hidden: bool,
) -> Result<()> {
    store.with(|db| {
        let mut settings = Settings::load(db)?;
        let index = settings.registry.model_index(id)?;
        let selected = settings.api_selected();
        settings.registry.models[index].hidden = hidden;
        let selection =
            settings.registry.repair_selection(selected);
        settings.persist(db, selection)
    })
}

pub(crate) fn providers(
    store: &Store,
) -> Result<Vec<ProviderSummary>> {
    store.with(|db| {
        let settings = Settings::load(db)?;
        let mut counts = HashMap::new();
        for model in settings
            .registry
            .models
            .iter()
            .filter(|model| !model.unavailable)
        {
            *counts
                .entry(model.provider.as_str())
                .or_insert(0) += 1;
        }
        let providers = settings
            .registry
            .providers
            .iter()
            .filter(|provider| !provider.disconnected)
            .map(|provider| ProviderSummary {
                id: provider.id.clone(),
                url: provider.url.clone(),
                has_key: !provider.key.is_empty(),
                http_private: provider.http_private,
                catalog: provider.catalog,
                model_count: counts
                    .get(provider.id.as_str())
                    .copied()
                    .unwrap_or(0),
            })
            .collect();
        if settings.needs_migration() {
            settings.persist(db, None)?;
        }
        Ok(providers)
    })
}

pub(super) fn provider_key(
    store: &Store,
    id: &str,
) -> Result<String> {
    store.with(|db| {
        Ok(Settings::load(db)?
            .registry
            .provider(id)?
            .key
            .clone())
    })
}

pub(crate) fn disconnect_provider(
    store: &Store,
    id: &str,
) -> Result<()> {
    store.with(|db| {
        let mut settings = Settings::load(db)?;
        let provider = settings
            .registry
            .providers
            .iter_mut()
            .find(|provider| {
                provider.id == id && !provider.disconnected
            })
            .context("Подключение API недоступно")?;
        provider.disconnected = true;
        provider.key.clear();
        provider.revision =
            provider.revision.wrapping_add(1);
        let selected = settings.api_selected();
        let selection =
            settings.registry.repair_selection(selected);
        settings.persist(db, selection)
    })
}

#[derive(Debug, PartialEq)]
pub(crate) enum ConnectResult {
    Connected {
        id: String,
        catalog: bool,
        model_count: usize,
    },
    Unsupported(String),
}

pub(crate) async fn connect_provider(
    store: Store,
    existing_id: Option<String>,
    mut config: ApiConfig,
) -> Result<ConnectResult> {
    let manual = config.model.trim().to_owned();
    ensure!(
        manual.len() <= 512
            && !manual.chars().any(char::is_control),
        "Недопустимый идентификатор модели"
    );
    config.model = "catalog".into();
    config = config.validate()?;
    let read = store.clone();
    let candidate = config.clone();
    let previous = runtime::blocking(move || {
        read.with(|db| {
            let settings = Settings::load(db)?;
            let previous = match existing_id {
                Some(id) => Some(
                    settings
                        .registry
                        .provider(&id)?
                        .clone(),
                ),
                None => settings
                    .registry
                    .providers
                    .iter()
                    .find(|provider| {
                        provider.matches(&candidate)
                            || (provider.disconnected
                                && provider.url
                                    == candidate.url)
                    })
                    .cloned(),
            };
            if settings.needs_migration() {
                settings.persist(db, None)?;
            }
            Ok(previous)
        })
    })
    .await?;
    if let Some(previous) = &previous
        && config.key.is_empty()
        && previous.url == config.url
    {
        config.key = previous.key.clone();
    }
    probe_and_save(store, previous, config, manual, false)
        .await
}

async fn probe_and_save(
    store: Store,
    previous: Option<Provider>,
    config: ApiConfig,
    manual: String,
    refreshing: bool,
) -> Result<ConnectResult> {
    let config = config.validate()?;
    let url = reqwest::Url::parse(&config.url)?;
    let host = url.host_str().unwrap_or_default();
    if matches!(
        host,
        "api.onefast.ai"
            | "openrouter.ai"
            | "generativelanguage.googleapis.com"
    ) {
        ensure!(
            !config.key.is_empty(),
            "Введите API-ключ провайдера"
        );
    }
    if host == "api.onefast.ai" {
        ensure!(
            config.key.starts_with("sk-")
                && config.key.len() > 3
                && config.key.len() <= 512
                && config
                    .key
                    .bytes()
                    .all(|byte| byte.is_ascii_graphic()),
            "Введите действительный API-ключ OneFast"
        );
    }
    ensure!(
        config.key.len() <= 4096
            && !config.key.chars().any(char::is_control),
        "Недопустимый API-ключ"
    );

    let use_known_manual = !manual.is_empty()
        && previous.as_ref().is_some_and(|provider| {
            provider.catalog == Some(false)
                && provider.matches(&config)
        });
    let catalog = if use_known_manual {
        None
    } else {
        match client::list_models(
            &config,
            reqwest::redirect::Policy::none(),
        )
        .await?
        {
            ModelCatalog::Models(models) => Some(models),
            ModelCatalog::Unsupported(reason) => {
                let keeping_manual = refreshing
                    && previous.as_ref().is_some_and(
                        |provider| {
                            provider.catalog != Some(true)
                        },
                    );
                if manual.is_empty() && !keeping_manual {
                    return Ok(ConnectResult::Unsupported(
                        reason,
                    ));
                }
                None
            }
        }
    };
    let has_catalog = catalog.is_some();

    runtime::blocking(move || store.with(|db| {
        let mut settings = Settings::load(db)?;
        let registry = &mut settings.registry;
        let id = if let Some(previous) = &previous {
            ensure!(registry.providers.iter().find(|provider| provider.id == previous.id) == Some(previous),
                "Подключение API изменилось. Обновите каталог");
            previous.id.clone()
        } else {
            ensure!(!registry.providers.iter().any(|provider| provider.matches(&config)),
                "Подключение API уже создано. Выберите его в списке");
            registry.provider_or_insert(&config)
        };
        let provider = registry.providers.iter_mut().find(|provider| provider.id == id)
            .context("Подключение API недоступно")?;
        if provider.url != config.url {
            registry.models.retain(|model| model.provider != id);
        }
        provider.url = config.url;
        provider.key = config.key;
        provider.http_private = config.http_private;
        provider.catalog = Some(has_catalog);
        provider.disconnected = false;
        provider.revision = provider.revision.wrapping_add(1);
        if let Some(models) = catalog {
            registry.merge_catalog(&id, models);
        } else if !manual.is_empty() && !registry.models.iter().any(|model| model.provider == id && model.model == manual) {
            registry.models.push(Model {
                id: uuid::Uuid::new_v4().to_string(),
                provider: id.clone(), model: manual, name: String::new(),
                manual: true, hidden: false, unavailable: false,
                input_token_limit: None, context_length: None,
            });
        }
        let model_count = registry.models.iter().filter(|model| model.provider == id && !model.unavailable).count();
        let selected = settings.api_selected();
        let selection = settings.registry.repair_selection(selected);
        settings.persist(db, selection)?;
        Ok(ConnectResult::Connected { id, catalog: has_catalog, model_count })
    })).await
}

pub(crate) async fn refresh_provider(
    store: Store,
    id: String,
) -> Result<ConnectResult> {
    let read = store.clone();
    let previous = runtime::blocking(move || {
        read.with(|db| {
            Ok(Settings::load(db)?
                .registry
                .provider(&id)?
                .clone())
        })
    })
    .await?;
    let config = previous.config("catalog");
    probe_and_save(
        store,
        Some(previous),
        config,
        String::new(),
        true,
    )
    .await
}

/// Пополняет каталог старого подключения один раз при открытии списка моделей.
pub(crate) async fn discover_migrated_catalogs(
    store: Store,
) -> Result<bool> {
    let read = store.clone();
    let pending = runtime::blocking(move || {
        read.with(|db| {
            let mut settings = Settings::load(db)?;
            let mut pending = Vec::new();
            for provider in &mut settings.registry.providers
            {
                if provider.disconnected
                    || provider.catalog.is_some()
                    || provider.discovery_attempted
                {
                    continue;
                }
                if provider
                    .config("catalog")
                    .validate()
                    .is_ok()
                {
                    provider.discovery_attempted = true;
                    pending.push(provider.id.clone());
                }
            }
            if !pending.is_empty()
                || settings.needs_migration()
            {
                settings.persist(db, None)?;
            }
            Ok(pending)
        })
    })
    .await?;
    let mut changed = false;
    for id in pending {
        match refresh_provider(store.clone(), id).await {
            Ok(ConnectResult::Connected { .. }) => {
                changed = true
            }
            Ok(ConnectResult::Unsupported(reason)) => {
                tracing::debug!("{reason}")
            }
            Err(error) => tracing::debug!(
                "Не удалось получить каталог сохранённого провайдера: {error:#}"
            ),
        }
    }
    Ok(changed)
}

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
