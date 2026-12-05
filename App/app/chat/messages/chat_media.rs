use super::chat_media_source::{self as media, Format};
use crate::services;
use anyhow::{Context, Result, ensure};
use base64::Engine;
use dioxus::prelude::*;
use reqwest::Url;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

#[derive(Clone, PartialEq)]
enum Source {
    Local { name: String, path: String },
    Remote(Url),
}

impl Source {
    async fn read(self, format: Format) -> Result<Vec<u8>> {
        match self {
            Self::Local { name, path } => {
                services::runtime::blocking(move || {
                    media::read_local(
                        &materials()?,
                        &name,
                        Path::new(&path),
                        format,
                    )
                })
                .await
            }
            Self::Remote(url) => {
                media::download(url, format).await
            }
        }
    }

    async fn open(self, format: Format) -> Result<()> {
        match self {
            Self::Remote(url) => {
                services::platform_links::open(url.as_str())
            }
            // Launch the app registered for our checked MIME, not a generic path/URI handler.
            Self::Local { name, path } => {
                let path = services::runtime::blocking(
                    move || {
                        let path = PathBuf::from(path);
                        media::read_local(
                            &materials()?,
                            &name,
                            &path,
                            format,
                        )?;
                        Ok(path)
                    },
                )
                .await?;
                use gtk::gio::{
                    AppInfo, AppLaunchContext, File,
                    prelude::*,
                };
                let app = AppInfo::default_for_type(format.mime(), false)
                    .context("Для этого типа медиа не назначено внешнее приложение")?;
                app.launch(
                    &[File::for_path(path)],
                    None::<&AppLaunchContext>,
                )?;
                Ok(())
            }
        }
    }
}

fn materials() -> Result<PathBuf> {
    Ok(services::paths::app_data_dir()?.join("materials"))
}

pub(super) fn cards(
    markdown: Option<&str>,
    attachments: &[(String, String)],
) -> Element {
    let links = markdown
        .map_or_else(Vec::new, media::markdown_media);
    rsx! {
        for (index, (name, path, format)) in attachments.iter().filter_map(|(name, path)| {
            Some((name, path, Format::from_name(name)?))
        }).enumerate() {
            MediaCard {
                key: "attachment-{index}-{path}", label: name.clone(), format,
                source: Source::Local { name: name.clone(), path: path.clone() },
            }
        }
        for (url, format) in links {
            MediaCard {
                key: "url-{url}", format,
                label: format!("{} — {}", url.domain().unwrap_or_default(), url.path().rsplit('/').next().unwrap_or_default()),
                source: Source::Remote(url),
            }
        }
    }
}

async fn acknowledge(
    bridge: &mut document::Eval,
) -> Result<()> {
    let deadline = {
        let _entered = services::runtime::runtime().enter();
        tokio::time::sleep(Duration::from_secs(12))
    };
    tokio::select! {
        result = bridge.recv::<bool>() => ensure!(result.unwrap_or(false), "WebKit не принял медиа"),
        _ = deadline => anyhow::bail!("WebKit не ответил при загрузке медиа"),
    }
    Ok(())
}

async fn transfer(
    id: String,
    format: Format,
    bytes: Vec<u8>,
) -> Result<()> {
    let mut bridge =
        document::eval(include_str!("chat_media.js"));
    let result = async {
        bridge.send(serde_json::json!({"id": id, "mime": format.mime(), "length": bytes.len()}))?;
        acknowledge(&mut bridge).await?;
        // Bound each IPC payload and wait for WebKit before sending the next one.
        for chunk in bytes.chunks(192 * 1024) {
            bridge.send(base64::engine::general_purpose::STANDARD.encode(chunk))?;
            acknowledge(&mut bridge).await?;
        }
        drop(bytes);
        bridge.send(serde_json::Value::Null)?;
        acknowledge(&mut bridge).await
    }.await;
    if result.is_err() {
        let _ = bridge.send(false);
    }
    result
}

#[component]
fn MediaCard(
    label: String,
    source: Source,
    format: Format,
) -> Element {
    static LOAD_SLOT: tokio::sync::Semaphore =
        tokio::sync::Semaphore::const_new(1);
    let id = use_hook(|| {
        format!("chat-media-{}", uuid::Uuid::new_v4())
    });
    let cancellation = use_hook(CancellationToken::new);
    use_drop({
        let cancellation = cancellation.clone();
        move || cancellation.cancel()
    });
    let mut loading = use_signal(|| false);
    let mut opening = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let remote = matches!(source, Source::Remote(_));

    rsx! {
        section { id: id.clone(), class: "chat-media", "aria-label": "Медиа: {label}",
            style: "margin-block: 8px; overflow-wrap: anywhere; white-space: normal",
            div { "{label}" }
            if format.video() {
                video { controls: true, playsinline: true, preload: "metadata", hidden: true, style: "max-width: 100%; max-height: 65vh", "aria-label": "{label}" }
            } else {
                audio { controls: true, preload: "metadata", hidden: true, style: "max-width: 100%", "aria-label": "{label}" }
            }
            div { class: "chat-media-actions", style: "display: flex; flex-wrap: wrap; gap: 6px",
                span { "data-chat-media-load": "",
                button { class: "button", disabled: *loading.read(),
                    onclick: {
                        let (id, source, cancellation) = (id.clone(), source.clone(), cancellation.clone());
                        move |_| {
                            let Ok(permit) = LOAD_SLOT.try_acquire() else {
                                if !*loading.peek() { error.set(Some("Дождитесь загрузки другого медиа".into())); }
                                return;
                            };
                            let (id, source, cancellation) = (id.clone(), source.clone(), cancellation.clone());
                            error.set(None);
                            loading.set(true);
                            spawn(async move {
                                let result = async {
                                    let bytes = services::runtime::background(async move {
                                        tokio::select! {
                                            _ = cancellation.cancelled() => anyhow::bail!("Загрузка отменена"),
                                            result = source.read(format) => result,
                                        }
                                    }).await?;
                                    transfer(id, format, bytes).await
                                }.await;
                                drop(permit);
                                loading.set(false);
                                if let Err(failure) = result { error.set(Some(failure.to_string())); }
                            });
                        }
                    },
                    if *loading.read() { "Загрузка…" } else if remote { "Загрузить HTTPS-медиа" } else { "Подготовить плеер" }
                }
                }
                button { class: "button", disabled: *opening.read(),
                    onclick: move |_| {
                        if *opening.peek() { return; }
                        let source = source.clone();
                        error.set(None);
                        opening.set(true);
                        spawn(async move {
                            let result = source.open(format).await;
                            opening.set(false);
                            if let Err(failure) = result { error.set(Some(failure.to_string())); }
                        });
                    },
                    "Открыть внешне"
                }
            }
            div { "data-chat-media-status": "", role: "status" }
            if let Some(error) = error.read().as_ref() {
                small { role: "alert", "{error}" }
            }
        }
    }
}
