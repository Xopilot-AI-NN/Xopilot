// Описание: Выбранный провайдер один для чата и агента; локальный выбор не отправляет данные в сеть.
use super::{
    api_chat::{self, ApiConfig},
    db::Store,
    model_installer,
};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    future::Future,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio_util::sync::CancellationToken;

#[path = "generation_metrics.rs"]
pub(crate) mod metrics;

pub(crate) const LOCAL_CONTEXT_LIMIT: u64 =
    super::litert::CONTEXT_LIMIT;
pub(crate) const LOCAL_REPLY_LIMIT: u64 = 1024;

tokio::task_local! {
    static REASONING: Arc<Reasoning>;
}

/// Отдельный канал только для явно размеченного вывода провайдера.
pub(crate) struct Reasoning {
    send: Box<dyn Fn(&str) + Send + Sync>,
    remaining: Mutex<usize>,
}

impl Reasoning {
    pub(crate) async fn scope<T>(
        send: impl Fn(&str) + Send + Sync + 'static,
        future: impl Future<Output = T>,
    ) -> T {
        REASONING
            .scope(
                Arc::new(Self {
                    send: Box::new(send),
                    remaining: Mutex::new(32 * 1024),
                }),
                future,
            )
            .await
    }

    pub(crate) fn report(text: &str) {
        let _ = REASONING.try_with(|sink| sink.push(text));
    }

    pub(crate) fn push(&self, text: &str) {
        if let Ok(mut remaining) = self.remaining.lock() {
            let end = text.floor_char_boundary(
                text.len().min(*remaining),
            );
            if end > 0 {
                (self.send)(&text[..end]);
                *remaining -= end;
            }
        }
    }

    fn emitted(&self) -> bool {
        self.remaining
            .lock()
            .is_ok_and(|value| *value < 32 * 1024)
    }
}

#[derive(Clone, PartialEq)]
pub enum Configuration {
    Api(ApiConfig),
    Local { path: PathBuf, backend: String },
}
/// Разрешает явный выбор провайдера и устройства для запроса.
pub fn selected(store: &Store) -> Result<Configuration> {
    if api_chat::is_api_selected(store)? {
        let config =
            api_chat::selected_configuration(store)?;
        api_chat::require_chat(&config)?;
        return Ok(Configuration::Api(config));
    }
    let (filename, backend) = store.with(|db| {
        Ok((
            db.get_setting("chat_model")?
                .unwrap_or_default(),
            db.get_setting("llm_backend")?
                .unwrap_or_else(|| "auto".into()),
        ))
    })?;
    let spec = model_installer::model(&filename)
        .context("Выберите модель перед отправкой")?;
    ensure!(
        super::litert::available(),
        "LiteRT отсутствует в сборке"
    );
    ensure!(
        ["auto", "cpu", "gpu"].contains(&backend.as_str()),
        "Неизвестное устройство вычислений"
    );
    Ok(Configuration::Local {
        path: model_installer::installed_path(spec)?,
        backend,
    })
}
/// Проверяю аудиовозможности до открытия микрофона. Крупные текстовые Gemma не получают WAV.
pub fn audio_configuration(
    store: &Store,
) -> Result<Configuration> {
    let config = selected(store)?;
    if let Configuration::Local { path, .. } = &config {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        ensure!(
            name.contains("e2b")
                || name.contains("e4b")
                || name.contains("12b"),
            "Для диктовки и Live выберите аудиомодель Gemma E2B, E4B или 12B Unified"
        );
    }
    Ok(config)
}

/// Возвращает название действительно доступной модели для строки ввода.
pub fn label(store: &Store) -> Result<(String, bool)> {
    if api_chat::is_api_selected(store)? {
        return Ok((
            api_chat::configuration(store)?.model,
            false,
        ));
    }
    let filename = store.with(|db| {
        Ok(db
            .get_setting("chat_model")?
            .unwrap_or_default())
    })?;
    Ok((
        model_installer::model(&filename)
            .ok()
            .filter(|m| {
                model_installer::installed_path(*m).is_ok()
            })
            .map(|m| m.name.to_owned())
            .unwrap_or_default(),
        true,
    ))
}
/// Выполняет запрос выбранной модели и возвращает итоговый текст.
pub async fn reply(
    config: Configuration,
    messages: Vec<Value>,
    token: CancellationToken,
    updates: tokio::sync::mpsc::UnboundedSender<String>,
) -> Result<String> {
    match config {
        Configuration::Api(config) => {
            api_chat::generate_reply(
                config, messages, token, updates,
            )
            .await
        }
        Configuration::Local { path, backend } => {
            let messages =
                super::context_compaction::compact(
                    messages,
                );
            let automatic = backend == "auto";
            let (chosen, reason) = if automatic {
                if let Some(loaded) =
                    super::litert::loaded_backend(&path)
                {
                    (loaded, "Повторно используем загруженную модель".into())
                } else {
                    // Освобождаем прежнюю модель до замера: её VRAM не должна мешать новому выбору.
                    super::litert::unload()?;
                    let size = path.metadata()?.len();
                    let (chosen, reason) =
                        super::compute::choose(size).await;
                    (chosen.into(), reason)
                }
            } else {
                (
                    backend,
                    "Устройство выбрано вручную".into(),
                )
            };
            let loading =
                super::litert::loaded_backend(&path)
                    .as_deref()
                    != Some(chosen.as_str());
            super::compute::set(&chosen, &reason, loading);
            let mut result = attempt(
                path.clone(),
                chosen.clone(),
                messages.clone(),
                token.clone(),
                updates.clone(),
            )
            .await;
            if automatic
                && chosen == "gpu"
                && result.0.is_err()
                && !result.1
                && !REASONING
                    .try_with(|sink| sink.emitted())
                    .unwrap_or(false)
                && !token.is_cancelled()
            {
                super::compute::set(
                    "cpu",
                    "GPU не запустился; автоматически переходим на CPU",
                    true,
                );
                result = attempt(
                    path,
                    "cpu".into(),
                    messages,
                    token,
                    updates,
                )
                .await;
                super::compute::set(
                    "cpu",
                    "GPU недоступен; используется CPU",
                    false,
                );
            } else {
                super::compute::set(
                    &chosen, &reason, false,
                );
            }
            result.0
        }
    }
}

/// Пересылает токены и отмечает первый вывод: после него повторный запуск запрещён.
async fn attempt(
    path: PathBuf,
    backend: String,
    messages: Vec<Value>,
    token: CancellationToken,
    updates: tokio::sync::mpsc::UnboundedSender<String>,
) -> (Result<String>, bool) {
    let (tx, mut rx) =
        tokio::sync::mpsc::unbounded_channel::<String>();
    let relay = tokio::spawn(async move {
        let mut emitted = false;
        while let Some(text) = rx.recv().await {
            emitted |= !text.is_empty();
            let _ = updates.send(text);
        }
        emitted
    });
    let measuring = metrics::enabled();
    let estimated_input = measuring
        .then(|| metrics::estimate_input(&messages));
    let reasoning = REASONING.try_with(Arc::clone).ok();
    let result = super::runtime::blocking(move || {
        super::litert::generate_measured(
            path,
            backend,
            messages,
            token,
            tx,
            LOCAL_REPLY_LIMIT as i32,
            reasoning.as_deref(),
        )
    })
    .await;
    let emitted = relay.await.unwrap_or(true);
    let result = result.map(|(answer, tokens, elapsed)| {
        if let Some(estimated) = estimated_input {
            let context = tokens.map_or(
                metrics::ContextTokens::EstimatedText(
                    estimated,
                ),
                |used| metrics::ContextTokens::Resident {
                    used,
                    estimated_input: estimated,
                },
            );
            let output = metrics::estimate_text(&answer);
            metrics::record(metrics::Metrics {
                context,
                limit: Some(LOCAL_CONTEXT_LIMIT),
                rate: metrics::Rate::observed(
                    None, &answer, elapsed,
                ),
                output: (output > 0).then_some(
                    metrics::OutputTokens {
                        tokens: output,
                        exact: false,
                    },
                ),
                elapsed: Some(elapsed),
                input_rate: None,
            });
        }
        answer
    });
    (result, emitted)
}
