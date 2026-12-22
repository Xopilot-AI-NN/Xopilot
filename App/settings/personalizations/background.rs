use crate::{
    app::{
        i18n::tr,
        shared::icons,
        state::{self, AppState},
        theme::background::{self, Background},
    },
    services,
};
use dioxus::{html::HasFileData, prelude::*};
use std::sync::Arc;

async fn save(
    mut state: Signal<AppState>,
    store: services::db::Store,
    value: Background,
) -> anyhow::Result<()> {
    let value = Arc::new(value);
    let written = value.clone();
    services::runtime::blocking(move || {
        store.write(background::KEY, written.as_ref())
    })
    .await?;
    state.write().background = value;
    Ok(())
}

fn update(
    state: Signal<AppState>,
    mut working: Signal<bool>,
    change: impl FnOnce(&mut Background) + 'static,
) {
    if *working.peek() {
        return;
    }
    working.set(true);
    spawn(async move {
        let result = async {
            let store = state::store(state)?;
            let mut value =
                state.peek().background.as_ref().clone();
            change(&mut value);
            save(state, store, value).await
        }
        .await;
        working.set(false);
        state::report(state, result);
    });
}

fn import_file(
    state: Signal<AppState>,
    mut working: Signal<bool>,
    path: std::path::PathBuf,
) {
    if *working.peek() {
        return;
    }
    working.set(true);
    spawn(async move {
        let result = async {
            let store = state::store(state)?;
            let image =
                services::runtime::blocking(move || {
                    background::from_file(&path)
                })
                .await?;
            let mut value =
                state.peek().background.as_ref().clone();
            value.image = image;
            value.enabled = true;
            save(state, store, value).await
        }
        .await;
        working.set(false);
        state::report(state, result);
    });
}

#[component]
pub fn BackgroundSettings() -> Element {
    let state = use_context::<Signal<AppState>>();
    let mut working = use_signal(|| false);
    let mut expanded = use_signal(|| false);
    let mut opacity_preview = use_signal(|| None::<u8>);
    let mut blur_preview = use_signal(|| None::<u8>);
    let mut brightness_preview = use_signal(|| None::<u8>);
    let mut saturation_preview = use_signal(|| None::<u8>);
    let background =
        use_memo(move || state.read().background.clone());
    use_future(move || async move {
        if !cfg!(target_os = "android") {
            return;
        }
        use services::mobile_documents::{
            Upload, UploadEvent,
        };
        let script =
            services::mobile_documents::PICKER_SCRIPT
                .replace(
                    "xopilot-android-materials",
                    "custom-background-file",
                );
        let mut bridge = document::eval(&script);
        let mut upload = Upload::default();
        while let Ok(event) =
            bridge.recv::<UploadEvent>().await
        {
            let ack = matches!(
                &event,
                UploadEvent::Start { .. }
                    | UploadEvent::Chunk { .. }
                    | UploadEvent::End
            );
            let result = async {
                match event {
                    UploadEvent::Start { name, size } => {
                        anyhow::ensure!(!*working.peek() && size <= background::MAX_BYTES, "Файл слишком большой или импорт уже выполняется");
                        upload.start(name, size)?;
                        working.set(true);
                        bridge.send(true)?;
                    }
                    UploadEvent::Chunk { data } => { upload.chunk(&data)?; bridge.send(true)?; }
                    UploadEvent::End => {
                        let (_, bytes) = upload.finish()?;
                        let store = state::store(state)?;
                        let image = services::runtime::blocking(move || background::normalize(&bytes)).await?;
                        let mut value = state.peek().background.as_ref().clone();
                        value.image = image;
                        value.enabled = true;
                        save(state, store, value).await?;
                        bridge.send(true)?;
                    }
                    UploadEvent::Done => working.set(false),
                    UploadEvent::Error { message } => anyhow::bail!("{message}"),
                }
                Ok(())
            }.await;
            if result.is_err() {
                if ack {
                    let _ = bridge.send(false);
                }
                working.set(false);
                upload = Upload::default();
            }
            state::report(state, result);
        }
    });
    let value = background.read();
    rsx! {
        section { class: "preference-row custom-background-settings",
            div { class: "custom-background-heading",
                button { class: "custom-background-expand", r#type: "button",
                    "aria-expanded": expanded.read().to_string(),
                    onclick: move |_| { let next = !*expanded.peek(); expanded.set(next); },
                    span { class: "preference-icon tone-navigate", icons::build_icon { name: "image" } }
                    span { class: "catalog-copy",
                        strong { {tr("Кастомный фон")} }
                        small { {tr("Изображение и оформление")} }
                    }
                    icons::build_icon { name: if *expanded.read() { "expand_less" } else { "expand_more" } }
                }
                button { class: "preference-switch-row custom-background-toggle", r#type: "button", role: "switch",
                    "aria-checked": value.enabled.to_string(), "aria-label": tr("Кастомный фон"),
                    disabled: *working.read() || value.image.is_empty(),
                    onclick: move |_| update(state, working, |v| v.enabled = !v.enabled),
                    span { class: "preference-switch-track", "aria-hidden": "true" }
                }
            }
            div { class: "custom-background-content", hidden: !*expanded.read(),
            label { class: "custom-background-picker",
                ondragover: move |e| e.prevent_default(),
                ondrop: move |e| {
                    e.prevent_default();
                    if !cfg!(target_os = "android") {
                        if let Some(file) = e.files().into_iter().next() { import_file(state, working, file.path()); }
                    }
                },
                if !value.image.is_empty() { img { src: value.source(), alt: "" } }
                span { {tr("Выбрать изображение")} }
                small { "PNG, JPEG, WebP · 16 MiB" }
                input { id: "custom-background-file", r#type: "file", accept: "image/png,image/jpeg,image/webp",
                    disabled: *working.read(),
                    onchange: move |e| {
                        if !cfg!(target_os = "android") {
                            if let Some(file) = e.files().into_iter().next() { import_file(state, working, file.path()); }
                        }
                    }
                }
            }
            if !value.image.is_empty() {
                div { class: "custom-background-presets",
                    span { class: "custom-background-label", {tr("Масштаб")} }
                    div { class: "custom-background-chips",
                        for (mode, label) in [("cover", "Заполнить"), ("contain", "Вместить"), ("fill", "Растянуть")] {
                            button {
                                class: if value.fit_mode() == mode { "chip active" } else { "chip" },
                                r#type: "button",
                                disabled: *working.read(),
                                onclick: move |_| update(state, working, move |v| v.fit = mode.into()),
                                {tr(label)}
                            }
                        }
                    }
                }
                div { class: "custom-background-presets",
                    span { class: "custom-background-label", {tr("Позиция")} }
                    div { class: "custom-background-chips",
                        for (pos, label) in [("center", "По центру"), ("top", "Сверху"), ("bottom", "Снизу")] {
                            button {
                                class: if value.position == pos || (pos == "center" && value.position != "top" && value.position != "bottom") { "chip active" } else { "chip" },
                                r#type: "button",
                                disabled: *working.read(),
                                onclick: move |_| update(state, working, move |v| v.position = pos.into()),
                                {tr(label)}
                            }
                        }
                    }
                }
                label { class: "custom-background-slider",
                    span { {tr("Прозрачность фона")} }
                    output { "{opacity_preview.read().unwrap_or(100 - value.dim.min(90))}%" }
                    input { r#type: "range", min: "10", max: "100", value: "{opacity_preview.read().unwrap_or(100 - value.dim.min(90))}", disabled: *working.read(),
                        oninput: move |e| { if let Ok(n) = e.value().parse::<u8>() { opacity_preview.set(Some(n)); document::eval(&format!("document.querySelector('.custom-background-layer img')?.style.setProperty('opacity', '{}')", f32::from(n.min(100))/100.0)); } },
                        onchange: move |e| { opacity_preview.set(None); if let Ok(n) = e.value().parse::<u8>() { update(state, working, move |v| v.dim = 100 - n.clamp(10,100)); } }
                    }
                }
                label { class: "custom-background-slider",
                    span { {tr("Размытие")} }
                    output { "{blur_preview.read().unwrap_or(value.blur)} px" }
                    input { r#type: "range", min: "0", max: "24", value: "{blur_preview.read().unwrap_or(value.blur)}", disabled: *working.read(),
                        oninput: move |e| {
                            if let Ok(n) = e.value().parse::<u8>() {
                                blur_preview.set(Some(n));
                                let mut tmp = state.peek().background.as_ref().clone();
                                tmp.blur = n.min(24);
                                tmp.brightness = brightness_preview.peek().unwrap_or(tmp.brightness);
                                tmp.saturation = saturation_preview.peek().unwrap_or(tmp.saturation);
                                let js = match tmp.filter_css() {
                                    Some(f) => format!("document.querySelector('.custom-background-layer img')?.style.setProperty('filter', '{f}')"),
                                    None => "document.querySelector('.custom-background-layer img')?.style.removeProperty('filter')".to_owned(),
                                };
                                document::eval(&js);
                            }
                        },
                        onchange: move |e| { blur_preview.set(None); if let Ok(n) = e.value().parse::<u8>() { update(state, working, move |v| v.blur = n.min(24)); } }
                    }
                }
                label { class: "custom-background-slider",
                    span { {tr("Яркость")} }
                    output { "{brightness_preview.read().unwrap_or(value.brightness.clamp(50, 150))}%" }
                    input { r#type: "range", min: "50", max: "150", value: "{brightness_preview.read().unwrap_or(value.brightness.clamp(50, 150))}", disabled: *working.read(),
                        oninput: move |e| {
                            if let Ok(n) = e.value().parse::<u8>() {
                                brightness_preview.set(Some(n));
                                let mut tmp = state.peek().background.as_ref().clone();
                                tmp.blur = blur_preview.peek().unwrap_or(tmp.blur);
                                tmp.brightness = n.clamp(50, 150);
                                tmp.saturation = saturation_preview.peek().unwrap_or(tmp.saturation);
                                let js = match tmp.filter_css() {
                                    Some(f) => format!("document.querySelector('.custom-background-layer img')?.style.setProperty('filter', '{f}')"),
                                    None => "document.querySelector('.custom-background-layer img')?.style.removeProperty('filter')".to_owned(),
                                };
                                document::eval(&js);
                            }
                        },
                        onchange: move |e| { brightness_preview.set(None); if let Ok(n) = e.value().parse::<u8>() { update(state, working, move |v| v.brightness = n.clamp(50, 150)); } }
                    }
                }
                label { class: "custom-background-slider",
                    span { {tr("Насыщенность")} }
                    output { "{saturation_preview.read().unwrap_or(value.saturation.clamp(0, 200))}%" }
                    input { r#type: "range", min: "0", max: "200", value: "{saturation_preview.read().unwrap_or(value.saturation.clamp(0, 200))}", disabled: *working.read(),
                        oninput: move |e| {
                            if let Ok(n) = e.value().parse::<u8>() {
                                saturation_preview.set(Some(n));
                                let mut tmp = state.peek().background.as_ref().clone();
                                tmp.blur = blur_preview.peek().unwrap_or(tmp.blur);
                                tmp.brightness = brightness_preview.peek().unwrap_or(tmp.brightness);
                                tmp.saturation = n.clamp(0, 200);
                                let js = match tmp.filter_css() {
                                    Some(f) => format!("document.querySelector('.custom-background-layer img')?.style.setProperty('filter', '{f}')"),
                                    None => "document.querySelector('.custom-background-layer img')?.style.removeProperty('filter')".to_owned(),
                                };
                                document::eval(&js);
                            }
                        },
                        onchange: move |e| { saturation_preview.set(None); if let Ok(n) = e.value().parse::<u8>() { update(state, working, move |v| v.saturation = n.clamp(0, 200)); } }
                    }
                }
                div { class: "custom-background-actions",
                    button { class: "button", disabled: *working.read(),
                        onclick: move |_| update(state, working, |v| {
                            v.dim = 35;
                            v.blur = 0;
                            v.brightness = 100;
                            v.saturation = 100;
                            v.fit = "cover".into();
                            v.position = "center".into();
                        }),
                        {tr("Сбросить фильтры")}
                    }
                    button { class: "button", disabled: *working.read(), onclick: move |_| update(state, working, |v| *v = Background::default()), {tr("Восстановить стандартный фон")} }
                }
            }
            }
        }
    }
}
