// Описание: Компактная карточка модели с действием справа.
use crate::app::i18n::tr;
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

/// Обновляет снимки файлов после ручного импорта или удаления.
pub static MODEL_FILES_CHANGED: GlobalSignal<u64> =
    Signal::global(|| 0);

pub(crate) fn refresh_model_files() {
    let mut revision = MODEL_FILES_CHANGED.write();
    *revision = revision.wrapping_add(1);
}

/// Показывает состояние модели и действия справа внутри карточки.
#[component]
pub fn build_model_row(
    id: String,
    progress: Progress,
    #[props(default)] selection_locked: bool,
) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let spec = model_installer::model(&id).unwrap();
    let _ = *MODEL_FILES_CHANGED.read();
    let installed =
        model_installer::installed_path(spec).is_ok();
    let imported =
        installed && model_installer::is_imported(spec);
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
    let app = state.read();
    let selected =
        app.model_local && app.model == spec.name;
    let locked = selection_locked
        || app.busy
        || app.live_active
        || app.uploading;
    drop(app);
    let status = match progress.phase.as_str() {
        "downloading" => Some("Загрузка"),
        "verifying" => Some("Проверка SHA-256"),
        "paused" => Some("На паузе"),
        "waiting" => Some(
            "Android ожидает сеть и продолжит автоматически",
        ),
        "error" => Some("Ошибка"),
        _ if imported => None,
        _ if installed => Some("Установлена"),
        _ => Some("Не установлена"),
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
                    if imported {
                        span {
                            class: "model-state installed imported",
                            svg {
                                class: "model-imported-icon",
                                "aria-hidden": "true",
                                view_box: "0 0 24 24",
                                width: "14",
                                height: "14",
                                fill: "none",
                                stroke: "currentColor",
                                stroke_width: "2",
                                stroke_linecap: "round",
                                stroke_linejoin: "round",
                                path { d: "M3 4h18v12H3z M12 16v4 M8 20h8" }
                            }
                            "Импортирована"
                        }
                    }
                    if let Some(status) = status {
                        span {
                            class: if installed { "model-state installed" } else { "model-state" },
                            "{status}"
                        }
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
                                {tr("Пауза")}
                            }
                        }
                    } else if installed {
                        button {
                            class: "button primary",
                            disabled: locked || selected,
                            onclick: move |_| {
                                if locked { return; }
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
                                {tr("Выбрать")}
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
                                {tr("Продолжить")}
                            } else {
                                {tr("Скачать")}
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
                            {tr("Отмена")}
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
                                        refresh_model_files();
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
