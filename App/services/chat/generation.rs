// Описание: Выбранный провайдер один для чата и агента; локальный выбор не отправляет данные в сеть.
use super::{
    api_chat::{self, ApiConfig},
    db::Store,
    model_installer,
};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{future::Future, path::PathBuf, sync::Mutex};
use tokio_util::sync::CancellationToken;

#[path = "generation_metrics.rs"]
pub(crate) mod metrics;

pub(crate) const LOCAL_CONTEXT_LIMIT: u64 =
    super::litert::CONTEXT_LIMIT;
pub(crate) const LOCAL_REPLY_LIMIT: u64 = 1024;

tokio::task_local! {
    static SUMMARY: ReasoningSummary;
}

/// Отдельный канал только для публичных сводок провайдера.
pub(crate) struct ReasoningSummary {
    effort: Option<api_chat::reasoning::Effort>,
    send: Box<dyn Fn(&str) + Send + Sync>,
    remaining: Mutex<usize>,
}

impl ReasoningSummary {
    pub(crate) fn enabled() -> bool {
        SUMMARY.try_with(|_| ()).is_ok()
    }

    pub(crate) fn effort()
    -> Option<api_chat::reasoning::Effort> {
        SUMMARY
            .try_with(|scope| scope.effort)
            .ok()
            .flatten()
    }

    pub(crate) async fn scope<T>(
        effort: Option<api_chat::reasoning::Effort>,
        send: impl Fn(&str) + Send + Sync + 'static,
        future: impl Future<Output = T>,
    ) -> T {
        SUMMARY
            .scope(
                Self {
                    effort,
                    send: Box::new(send),
                    remaining: Mutex::new(32 * 1024),
                },
                future,
            )
            .await
    }

    pub(crate) fn report(text: &str) {
        let _ = SUMMARY.try_with(|sink| {
            if let Ok(mut remaining) = sink.remaining.lock()
            {
                let end = text.floor_char_boundary(
                    text.len().min(*remaining),
                );
                if end > 0 {
                    (sink.send)(&text[..end]);
                    *remaining -= end;
                }
            }
        });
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
    local(&filename, backend)
}

fn local(
    filename: &str,
    backend: String,
) -> Result<Configuration> {
    let spec = model_installer::model(filename)
        .context("Выберите модель перед отправкой")?;
    ensure!(
        super::litert::available(),
        "LiteRT отсутствует в сборке"
    );
    ensure!(
        ["auto", "cpu", "gpu"].contains(&backend.as_str())
            || (backend == "npu"
                && super::litert::npu_backend_supported()),
        "Неизвестное устройство вычислений"
    );
    Ok(Configuration::Local {
        path: model_installer::installed_path(spec)?,
        backend,
    })
}
pub fn live_choice(store: &Store) -> Result<String> {
    store.with(|db| {
        Ok(db
            .get_setting("live_model")?
            .unwrap_or_else(|| "chat".into()))
    })
}

fn audio_local(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("e2b")
        || name.contains("e4b")
        || name.contains("12b")
}

/// В панели разговора показываем сервер без имени пользователя, пути и параметров API.
pub(crate) fn live_api_label(
    account: &str,
    model: &str,
    url: &str,
) -> String {
    let mut label = if account.is_empty() {
        format!("API · {model}")
    } else {
        format!("API · {account} · {model}")
    };
    if let Ok(url) = reqwest::Url::parse(url)
        && matches!(url.scheme(), "https" | "http")
    {
        label.push_str(" · ");
        label.push_str(&url.origin().ascii_serialization());
    }
    label
}

#[test]
fn live_labels_show_only_the_provider_origin() {
    assert_eq!(
        live_api_label(
            "Work",
            "voice",
            "https://user:private@example.org:9443/path?token=private#test",
        ),
        "API · Work · voice · https://example.org:9443"
    );
    for invalid in ["invalid", "file:///private"] {
        assert_eq!(
            live_api_label("", "voice", invalid),
            "API · voice"
        );
    }
}

pub fn live_models(
    store: &Store,
) -> Result<Vec<(String, String)>> {
    let mut choices = Vec::new();
    if super::litert::available() {
        for spec in model_installer::MODELS {
            if audio_local(spec.filename)
                && model_installer::installed_path(*spec)
                    .is_ok()
            {
                choices.push((
                    format!("local:{}", spec.filename),
                    format!("LiteRT · {}", spec.name),
                ));
            }
        }
    }
    for m in api_chat::saved_models(store)? {
        if api_chat::image_generation::is_image_model(
            &m.model,
        ) {
            continue;
        }
        choices.push((
            format!("api:{}", m.id),
            live_api_label(&m.account, &m.model, &m.url),
        ));
    }
    Ok(choices)
}

/// Проверяю аудиовозможности до открытия микрофона. Крупные текстовые Gemma не получают WAV.
pub fn audio_configuration(
    store: &Store,
) -> Result<Configuration> {
    let choice = live_choice(store)?;
    let config = if choice == "chat" {
        selected(store)?
    } else if let Some(id) = choice.strip_prefix("api:") {
        let config =
            api_chat::saved_configuration(store, id)?;
        api_chat::require_chat(&config)?;
        Configuration::Api(config)
    } else {
        let filename = choice
            .strip_prefix("local:")
            .context("Выберите модель Live заново")?;
        let backend = store.with(|db| {
            Ok(db
                .get_setting("llm_backend")?
                .unwrap_or_else(|| "auto".into()))
        })?;
        local(filename, backend)?
    };
    if let Configuration::Local { path, .. } = &config {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        ensure!(
            audio_local(name),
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
    reply_measured(config, messages, token, updates, None)
        .await
}

pub(crate) async fn reply_measured(
    config: Configuration,
    messages: Vec<Value>,
    token: CancellationToken,
    updates: tokio::sync::mpsc::UnboundedSender<String>,
    metrics: Option<&metrics::Accumulator>,
) -> Result<String> {
    Ok(chat_reply_measured(
        config, messages, token, updates, metrics, false,
    )
    .await?
    .text)
}

pub(crate) async fn chat_reply_measured(
    config: Configuration,
    messages: Vec<Value>,
    token: CancellationToken,
    updates: tokio::sync::mpsc::UnboundedSender<String>,
    metrics: Option<&metrics::Accumulator>,
    allow_inline: bool,
) -> Result<api_chat::ChatReply> {
    match config {
        Configuration::Api(config) => {
            api_chat::generate_chat_reply(
                config,
                messages,
                token,
                updates,
                allow_inline,
                metrics,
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
                metrics,
            )
            .await;
            if automatic
                && chosen == "gpu"
                && result.0.is_err()
                && !result.1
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
                    metrics,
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
            result.0.map(Into::into)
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
    metrics: Option<&metrics::Accumulator>,
) -> (Result<String>, bool) {
    let (tx, mut rx) =
        tokio::sync::mpsc::unbounded_channel::<String>();
    let measured = metrics.map(|accumulator| {
        (
            accumulator,
            metrics::estimate_input(&messages, &[]),
        )
    });
    let live = measured.map(|(accumulator, input)| {
        accumulator.begin(input)
    });
    let relay = tokio::spawn(async move {
        let mut emitted = false;
        while let Some(text) = rx.recv().await {
            if let Some(stream) = &live {
                stream.push(&text);
            }
            emitted |= !text.is_empty();
            let _ = updates.send(text);
        }
        emitted
    });
    let result = super::runtime::blocking(move || {
        super::litert::generate_measured(
            path,
            backend,
            messages,
            token,
            tx,
            LOCAL_REPLY_LIMIT as i32,
        )
    })
    .await;
    let emitted = relay.await.unwrap_or(true);
    let result = result.map(|(answer, tokens, elapsed)| {
        if let Some((accumulator, estimated)) = measured {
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
            accumulator.record(metrics::Metrics {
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
                cached_input: None,
            });
        }
        answer
    });
    (result, emitted)
}
