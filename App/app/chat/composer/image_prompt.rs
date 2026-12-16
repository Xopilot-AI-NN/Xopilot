use crate::{
    app::{
        menu::buttons::brand,
        state::{self, AppState},
    },
    services::{
        api_chat::{
            ApiConfig, generated_images,
            image_generation::{self, compatible},
        },
        db::Store,
        drafts::Draft,
        runtime,
    },
};
use anyhow::{Context, Result, ensure};
use dioxus::prelude::*;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ImageTarget {
    model: String,
    compatible_endpoint: Option<String>,
}

enum Route {
    OpenAi(ApiConfig),
    Compatible(compatible::CompatibleConfig),
}

fn selection(
    app: &AppState,
) -> Result<Option<(ImageTarget, Route)>> {
    let Some(store) = app.store.as_ref() else {
        return Ok(None);
    };
    if app.model_local
        || !image_generation::is_image_model(&app.model)
    {
        return Ok(None);
    }
    let Some(config) = image_generation::selected(store)
        .ok()
        .filter(|config| config.model == app.model)
    else {
        return Ok(None);
    };
    if image_generation::is_official_openai(&config.url) {
        Ok(Some((
            ImageTarget {
                model: config.model.clone(),
                compatible_endpoint: None,
            },
            Route::OpenAi(config),
        )))
    } else {
        let compat = compatible::CompatibleConfig {
            url: config.url,
            model: config.model.clone(),
            key: config.key,
        };
        Ok(Some((
            ImageTarget {
                model: compat.model.clone(),
                compatible_endpoint: Some(
                    compat.endpoint(),
                ),
            },
            Route::Compatible(compat),
        )))
    }
}

pub(super) fn model(app: &AppState) -> Option<ImageTarget> {
    selection(app).ok().flatten().map(|(target, _)| target)
}

#[component]
pub(super) fn ImageControls(
    model: Option<ImageTarget>,
) -> Element {
    let state = use_context::<Signal<AppState>>();
    let Some(model) = model else {
        return rsx! {};
    };
    let app = state.read();
    let busy = app
        .active
        .is_some_and(|chat| app.is_chat_busy(chat));
    let disabled = busy
        || app.changing_chat
        || app.uploading
        || app.live_active
        || app.workspace_locked()
        || app.active.is_none()
        || !app.message_queue.is_empty()
        || app.draft.text.trim().is_empty()
        || !app.draft.files.is_empty()
        || app.draft.reply_to.is_some();
    rsx! {
        if let Some(endpoint) = &model.compatible_endpoint {
            small { class: "notice", style: "overflow-wrap:anywhere;",
                "Цель генерации: {endpoint} · модель {model.model}. Отправляется только описание."
            }
        }
        if busy {
            brand::build_brand_button {
                icon: "stop", label: "Остановить генерацию", role: "danger",
                onclick: move |_| state::cancel(state),
            }
        } else {
            button {
                class: "button primary", disabled,
                onclick: move |_| {
                    let model = model.clone();
                    dioxus::core::spawn_forever(async move { state::report(state, submit(state, model).await); });
                },
                "Создать изображение"
            }
        }
    }
}

struct InFlight {
    state: Signal<AppState>,
    chat: i64,
    store: Store,
    token: CancellationToken,
}

fn same_store(app: &AppState, store: &Store) -> bool {
    app.store
        .as_ref()
        .is_some_and(|active| active.same_database(store))
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.token.cancel();
        if let Ok(mut app) = self.state.try_write()
            && same_store(&app, &self.store)
        {
            app.with_run_mut(self.chat, |run| {
                *run.busy = false;
                *run.cancelled = None;
                run.streaming.clear();
            });
            app.cleanup_run(self.chat);
        }
    }
}

fn route_for_target(
    app: &AppState,
    expected: &ImageTarget,
) -> Result<Route> {
    let (target, route) = selection(app)?.context("Режим генерации изменился. Проверьте цель перед отправкой")?;
    ensure!(
        &target == expected,
        "Цель генерации изменилась. Проверьте адрес и модель перед отправкой"
    );
    Ok(route)
}

async fn submit(
    mut state: Signal<AppState>,
    expected: ImageTarget,
) -> Result<()> {
    let store = state::store(state)?;
    let (chat, prompt) = {
        let app = state.peek();
        let chat = app.active.context("Чат не выбран")?;
        ensure!(
            !app.is_chat_busy(chat)
                && !app.changing_chat
                && !app.uploading
                && !app.live_active
                && !app.workspace_locked()
                && app.is_chat_queue_empty(chat),
            "Дождитесь завершения текущей операции"
        );
        ensure!(
            app.draft.files.is_empty()
                && app.draft.reply_to.is_none(),
            "Для генерации оставьте только текст: вложения и ответы на сообщения не отправляются"
        );
        image_generation::validate_prompt(&app.draft.text)?;
        (chat, app.draft.text.trim().to_owned())
    };
    let route = route_for_target(&state.peek(), &expected)?;
    if let Route::OpenAi(config) = &route {
        ensure!(
            !config.key.is_empty(),
            "Укажите ключ OpenAI API в настройках модели"
        );
    }
    let token = CancellationToken::new();
    let _operation = InFlight {
        state,
        chat,
        store: store.clone(),
        token: token.clone(),
    };
    {
        let mut app = state.write();
        app.with_run_mut(chat, |run| {
            *run.busy = true;
            *run.cancelled = Some(token.clone());
            run.streaming.clear();
        });
        app.error = None;
        app.last_generation = None;
    }
    // Record the user's intent without enqueuing a text or agent request.
    let request = store.with(|db| {
        Ok(db.append_chat_message(
            chat,
            "user",
            &prompt,
            None,
            &[],
            None,
            true,
        )?)
    })?;
    let request_id = request.id;
    {
        let mut app = state.write();
        app.append_visible_for(chat, request);
        app.draft = Draft::default();
        app.with_run_mut(chat, |run| {
            *run.streaming = "Создаём изображение…".into()
        });
    }
    let started = std::time::Instant::now();
    let worker_token = token.clone();
    let result = runtime::background(async move {
        match route {
            Route::OpenAi(config) => {
                image_generation::generate(
                    config,
                    prompt,
                    worker_token,
                )
                .await
            }
            Route::Compatible(config) => {
                compatible::generate(
                    config,
                    prompt,
                    worker_token,
                )
                .await
            }
        }
    })
    .await;
    if token.is_cancelled() {
        return Ok(());
    }
    let png = result?;
    let history_store = store.clone();
    let worker_token = token.clone();
    let result = runtime::blocking(move || {
        generated_images::append(
            &history_store,
            chat,
            request_id,
            png,
            started.elapsed().as_secs_f64(),
            &worker_token,
        )
    })
    .await;
    if result.is_err() && token.is_cancelled() {
        return Ok(());
    }
    let message = result?;
    let mut app = state.write();
    if same_store(&app, &store) {
        app.append_visible_for(chat, message);
        app.note_background_reply(chat);
        app.with_run_mut(chat, |run| run.streaming.clear());
    }
    Ok(())
}

#[cfg(test)]
#[path = "image_prompt_tests.rs"]
mod tests;
