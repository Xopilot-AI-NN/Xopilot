// Редактор штрихов Canvas. WebView рисует жест сразу, Rust сохраняет документ.
use crate::{
    app::state::{self, AppState},
    services,
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use dioxus::prelude::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum DrawingEvent {
    Changed { strokes: Value, size: Value },
    Export { png: String },
    Error { message: String },
}

/// Проверяет PNG, полученный из WebView, перед публикацией файла.
fn export_png(data: &str) -> Result<PathBuf> {
    let data = data
        .strip_prefix("data:image/png;base64,")
        .context("WebView не вернул PNG")?;
    ensure!(
        data.len() <= 10 * 1024 * 1024,
        "Рисунок слишком большой"
    );
    let bytes = STANDARD.decode(data)?;
    ensure!(
        bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "Неверный формат рисунка"
    );
    services::exports::save_canvas_png(&bytes)
}

const PALETTE: [&str; 24] = [
    "#111827", "#4b5563", "#9ca3af", "#ffffff", "#7f1d1d",
    "#dc2626", "#f87171", "#ea580c", "#f59e0b", "#facc15",
    "#65a30d", "#16a34a", "#10b981", "#0d9488", "#123b43",
    "#0284c7", "#2563eb", "#4f46e5", "#7c3aed", "#9333ea",
    "#c026d3", "#db2777", "#92400e", "#78350f",
];

/// Принимает завершённые штрихи и экспортирует именно текущий рисунок.
#[component]
pub(super) fn build_drawing(
    strokes: Option<Value>,
    size: Option<Value>,
    onchange: EventHandler<(Value, Value)>,
    mut status: Signal<String>,
) -> Element {
    let state = use_context::<Signal<AppState>>();
    let mut ink_color = use_signal(|| "#123b43".to_owned());
    rsx! {
        div {
            class: "drawing-editor",
            onmounted: move |_| {
                let initial = json!({"strokes": strokes, "size": size});
                spawn(async move {
                    let mut bridge = document::eval(include_str!("drawing.js"));
                    if let Err(error) = bridge.send(initial) {
                        state::report(state, Err(error.into()));
                        return;
                    }
                    while let Ok(event) = bridge.recv::<DrawingEvent>().await {
                        match event {
                            DrawingEvent::Changed { strokes, size } => onchange.call((strokes, size)),
                            DrawingEvent::Export { png } => {
                                spawn(async move {
                                    match services::runtime::blocking(move || export_png(&png)).await {
                                        Ok(path) => status.set(format!("Рисунок сохранён: {}", path.display())),
                                        Err(error) => state::report(state, Err(error)),
                                    }
                                });
                            }
                            DrawingEvent::Error { message } => status.set(message),
                        }
                    }
                });
            },
            div {
                class: "drawing-tools",
                div { class: "drawing-palette", role: "group", "aria-label": "Палитра цветов",
                    for color in PALETTE {
                        button {
                            key: "{color}",
                            class: "drawing-swatch",
                            "data-active": ink_color.read().eq_ignore_ascii_case(color),
                            style: "background-color: {color};",
                            title: "{color}",
                            "aria-label": "Цвет {color}",
                            "aria-pressed": ink_color.read().eq_ignore_ascii_case(color),
                            onclick: move |_| ink_color.set(color.to_owned()),
                        }
                    }
                    label { class: "drawing-custom-color", title: "Свой цвет",
                        input {
                            "data-ink": "",
                            r#type: "color",
                            value: "{ink_color}",
                            oninput: move |e| ink_color.set(e.value()),
                        }
                    }
                }
                div { class: "drawing-controls-row",
                    label { class: "drawing-width-control",
                        "Толщина"
                        input { "data-width": "", r#type: "range", min: "1", max: "15", value: "3" }
                    }
                    div { class: "canvas-drawing-history", role: "group", "aria-label": "История штрихов",
                        button { class: "canvas-tool", "data-undo": "", disabled: true,
                            title: "Отменить штрих", "aria-label": "Отменить штрих",
                            span { "aria-hidden": "true", "↶" }
                        }
                        button { class: "canvas-tool", "data-redo": "", disabled: true,
                            title: "Вернуть штрих", "aria-label": "Вернуть штрих",
                            span { "aria-hidden": "true", "↷" }
                        }
                    }
                    button { class: "canvas-tool canvas-png", "data-export": "", disabled: true, "Экспорт PNG" }
                }
            }
            div { class: "drawing-stage",
                canvas { class: "drawing-surface", "aria-label": "Холст для рисования" }
            }
        }
    }
}
