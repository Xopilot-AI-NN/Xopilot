// Описание: Компактная карточка модели с действием справа.
use crate::{
    app::{
        shared::icons,
        state::{self, AppState},
    },
    services::{
        self,
        model_installer::{self, Progress},
    },
};
use dioxus::prelude::*;

/// Показывает состояние модели и действия справа внутри карточки.
#[component]
pub fn build_model_row(
    id: String,
    progress: Progress,
) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let spec = model_installer::model(&id).unwrap();
    let installed =
        model_installer::installed_path(spec).is_ok();
    let running = ["downloading", "verifying", "waiting"]
        .contains(&progress.phase.as_str());
    let mut deleting = use_signal(|| false);
    // Проверяю новую версию после установки и завершения загрузки.
    let update = use_resource(use_reactive(
        (&installed, &running),
        move |(installed, running)| async move {
            if !installed || running {
                return Ok(None);
            }
            services::runtime::background(
                services::model_updates::check(spec),
            )
            .await
        },
    ));
    let selected = state.read().model_local
        && state.read().model == spec.name;
    let status = match progress.phase.as_str() {
        "downloading" => "Загрузка",
        "verifying" => "Проверка SHA-256",
        "paused" => "На паузе",
        "waiting" => {
            "Android ожидает сеть и продолжит автоматически"
        }
        "error" => "Ошибка",
        _ => {
            if installed {
                "Установлена"
            } else {
                "Не установлена"
            }
        }
    };
    rsx! {
        section {
            class: "model-card",
            div {
                class: "model-card-main",
                span {
                    class: "model-icon tone-ai",
                    if spec.name.to_lowercase().contains("gemma") { // [Gemini] Добавил иконку Gemma для семейства моделей Gemma 4.
                        svg {
                            xmlns: "http://w3.org",
                            view_box: "0 0 24 24",
                            width: "24",
                            height: "24",
                            fill: "none",
                            defs {
                                linearGradient {
                                    id: "gemma_grad",
                                    x1: "2",
                                    y1: "2",
                                    x2: "22",
                                    y2: "22",
                                    gradient_units: "userSpaceOnUse",
                                    stop { offset: "0%", stop_color: "#B1C5FF" }
                                    stop { offset: "45%", stop_color: "#446EFF" }
                                    stop { offset: "100%", stop_color: "#2E96FF" }
                                }
                            }
                            // Внешняя чертёжная окружность
                            circle {
                                cx: "12",
                                cy: "12",
                                r: "9.5",
                                stroke: "url(#gemma_grad)",
                                stroke_width: "1",
                                stroke_opacity: "0.45",
                            }
                            // Диагональные направляющие
                            line {
                                x1: "4.5",
                                y1: "4.5",
                                x2: "19.5",
                                y2: "19.5",
                                stroke: "url(#gemma_grad)",
                                stroke_width: "0.9",
                                stroke_opacity: "0.4",
                            }
                            line {
                                x1: "19.5",
                                y1: "4.5",
                                x2: "4.5",
                                y2: "19.5",
                                stroke: "url(#gemma_grad)",
                                stroke_width: "0.9",
                                stroke_opacity: "0.4",
                            }
                            // Центральная четырёхконечная звезда Gemma
                            path {
                                d: "M12 2.5C12.3 7.8 16.2 11.7 21.5 12C16.2 12.3 12.3 16.2 12 21.5C11.7 16.2 7.8 12.3 2.5 12C7.8 11.7 11.7 7.8 12 2.5Z",
                                stroke: "url(#gemma_grad)",
                                stroke_width: "1.6",
                                stroke_linejoin: "round",
                                fill: "url(#gemma_grad)",
                                fill_opacity: "0.18",
                            }
                        }
                    } else {
                        icons::build_icon { name: "smart_toy_outlined" }
                    }
                }
                span {
                    class: "catalog-copy",
                    strong {
                        "{spec.name}"
                    }
                    small {
                        "{spec.size} · LiteRT-LM"
                    }
                    span {
                        class: if installed { "model-state installed" } else { "model-state" },
                        "{status}"
                    }
                }
                div {
                    class: "model-card-actions",
                    if running {
                        button {
                            class: "button",
                            disabled: progress.phase == "verifying",
                            onclick: move |_| {
                                if cfg!(target_os = "android") {
                                    state::report(state, model_installer::cancel(spec.id));
                                } else {
                                    model_installer::pause(spec.id);
                                }
                            },
                            if cfg!(target_os = "android") {
                                "Отменить"
                            } else {
                                "Пауза"
                            }
                        }
                    } else if installed {
                        button {
                            class: "button primary",
                            disabled: state.read().busy || selected,
                            onclick: move |_| {
                                spawn(async move {
                                    let result = async {
                                        let store = state::store(state)?;
                                        let name = services::runtime::blocking(move || model_installer::select(
                                                &store,
                                                spec.id,
                                            ))
                                            .await?;
                                        state.write().model = name;
                                        state.write().model_local = true;
                                        Ok(())
                                    }
                                        .await;
                                    state::report(state, result);
                                });
                            },
                            if selected {
                                "Выбрана"
                            } else {
                                "Выбрать"
                            }
                        }
                        if let Some(Ok(Some(revision))) = update.read().as_ref() {
                            button {
                                class: "button",
                                disabled: state.read().busy,
                                onclick: {
                                    let revision = revision.clone();
                                    move |_| {
                                        let revision = revision.clone();
                                        spawn(async move {
                                            let result = services::runtime::blocking(move || {
                                                services::litert::unload()?;
                                                services::model_updates::start(spec, revision)
                                            }).await;
                                            state::report(state, result);
                                        });
                                    }
                                },
                                "Обновить"
                            }
                        }
                        button {
                            class: "button danger",
                            disabled: state.read().busy,
                            onclick: move |_| deleting.set(true),
                            "Удалить модель"
                        }
                    } else {
                        button {
                            class: "button",
                            onclick: move |_| state::report(state, model_installer::start(spec.id)),
                            if progress.downloaded > 0 {
                                "Продолжить"
                            } else {
                                "Скачать"
                            }
                        }
                    }
                }
            }
            if running || progress.phase == "paused" {
                crate::app::shared::progress::build_progress_bar {
                    value: progress.total.filter(|total|*total>0).map(|total|progress.downloaded as f64/total as f64),
                    label: "Загрузка модели",
                }
                p {
                    class: "notice",
                    role: "status",
                    {crate::app::shared::progress::byte_progress(progress.downloaded,progress.total)}
                }
            }
            if !progress.error.is_empty() {
                p {
                    class: "notice error-text",
                    "{progress.error}"
                }
            }
            if *deleting.read() {
                div {
                    role: "alert",
                    p {
                        "Удалить файл модели с устройства? Чаты сохранятся."
                    }
                    div {
                        class: "row",
                        button {
                            class: "button",
                            onclick: move |_| deleting.set(false),
                            "Отмена"
                        }
                        button {
                            class: "button danger",
                            onclick: move |_| {
                                spawn(async move {
                                    let result = services::runtime::blocking(move || model_installer::remove(
                                            spec.id,
                                        ))
                                        .await;
                                    if result.is_ok() {
                                        deleting.set(false);
                                        if selected {
                                            state.write().model = String::new();
                                            if let Ok(store) = state::store(state) {
                                                let result = services::runtime::blocking(move || {
                                                        store
                                                            .with(|db| {
                                                                db.set_setting("chat_model", "")?;
                                                                Ok(())
                                                            })
                                                    })
                                                    .await;
                                                state::report(state, result);
                                            }
                                        }
                                    }
                                    state::report(state, result);
                                });
                            },
                            "Подтвердить удаление модели"
                        }
                    }
                }
            }
        }
    }
}
