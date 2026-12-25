// Описание: Материалы из истории текущего профиля с хранением в SQLCipher, миниатюрами и предпросмотром.
use crate::{
    app::{
        i18n::tr,
        shared::icons,
        state::{self, AppState},
        theme::background,
    },
    services,
};
use base64::{Engine, prelude::BASE64_STANDARD};
use dioxus::prelude::*;
use std::{io::Cursor, sync::Arc};

const MAX_DB_BLOB_BYTES: usize = 20 * 1024 * 1024;
const MAX_TEXT_PREVIEW_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq)]
struct MaterialItem {
    name: String,
    path: String,
    mime: String,
    size: i64,
    thumbnail: Option<String>,
    in_db: bool,
    kind: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
enum PreviewContent {
    Image { data_url: String, raw: Vec<u8> },
    Text { text: String, truncated: bool },
    Binary { mime: String },
}

fn guess_mime(name: &str) -> &'static str {
    let ext = name
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "md" | "markdown" => "text/markdown",
        "txt" | "log" => "text/plain",
        "json" => "application/json",
        "csv" => "text/csv",
        "rs" | "py" | "js" | "ts" | "tsx" | "jsx"
        | "css" | "html" | "toml" | "yaml" | "yml"
        | "sh" | "c" | "cpp" | "h" => "text/plain",
        "mp3" | "wav" | "ogg" | "flac" => "audio/mpeg",
        "mp4" | "webm" | "mov" | "mkv" => "video/mp4",
        _ => "application/octet-stream",
    }
}

fn classify_kind(name: &str, mime: &str) -> &'static str {
    if mime.starts_with("image/") {
        return "image";
    }
    if mime.starts_with("audio/")
        || mime.starts_with("video/")
    {
        return "media";
    }
    let ext = name
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(
        ext.as_str(),
        "rs" | "py"
            | "js"
            | "ts"
            | "tsx"
            | "jsx"
            | "css"
            | "html"
            | "json"
            | "toml"
            | "yaml"
            | "yml"
            | "sh"
            | "c"
            | "cpp"
            | "h"
    ) {
        return "code";
    }
    "doc"
}

fn format_size(bytes: i64) -> String {
    if bytes <= 0 {
        return String::new();
    }
    if bytes < 1024 {
        format!("{bytes} Б")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} КБ", bytes as f64 / 1024.0)
    } else {
        format!(
            "{:.1} МБ",
            bytes as f64 / (1024.0 * 1024.0)
        )
    }
}

fn make_thumbnail(bytes: &[u8]) -> Option<String> {
    let reader =
        image::ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .ok()?;
    let img = reader.decode().ok()?;
    let thumb = img.thumbnail(160, 160).to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(
        &mut out, 78,
    )
    .encode_image(&thumb)
    .ok()?;
    Some(format!(
        "data:image/jpeg;base64,{}",
        BASE64_STANDARD.encode(out)
    ))
}

fn is_text_like(name: &str, mime: &str) -> bool {
    mime.starts_with("text/")
        || mime == "application/json"
        || matches!(classify_kind(name, mime), "code")
}

fn icon_for_kind(kind: &str) -> &'static str {
    match kind {
        "image" => "image",
        "code" => "code",
        "media" => "perm_media",
        _ => "description",
    }
}

/// Загружает список материалов, автоматически кэшируя файлы с диска в SQLCipher.
fn load_and_sync_materials(
    store: &services::db::Store,
) -> anyhow::Result<Vec<MaterialItem>> {
    let list = store.with(|db| Ok(db.list_materials()?))?;
    let mut items = Vec::with_capacity(list.len());
    for (name, path) in list {
        let meta = store
            .with(|db| Ok(db.get_material_meta(&path)?))?;
        if let Some((db_name, mime, size, thumbnail)) = meta
        {
            let kind = classify_kind(&db_name, &mime);
            items.push(MaterialItem {
                name: db_name,
                path,
                mime,
                size,
                thumbnail,
                in_db: true,
                kind,
            });
            continue;
        }
        let mime = guess_mime(&name).to_owned();
        let kind = classify_kind(&name, &mime);
        if let Ok(meta_fs) = std::fs::metadata(&path)
            && meta_fs.is_file()
            && (meta_fs.len() as usize) <= MAX_DB_BLOB_BYTES
            && let Ok(bytes) = std::fs::read(&path)
        {
            let thumbnail = if kind == "image" {
                make_thumbnail(&bytes)
            } else {
                None
            };
            let _ = store.with(|db| {
                db.put_material_blob(
                    &path,
                    &name,
                    &mime,
                    &bytes,
                    thumbnail.as_deref(),
                )?;
                Ok(())
            });
            items.push(MaterialItem {
                name,
                path,
                mime,
                size: bytes.len() as i64,
                thumbnail,
                in_db: true,
                kind,
            });
        } else {
            let size = std::fs::metadata(&path)
                .map(|m| m.len() as i64)
                .unwrap_or(0);
            items.push(MaterialItem {
                name,
                path,
                mime,
                size,
                thumbnail: None,
                in_db: false,
                kind,
            });
        }
    }
    Ok(items)
}

/// Ищет вложения текущего профиля, хранит их в БД и показывает миниатюры и предпросмотр.
#[component]
pub fn build_materials() -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut materials =
        use_signal(Vec::<MaterialItem>::new);
    let mut query = use_signal(String::new);
    let mut filter = use_signal(|| "all".to_owned());
    let mut selected =
        use_signal(
            || None::<(MaterialItem, PreviewContent)>,
        );
    let mut renaming =
        use_signal(|| None::<(String, String)>);
    let mut busy = use_signal(|| false);

    use_future(move || async move {
        let result = async {
            let store = state::store(state)?;
            let items =
                services::runtime::blocking(move || {
                    load_and_sync_materials(&store)
                })
                .await?;
            materials.set(items);
            Ok(())
        }
        .await;
        state::report(state, result);
    });

    let mut open_preview = move |item: MaterialItem| {
        if *busy.peek() {
            return;
        }
        busy.set(true);
        spawn(async move {
            let result = async {
                let store = state::store(state)?;
                let item_clone = item.clone();
                let preview = services::runtime::blocking(
                    move || -> anyhow::Result<PreviewContent> {
                        let blob = store.with(|db| {
                            Ok(db.get_material_blob(&item_clone.path)?)
                        })?;
                        let (mime, bytes) = match blob {
                            Some((_, m, b)) => (m, b),
                            None => {
                                let b = std::fs::read(&item_clone.path)?;
                                (item_clone.mime.clone(), b)
                            }
                        };
                        if mime.starts_with("image/") {
                            let url = format!(
                                "data:{mime};base64,{}",
                                BASE64_STANDARD.encode(&bytes)
                            );
                            Ok(PreviewContent::Image {
                                data_url: url,
                                raw: bytes,
                            })
                        } else if is_text_like(&item_clone.name, &mime) {
                            let truncated =
                                bytes.len() > MAX_TEXT_PREVIEW_BYTES;
                            let slice = if truncated {
                                &bytes[..MAX_TEXT_PREVIEW_BYTES]
                            } else {
                                &bytes[..]
                            };
                            Ok(PreviewContent::Text {
                                text: String::from_utf8_lossy(slice)
                                    .into_owned(),
                                truncated,
                            })
                        } else {
                            Ok(PreviewContent::Binary { mime })
                        }
                    },
                )
                .await?;
                selected.set(Some((item, preview)));
                Ok(())
            }
            .await;
            busy.set(false);
            state::report(state, result);
        });
    };

    let needle = query.read().to_lowercase();
    let active_filter = filter.read().clone();
    let filtered: Vec<MaterialItem> = materials
        .read()
        .iter()
        .filter(|item| {
            item.name.to_lowercase().contains(&needle)
                && (active_filter == "all"
                    || item.kind == active_filter)
        })
        .cloned()
        .collect();

    rsx! {
        div { class: "materials-toolbar",
            label {
                class: "outlined-search",
                icons::build_icon { name: "search" }
                input {
                    placeholder: tr("Поиск материалов"),
                    value: "{query}",
                    oninput: move |e| query.set(e.value()),
                }
            }
            div { class: "materials-filters",
                for (key, label) in [
                    ("all", "Все"),
                    ("image", "Изображения"),
                    ("doc", "Документы"),
                    ("code", "Код"),
                    ("media", "Медиа"),
                ] {
                    button {
                        class: if active_filter == key { "chip active" } else { "chip" },
                        r#type: "button",
                        onclick: move |_| filter.set(key.into()),
                        {tr(label)}
                    }
                }
            }
        }

        if let Some((item, preview)) = selected.read().clone() {
            div { class: "material-preview-card",
                div { class: "material-preview-head",
                    strong { "{item.name}" }
                    div { class: "material-actions",
                        if let PreviewContent::Image { raw, .. } = &preview {
                            button {
                                class: "button",
                                r#type: "button",
                                disabled: *busy.read(),
                                onclick: {
                                    let raw = raw.clone();
                                    move |_| {
                                        if *busy.peek() { return; }
                                        busy.set(true);
                                        let raw = raw.clone();
                                        spawn(async move {
                                            let result = async {
                                                let store = state::store(state)?;
                                                let normalized = services::runtime::blocking(move || background::normalize(&raw)).await?;
                                                let mut next = state.peek().background.as_ref().clone();
                                                next.image = normalized;
                                                next.enabled = true;
                                                let next = Arc::new(next);
                                                let written = next.clone();
                                                services::runtime::blocking(move || store.write(background::KEY, written.as_ref())).await?;
                                                state.write().background = next;
                                                Ok(())
                                            }.await;
                                            busy.set(false);
                                            state::report(state, result);
                                        });
                                    }
                                },
                                {tr("Сделать фоном")}
                            }
                        }
                        if let PreviewContent::Text { text, .. } = &preview {
                            button {
                                class: "button",
                                r#type: "button",
                                onclick: {
                                    let text = text.clone();
                                    move |_| {
                                        if let Ok(js) = serde_json::to_string(&text) {
                                            let _ = document::eval(&format!("navigator.clipboard?.writeText({js})"));
                                        }
                                    }
                                },
                                {tr("Копировать")}
                            }
                        }
                        button {
                            class: "plain-icon",
                            r#type: "button",
                            "aria-label": tr("Закрыть"),
                            onclick: move |_| selected.set(None),
                            icons::build_icon { name: "close" }
                        }
                    }
                }
                match preview {
                    PreviewContent::Image { data_url, .. } => rsx! {
                        img { class: "material-preview-image", src: "{data_url}", alt: "{item.name}" }
                    },
                    PreviewContent::Text { text, truncated } => rsx! {
                        pre { class: "material-preview-text", "{text}" }
                        if truncated {
                            small { class: "muted", {tr("Показаны первые 64 КБ файла.")} }
                        }
                    },
                    PreviewContent::Binary { mime } => rsx! {
                        p { class: "notice", "Предпросмотр недоступен для типа {mime}." }
                    },
                }
            }
        }

        div {
            class: "catalog-list",
            for item in filtered {
                {
                    let item_open = item.clone();
                    let item_del = item.clone();
                    let item_ren = item.clone();
                    let size_text = format_size(item.size);
                    let is_renaming = renaming
                        .read()
                        .as_ref()
                        .is_some_and(|(p, _)| p == &item.path);
                    rsx! {
                        div {
                            class: "catalog-row",
                            if let Some(thumb) = &item.thumbnail {
                                img { class: "material-thumb", src: "{thumb}", alt: "" }
                            } else {
                                icons::build_icon { name: icon_for_kind(item.kind) }
                            }
                            if is_renaming {
                                input {
                                    class: "outlined-search",
                                    value: "{renaming.read().as_ref().map(|(_, n)| n.as_str()).unwrap_or(\"\")}",
                                    oninput: move |e| {
                                        let path = item_ren.path.clone();
                                        renaming.set(Some((path, e.value())));
                                    },
                                }
                                button {
                                    class: "plain-icon",
                                    r#type: "button",
                                    onclick: move |_| {
                                        let Some((path, new_name)) = renaming.peek().clone() else { return; };
                                        let trimmed = new_name.trim().to_owned();
                                        if trimmed.is_empty() { return; }
                                        renaming.set(None);
                                        spawn(async move {
                                            let result = async {
                                                let store = state::store(state)?;
                                                let p2 = path.clone();
                                                let n2 = trimmed.clone();
                                                services::runtime::blocking(move || {
                                                    store.with(|db| { db.rename_material_blob(&p2, &n2)?; Ok(()) })
                                                }).await?;
                                                materials.with_mut(|list| {
                                                    if let Some(m) = list.iter_mut().find(|m| m.path == path) {
                                                        m.name = trimmed;
                                                    }
                                                });
                                                Ok(())
                                            }.await;
                                            state::report(state, result);
                                        });
                                    },
                                    icons::build_icon { name: "check" }
                                }
                            } else {
                                span {
                                    class: "catalog-copy",
                                    onclick: move |_| open_preview(item_open.clone()),
                                    strong {
                                        "{item.name}"
                                        if item.in_db {
                                            span { class: "material-badge", "БД" }
                                        }
                                    }
                                    small {
                                        if size_text.is_empty() {
                                            "{item.path}"
                                        } else {
                                            "{size_text} · {item.path}"
                                        }
                                    }
                                }
                                div { class: "material-actions",
                                    button {
                                        class: "plain-icon",
                                        r#type: "button",
                                        title: tr("Переименовать"),
                                        onclick: move |_| renaming.set(Some((item_ren.path.clone(), item_ren.name.clone()))),
                                        icons::build_icon { name: "edit" }
                                    }
                                    if item.in_db {
                                        button {
                                            class: "plain-icon",
                                            r#type: "button",
                                            title: tr("Удалить из БД"),
                                            onclick: move |_| {
                                                let path = item_del.path.clone();
                                                spawn(async move {
                                                    let result = async {
                                                        let store = state::store(state)?;
                                                        let p2 = path.clone();
                                                        services::runtime::blocking(move || {
                                                            store.with(|db| { db.delete_material_blob(&p2)?; Ok(()) })
                                                        }).await?;
                                                        materials.with_mut(|list| {
                                                            if let Some(m) = list.iter_mut().find(|m| m.path == path) {
                                                                m.in_db = false;
                                                                m.thumbnail = None;
                                                            }
                                                        });
                                                        Ok(())
                                                    }.await;
                                                    state::report(state, result);
                                                });
                                            },
                                            icons::build_icon { name: "delete_outline" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if materials.read().is_empty() {
            p {
                class: "notice dialog-empty",
                "Здесь появятся ваши материалы. Прикрепите файл к сообщению."
            }
        }
    }
}
