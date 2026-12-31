// Описание: Инициализация, навигация, обновление снимка и RAII-блокировки записи.
use super::types::AppState;
use crate::services::{self, db::Store};
use anyhow::{Context, Result};
use dioxus::prelude::*;

pub use services::ui_session::Screen;

pub fn report(
    mut state: Signal<AppState>,
    result: Result<()>,
) {
    if let Err(error) = result {
        let message = format!("{error:#}");
        services::app_log::record(
            "ERROR",
            "ui.report",
            &message,
        );
        state.write().error = Some(message);
    }
}

/// Создаёт или получает хранилище данных текущего контекста.
pub fn store(state: Signal<AppState>) -> Result<Store> {
    state
        .read()
        .store
        .clone()
        .context("Хранилище ещё не открыто")
}

pub(crate) async fn refresh_active_model(
    mut state: Signal<AppState>,
    store: Store,
) -> Result<()> {
    let read = store.clone();
    let (model, local) =
        services::runtime::blocking(move || {
            services::generation::label(&read)
        })
        .await?;
    let mut app = state.write();
    if app
        .store
        .as_ref()
        .is_some_and(|active| active.same_database(&store))
    {
        app.model = model;
        app.model_local = local;
        app.model_connection_changed();
    }
    Ok(())
}

pub(crate) fn use_migrated_model_discovery() {
    let state = use_context::<Signal<AppState>>();
    use_future(move || async move {
        let result = async {
            let store = store(state)?;
            let read = store.clone();
            if services::runtime::background(services::api_chat::discover_migrated_catalogs(read)).await? {
                refresh_active_model(state, store).await?;
            }
            Ok(())
        }.await;
        report(state, result);
    });
}

/// Открывает раздел с учётом несохранённой формы и истории возврата.
pub fn navigate(
    mut state: Signal<AppState>,
    screen: Screen,
) {
    let mut value = state.write();
    if value.uploading {
        value.error =
            Some("Дождитесь чтения вложений".into());
        return;
    }
    if value.screen == Screen::Workspaces
        && value.workspace_locked()
        && value.screen != screen
    {
        return;
    }
    if value.unsaved && value.screen != screen {
        value.pending_screen = Some(screen);
    } else {
        if screen == Screen::Settings
            && value.screen == Screen::Chat
        {
            value.settings_section = None;
        }
        if screen == Screen::Chat {
            value.dialog_history.clear();
        } else if value.screen != Screen::Chat
            && value.screen != screen
        {
            let previous = value.screen;
            value.dialog_history.push(previous);
        }
        value.screen = screen;
        value.set_sidebar(false);
    }
}

/// Возвращается к предыдущему окну, не теряя изменённую форму.
pub fn dismiss(mut state: Signal<AppState>) {
    let mut value = state.write();
    if value.screen == Screen::Workspaces
        && value.workspace_locked()
    {
        return;
    }
    let target = value
        .dialog_history
        .last()
        .copied()
        .unwrap_or(Screen::Chat);
    if value.unsaved {
        value.pending_screen = Some(target);
    } else {
        value.screen = value
            .dialog_history
            .pop()
            .unwrap_or(Screen::Chat);
    }
}

/// Подтверждает отложенный переход и снимает признак несохранённых изменений.
pub fn discard_pending(mut state: Signal<AppState>) {
    let mut value = state.write();
    if value.screen == Screen::Workspaces
        && value.workspace_locked()
    {
        return;
    }
    if let Some(section) = value.pending_section.take() {
        value.unsaved = false;
        value.settings_section = section;
        return;
    }
    if let Some(target) = value.pending_screen.take() {
        value.unsaved = false;
        if value.dialog_history.last() == Some(&target) {
            value.dialog_history.pop();
        }
        if target == Screen::Chat {
            value.dialog_history.clear();
        }
        value.screen = target;
    }
}

/// Возврат внутри настроек проходит ту же проверку, что и закрытие окна.
pub fn select_settings_section(
    mut state: Signal<AppState>,
    section: Option<usize>,
) {
    let mut value = state.write();
    if value.unsaved && value.settings_section != section {
        value.pending_section = Some(section);
    } else {
        value.settings_section = section;
    }
}

/// Открывает защищённую базу и восстанавливает профиль, чат и настройки.
pub async fn initialize(mut state: Signal<AppState>) {
    let began = std::time::Instant::now();
    let result = services::startup::take().await;
    match result {
        Ok(services::startup::Prepared {
            store,
            snapshot,
            model,
            agent,
            actions,
            session,
            notifications_muted,
            privacy_blur_media,
            english_ui,
        }) => {
            crate::app::i18n::set_english(english_ui);
            // Карта прокрутки устанавливается до эффектов вновь открываемых окон.
            if let Ok(json) =
                serde_json::to_string(&session.scrolls)
            {
                document::eval(&format!(
                    "window.xopilotDialogScroll = new Map(Object.entries({json}));"
                ));
            }
            document::eval(&format!(
                "window.xopilotChatScroll = {}; window.xopilotRestoreChatScroll?.();",
                session.chat_scroll
            ));
            let background = store.run(|db| services::db::read_json::<crate::app::theme::background::Background>(db, crate::app::theme::background::KEY)).await;
            let mut value = state.write();
            value.background = std::sync::Arc::new(background.unwrap_or_else(|error| { tracing::warn!(%error, "Не удалось прочитать фон"); Default::default() }));
            value.store = Some(store);
            value.agent = agent;
            value.notifications_muted = notifications_muted;
            value.privacy_blur_media = privacy_blur_media;
            value.action_history = actions;
            value.apply(snapshot);
            value.screen = session.screen;
            value.settings_section =
                session.settings_section;
            value.set_sidebar(session.sidebar);
            value.panel_docked = session.panel_docked;
            value.dialog_history = session.history;
            value.session_scrolls = session.scrolls;
            value.chat_scroll = session.chat_scroll;
            value.error = None;
            match model {
                Ok((model, local)) => {
                    value.model = model;
                    value.model_local = local;
                }
                Err(error) => {
                    value.error = Some(format!(
                        "Проверьте настройки API: {error:#}"
                    ))
                }
            }
            value.ready = true;
            #[cfg(target_os = "android")]
            services::android_downloads::ensure_monitor();
            tracing::info!(
                history_ms = began.elapsed().as_millis(),
                "История и состояние восстановлены"
            );
        }
        Err(error) => {
            let mut value = state.write();
            value.error = Some(format!(
                "Не удалось открыть защищённую историю: {error:#}"
            ));
            value.ready = true;
        }
    }
}

/// Обновляет сообщения и действия текущего чата, сохраняя набираемый черновик.
pub async fn refresh(
    mut state: Signal<AppState>,
    requested: Option<i64>,
) -> Result<()> {
    let source = store(state)?;
    loop {
        let store = source.clone();
        let (
            active,
            session,
            revision,
            background,
            title_rev,
        ) = {
            let value = state.peek();
            (
                value.active,
                value.session_revision,
                value.history_revision,
                value.background_revision,
                value.title_revision,
            )
        };
        let snapshot =
            services::runtime::background(async move {
                let snapshot =
                    services::chat_store::snapshot(
                        &store, requested,
                    )
                    .await?;
                let agent = services::agent::settings(
                    &store,
                    snapshot.active,
                )?;
                let actions = services::task_history::load(
                    &store,
                    &snapshot.messages,
                )?;
                Ok::<_, anyhow::Error>((
                    snapshot, agent, actions,
                ))
            })
            .await?;
        let (snapshot, agent, actions) = snapshot;
        let mut value = state.write();
        if value.active != active
            || value.session_revision != session
        {
            return Ok(());
        }
        // A reply can land between the database read and opening its chat.
        // Reload only on durable changes, never for each streaming delta.
        if value.background_revision != background
            || (active != Some(snapshot.active)
                && (value.history_revision != revision
                    || value.title_revision != title_rev))
        {
            continue;
        }
        // Обновление заголовка/истории не должно затирать ещё набираемый текст.
        let draft = (value.active == Some(snapshot.active))
            .then(|| value.draft.clone());
        // Старый снимок закладок или заголовка не должен заменить только что отправленные реплики.
        if value.snapshot_stale(
            snapshot.active,
            revision,
            title_rev,
        ) {
            value.bookmarks = snapshot.bookmarks;
            return Ok(());
        }
        value.apply(snapshot);
        value.agent = agent;
        for (req_id, list) in actions {
            if !value.is_request_active(req_id) {
                value.action_history.insert(req_id, list);
            }
        }
        if let Some(draft) = draft {
            value.draft = draft;
        }
        return Ok(());
    }
}

/// Сохраняет текст и вложения перед переключением чата.
pub async fn persist_draft(
    state: Signal<AppState>,
) -> Result<()> {
    let store = store(state)?;
    let (active, draft) = {
        let value = state.read();
        (value.active, value.draft.clone())
    };
    if let Some(id) = active {
        services::runtime::background(async move {
            store
                .run(move |db| {
                    services::drafts::write_draft(
                        db, id, &draft,
                    )
                })
                .await
        })
        .await?;
    }
    Ok(())
}

// Удерживает редактор на экране до завершения записи в фоне.
pub(crate) struct WorkspaceWrite(Signal<AppState>);

impl WorkspaceWrite {
    pub(crate) fn begin(
        mut state: Signal<AppState>,
    ) -> Option<Self> {
        let mut value = state.write();
        if value.workspace_locked() {
            return None;
        }
        value.writing_workspace = true;
        drop(value);
        Some(Self(state))
    }
}

impl Drop for WorkspaceWrite {
    fn drop(&mut self) {
        if let Ok(mut value) = self.0.try_write() {
            value.writing_workspace = false;
        }
    }
}

pub(crate) struct ChatChange(Signal<AppState>);

impl ChatChange {
    pub(crate) fn begin(
        mut state: Signal<AppState>,
    ) -> Result<Self> {
        {
            let value = state.read();
            anyhow::ensure!(
                !(value.model_local && value.any_busy()),
                "Дождитесь завершения ответа локальной модели"
            );
            anyhow::ensure!(
                !value.changing_chat,
                "Подождите, пока откроется чат"
            );
            anyhow::ensure!(
                !value.writing_workspace,
                "Дождитесь завершения операции в проекте"
            );
        }
        state.write().changing_chat = true;
        Ok(Self(state))
    }
}

impl Drop for ChatChange {
    fn drop(&mut self) {
        if let Ok(mut value) = self.0.try_write() {
            value.changing_chat = false;
        }
    }
}
