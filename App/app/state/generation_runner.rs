// Описание: Отправка сообщений, потоковая генерация, уточнения, подтверждения и фоллоу-апы.
use super::chat_ops::{
    apply_chat_title, spawn_chat_title_generation,
};
use super::session::{report, store};
use super::types::{
    AppState, ChatGeneration, restore_missing_requests,
};
use crate::services::{
    self,
    db::Store,
    drafts::Draft,
    task_history::{self, Action, RequestStatus},
};
use anyhow::{Context, Result};
use dioxus::prelude::*;
use tokio_util::sync::CancellationToken;

pub async fn send(
    mut state: Signal<AppState>,
) -> Result<()> {
    anyhow::ensure!(
        !state.read().uploading,
        "Дождитесь чтения вложений"
    );
    let chat_id = {
        let mut value = state.write();
        anyhow::ensure!(
            !value.workspace_locked(),
            "Дождитесь завершения операции с чатом или проектом"
        );
        let draft = value.draft.clone();
        if draft.text.trim().is_empty()
            && draft.files.is_empty()
        {
            return Ok(());
        }
        anyhow::ensure!(
            !value.live_active
                || value.active_request.is_some(),
            "Остановите Live перед отправкой сообщения"
        );
        let chat = value.active.context("Чат не выбран")?;
        if let Some(store) = value.store.as_ref()
            && services::pc_session::find(store, chat)
                .is_some()
        {
            anyhow::ensure!(
                !value.busy
                    && value.message_queue.is_empty(),
                "Дождитесь окончания команды ПК"
            );
            anyhow::ensure!(
                !draft.text.trim().is_empty()
                    && draft.files.is_empty()
                    && draft.reply_to.is_none(),
                "Управление устройством принимает только текст команды, без цитат и вложений"
            );
        }
        value.enqueue_message(&draft, true)?;
        value.draft = Draft::default();
        chat
    };
    send_pending_for(state, chat_id).await.map(|_| ())
}

/// Live отправляет расшифровку, сохраняя набираемый вручную черновик.
pub async fn send_live(
    mut state: Signal<AppState>,
    chat: i64,
    text: String,
    frame: Option<(&'static str, Vec<u8>)>,
    pinned_config: services::generation::Configuration,
) -> Result<String> {
    {
        let value = state.read();
        anyhow::ensure!(
            value.active == Some(chat)
                && !value.changing_chat
                && value.live_active,
            "Чат Live уже закрыт"
        );
        anyhow::ensure!(
            !value.busy
                && !value.uploading
                && value.message_queue.is_empty(),
            "Предыдущая задача ещё выполняется"
        );
    }
    let mut draft = Draft {
        text,
        ..Default::default()
    };
    if let Some((name, bytes)) = frame {
        draft.files.push(
            services::attachments::store_material(
                name, &bytes,
            )?,
        );
    }
    if let Err(error) =
        state.write().enqueue_message(&draft, false)
    {
        for (_, path) in &draft.files {
            let _ = std::fs::remove_file(path);
            if let Some(parent) =
                std::path::Path::new(path).parent()
            {
                let _ = std::fs::remove_dir(parent);
            }
        }
        return Err(error);
    }
    Ok(send_pending_with_config(
        state,
        chat,
        Some(pinned_config),
    )
    .await?
    .unwrap_or_default())
}

/// Повторно запускает один запрос, заменяя всю прежнюю серию ответов.
pub(crate) fn retry(
    mut state: Signal<AppState>,
    request_id: i64,
) {
    let chat_id = {
        let mut value = state.write();
        let Some(chat_id) = value.active else {
            return;
        };
        if value.busy
            || value.workspace_locked()
            || value.live_active
            || value.active_request.is_some()
            || value.message_queue.contains(&request_id)
            || !value.messages.iter().any(|message| {
                message.id == request_id
                    && message.role == "user"
            })
        {
            return;
        }
        let Some(store) = value.store.as_ref() else {
            return;
        };
        let replies =
            services::reply_series::reply_requests(
                &value.messages,
                &value.requests.replies,
            );
        let removed: Vec<_> = replies
            .into_iter()
            .filter_map(|(reply, request)| {
                (request == request_id).then_some(reply)
            })
            .collect();
        if let Err(error) = store.with(|db| {
            db.replace_chat_replies(
                chat_id,
                &removed,
                || {
                    for (&request, &reply) in
                        &value.requests.replies
                    {
                        if request != request_id
                            && removed.contains(&reply)
                            && let Some(status) = value
                                .requests
                                .statuses
                                .get(&request)
                        {
                            status.save(db, request)?;
                        }
                    }
                    RequestStatus::Queued
                        .save(db, request_id)?;
                    task_history::save_in(
                        db,
                        request_id,
                        &[],
                    )
                },
            )
        }) {
            value.error = Some(format!("{error:#}"));
            return;
        }
        value.messages.retain(|message| {
            !removed.contains(&message.id)
        });
        value.bookmarks.retain(|id| !removed.contains(id));
        value.requests.replies.retain(|request, reply| {
            *request != request_id
                && !removed.contains(reply)
        });
        value.action_history.remove(&request_id);
        value
            .requests
            .statuses
            .insert(request_id, RequestStatus::Queued);
        value.history_revision += 1;
        value.message_queue.push_back(request_id);
        chat_id
    };
    dioxus::core::spawn_forever(async move {
        let result = send_pending_for(state, chat_id).await;
        report(state, result.map(|_| ()));
    });
}

/// Продолжает прерванный или завершившийся ошибкой запрос в том же сообщении без создания нового.
pub(crate) fn continue_request(
    mut state: Signal<AppState>,
    request_id: i64,
) {
    let chat_id = {
        let mut value = state.write();
        let Some(chat_id) = value.active else {
            return;
        };
        if value.busy
            || value.workspace_locked()
            || value.live_active
            || value.active_request.is_some()
            || value.message_queue.contains(&request_id)
            || !value.messages.iter().any(|message| {
                message.id == request_id
                    && message.role == "user"
            })
        {
            return;
        }
        let Some(store) = value.store.as_ref() else {
            return;
        };
        let mut kept = value
            .action_history
            .get(&request_id)
            .cloned()
            .unwrap_or_default();
        kept.retain(|a| {
            a.tool != task_history::REPLY_ACTIVITY
        });
        if let Err(error) = store.with(|db| {
            RequestStatus::Queued.save(db, request_id)?;
            task_history::save_in(db, request_id, &kept)
        }) {
            value.error = Some(format!("{error:#}"));
            return;
        }
        value.action_history.insert(request_id, kept);
        value
            .requests
            .statuses
            .insert(request_id, RequestStatus::Queued);
        value.history_revision += 1;
        value.message_queue.push_back(request_id);
        chat_id
    };
    dioxus::core::spawn_forever(async move {
        let result = send_pending_for(state, chat_id).await;
        report(state, result.map(|_| ()));
    });
}

/// Владелец очереди выбирается до первого await. Следующие отправки только добавляют ID.
pub(crate) async fn send_pending(
    state: Signal<AppState>,
) -> Result<Option<String>> {
    let Some(chat_id) = state.read().active else {
        return Ok(None);
    };
    send_pending_for(state, chat_id).await
}

pub(crate) async fn send_pending_for(
    state: Signal<AppState>,
    chat_id: i64,
) -> Result<Option<String>> {
    send_pending_with_config(state, chat_id, None).await
}

async fn send_pending_with_config(
    mut state: Signal<AppState>,
    chat_id: i64,
    pinned_config: Option<
        services::generation::Configuration,
    >,
) -> Result<Option<String>> {
    {
        let value = state.read();
        if value.is_chat_busy(chat_id)
            || (value.active == Some(chat_id)
                && value.changing_chat)
            || value.is_chat_queue_empty(chat_id)
        {
            return Ok(None);
        }
    }
    state.write().with_run_mut(chat_id, |run| {
        *run.busy = true;
    });
    let mut first = None;
    loop {
        let next =
            state.peek().next_queued_request(chat_id);
        let Some(request_id) = next else { break };
        let result = send_one(
            state,
            chat_id,
            request_id,
            pinned_config.clone(),
            None,
        )
        .await;
        let should_continue = matches!(result, Ok(Some(_)));
        if first.is_none() {
            first = Some(result);
        } else {
            report(state, result.map(|_| ()));
        }
        if !should_continue {
            break;
        }
    }
    {
        let mut value = state.write();
        value.with_run_mut(chat_id, |run| {
            *run.busy = false;
        });
        value.cleanup_run(chat_id);
    }
    first.unwrap_or(Ok(None))
}

#[derive(Default)]
pub(super) struct ReplyUpdates {
    pub(super) text: String,
    pub(super) summaries:
        std::collections::HashMap<usize, String>,
    finished: bool,
    replace: bool,
}

impl ReplyUpdates {
    /// Готовый ответ агента заменяет показанный черновик целиком.
    pub(super) fn finish(&mut self, answer: &str) {
        self.text = answer.to_owned();
        self.finished = true;
        self.replace = true;
    }

    /// Добавляет фрагмент черновика, пока готовый ответ не пришёл.
    pub(super) fn preview(&mut self, text: &str) {
        if !self.finished {
            self.text.push_str(text);
        }
    }

    pub(super) fn pending(&self) -> bool {
        !self.text.is_empty() || !self.summaries.is_empty()
    }

    pub(super) fn flush(
        &mut self,
        mut state: Signal<AppState>,
        chat: i64,
        request: i64,
    ) {
        if !self.pending() {
            return;
        }
        let mut app = state.write();
        if !self.text.is_empty() {
            let replace = std::mem::take(&mut self.replace);
            app.with_run_mut(chat, |run| {
                if replace {
                    run.streaming.clear();
                }
                run.streaming.push_str(&self.text)
            });
            self.text.clear();
        }
        if let Some(actions) =
            app.action_history.get_mut(&request)
        {
            for action in actions {
                if let Some(text) =
                    self.summaries.remove(&action.id)
                    && let serde_json::Value::String(
                        summary,
                    ) = &mut action.output["result"]
                {
                    summary.push_str(&text);
                }
            }
        }
        self.summaries.clear();
    }
}

/// Bind the confirmed prompt to this chat, model, project and permission mode.
/// Never serialize this snapshot: the selected configuration may contain credentials.
#[derive(PartialEq)]
pub(crate) struct TimerTarget {
    session: u64,
    chat: i64,
    model: services::generation::Configuration,
    workspace: services::workspaces::Workspace,
    agent: bool,
    approval: services::agent::ApprovalMode,
}

impl TimerTarget {
    pub(crate) fn capture(
        app: &AppState,
        chat: i64,
    ) -> Result<Self> {
        let store = app
            .store
            .as_ref()
            .context("Хранилище недоступно")?;
        anyhow::ensure!(
            app.ready
                && !app.workspace_locked()
                && !app.saving_agent_preferences
                && app.chats.iter().any(|c| c.id == chat)
                && services::pc_session::find(store, chat)
                    .is_none(),
            "Таймер недоступен для этого чата"
        );
        let settings =
            services::agent::settings(store, chat)?;
        Ok(Self {
            session: app.session_revision,
            chat,
            model: services::generation::selected(store)?,
            workspace:
                services::workspaces::chat_workspace(
                    store, chat,
                )?,
            agent: settings.enabled,
            approval: settings.effective_approval_mode(),
        })
    }
}

/// Insert directly as Running. A restart cannot replay an expired timer as a queued command.
pub(crate) async fn send_timed(
    mut state: Signal<AppState>,
    target: TimerTarget,
    text: String,
) -> Result<()> {
    let chat = target.chat;
    let db_store = store(state)?;
    {
        let app = state.peek();
        anyhow::ensure!(
            !app.is_chat_busy(chat)
                && app.is_chat_queue_empty(chat)
                && !app.live_active
                && !app.uploading,
            "Таймер отменён. Чат занят."
        );
        anyhow::ensure!(
            !text.trim().is_empty()
                && text.chars().count() <= 8000,
            "Проверьте текст таймера"
        );
        anyhow::ensure!(
            TimerTarget::capture(&app, chat)? == target,
            "Таймер отменён. Модель, проект или режим изменились."
        );
    }
    let message = db_store.with(|db| {
        db.append_chat_message_with(
            chat,
            "user",
            &text,
            None,
            &[],
            None,
            false,
            |id| RequestStatus::Running.save(db, id),
        )
    })?;
    let id = message.id;
    {
        let mut app = state.write();
        app.append_visible_for(chat, message);
        app.with_run_mut(chat, |run| *run.busy = true);
    }
    let result =
        send_one(state, chat, id, None, Some(target)).await;
    {
        let mut app = state.write();
        app.with_run_mut(chat, |run| *run.busy = false);
        app.cleanup_run(chat);
    }
    if result?.is_some() {
        send_pending_for(state, chat).await?;
    }
    Ok(())
}

/// Leave the signal free while SQLCipher reads an inactive chat. The
/// user may return to it or queue another message before the read ends.
pub(super) async fn with_history<T>(
    mut state: Signal<AppState>,
    store: &Store,
    chat: i64,
    restore: bool,
    read: impl FnOnce(
        &[advanced_xopilot::db::StoredMessage],
        &task_history::Requests,
        &std::collections::VecDeque<i64>,
    ) -> Result<T>,
) -> Result<T> {
    let (background, saved) =
        if state.peek().active == Some(chat) {
            (None, None)
        } else {
            let db_store = store.clone();
            services::runtime::blocking(move || {
                db_store.with(|db| {
                    let messages = db.get_messages(chat)?;
                    let saved = if restore {
                        Some(RequestStatus::load(
                            db, &messages,
                        )?)
                    } else {
                        None
                    };
                    Ok((Some(messages), saved))
                })
            })
            .await?
        };
    {
        let app = state.peek();
        anyhow::ensure!(
            app.store.as_ref().is_some_and(|current| {
                current.same_database(store)
            }) && app.is_chat_busy(chat),
            "Сеанс чата завершён"
        );
    }
    if let Some(saved) = saved {
        state.write().with_run_mut(chat, |run| {
            restore_missing_requests(run.requests, saved);
        });
    }
    let app = state.peek();
    if app.active == Some(chat) {
        read(
            &app.messages,
            &app.requests,
            &app.message_queue,
        )
    } else {
        let run = app
            .chat_runs
            .get(&chat)
            .context("Чат закрыт")?;
        read(
            &background
                .context("История чата недоступна")?,
            &run.requests,
            &run.message_queue,
        )
    }
}

async fn send_one(
    mut state: Signal<AppState>,
    id: i64,
    request_id: i64,
    pinned_config: Option<
        services::generation::Configuration,
    >,
    timer: Option<TimerTarget>,
) -> Result<Option<String>> {
    let store = store(state)?;
    if timer.is_none() {
        store.with(|db| {
            RequestStatus::Running.save(db, request_id)
        })?;
    }
    let token = CancellationToken::new();
    let usage =
        services::generation::metrics::Accumulator::default(
        );
    let control =
        services::agent::Control::measured(usage.clone());
    let started = std::time::Instant::now();
    {
        let mut value = state.write();
        value.with_run_mut(id, |run| {
            if timer.is_none() {
                run.message_queue.pop_front();
            }
            run.requests
                .statuses
                .insert(request_id, RequestStatus::Running);
            *run.active_request = Some(request_id);
            *run.request_started = Some(started);
            run.streaming.clear();
            *run.cancelled = Some(token.clone());
            *run.agent_control = Some(control.clone());
        });
        if let Some(actions) =
            value.action_history.get_mut(&request_id)
        {
            actions.retain(|a| {
                a.tool != task_history::REPLY_ACTIVITY
            });
        }
        if value.shown_reply_request == Some(request_id) {
            value.shown_reply_request = None;
        }
        if value.active == Some(id) {
            value.history_revision += 1;
            value.last_generation = None;
        }
        value.error = None;
    }
    let mut reply_saved = false;
    let mut renamed_by_tool = false;
    let mut follow_config = None;
    let mut generation = None;
    let mut cached_title_history = Vec::new();
    let result = async {
        let history = with_history(state, &store, id, timer.is_some(), |messages, requests, queue| {
            let history = services::reply_series::model_history(messages, &requests.replies);
            services::reply_series::history_for_request(&history, request_id, queue)
        }).await?;
        let request = history.last().context("Сообщение отсутствует в истории")?.content.clone();
        let direct_gesture = if pinned_config.is_some() && state.peek().live_avatar && state.peek().live_active && state.peek().active == Some(id) {
            services::agent::requested_gesture(&request)
        } else {
            None
        };
        if let Some(action) = direct_gesture {
            services::live::animate(action);
        }
        let title_history = history.clone();
        cached_title_history = title_history.clone();
        let title_request = request.clone();
        let worker_store = store.clone();
        let pinned_for_worker = pinned_config.clone();
        let (config, workspace, agent_settings) = services::runtime::blocking(move || {
            let config = match pinned_for_worker {
                Some(pinned) => pinned,
                None => services::generation::selected(&worker_store)?,
            };
            let mut agent_settings = services::agent::settings(&worker_store, id)?;
            let workspace = services::workspaces::chat_workspace(&worker_store, id)?;
            if let Some(target) = timer {
                anyhow::ensure!(config == target.model && workspace == target.workspace
                    && agent_settings.enabled == target.agent
                    && agent_settings.effective_approval_mode() == target.approval
                    && services::pc_session::find(&worker_store,id).is_none(),
                    "Настройки таймера изменились. Запрос не отправлен.");
            }
            if let Err(error) = services::user_memory::capture(&worker_store, &request) {
                tracing::warn!("Не удалось автоматически сохранить память: {error}");
            }
            agent_settings.reasoning_effort =
                services::api_chat::reasoning::load_for_configuration(&worker_store, &config);
            Ok((
                config,
                workspace,
                agent_settings,
            ))
        }).await?;
        // Кодеки WebView работают в UI-контексте. Подготовленные данные
        // кешируются по содержимому и повторно используются из истории.
        services::media::prepare_history(&history, &token).await?;
        services::media::transcribe_history(&store, &history, &token).await?;
        let worker_store = store.clone();
        let worker_workspace = workspace.clone();
        let messages = services::runtime::blocking(move || {
            let (mut instructions, _) = services::profile::instructions_with_memory(&worker_store, &worker_workspace.id)?;
            instructions.push('\n');
            instructions.push_str(&worker_workspace.instructions);
            let user_query = history.last().map(|m| m.content.as_str()).unwrap_or_default();
            if let Ok(cross_chat) = services::cross_chat::context_for_request(&worker_store, id, user_query)
                && !cross_chat.text.is_empty()
            {
                instructions.push_str("\n\nКонтекст из других чатов пользователя (используй, если относится к вопросу):\n");
                instructions.push_str(&cross_chat.text);
            }
            let mut messages = services::api_chat::build_messages(&history, &instructions);
            let code_context = services::code_blocks::model_context(&worker_store, id, &history)?;
            services::code_blocks::attach_model_context(&mut messages, &code_context);
            Ok(messages)
        }).await?;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let request_token = token.clone();
        let (events, mut event_rx) = tokio::sync::mpsc::unbounded_channel();
        let mut worker_settings = agent_settings.clone();
        worker_settings.live_avatar = pinned_config.is_some() && state.peek().live_active && state.peek().live_avatar;
        let workspace_id = workspace.id.clone();
        let context = services::agent::ContextData {
            store: store.clone(),
            chat: id,
            workspace,
            settings: worker_settings.clone(),
            control,
            events,
        };
        let first_config = config.clone();
        let title_config = config.clone();
        let (model, local) = match &pinned_config {
            Some(services::generation::Configuration::Api(api)) => {
                (api.model.clone(), false)
            }
            Some(services::generation::Configuration::Local { path, .. }) => (
                path.file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("local")
                    .to_string(),
                true,
            ),
            None => {
                let value = state.peek();
                (value.model.clone(), value.model_local)
            }
        };
        let allow_inline = !agent_settings.enabled && !state.peek().live_active;
        let meter = usage.clone();
        let task = services::runtime::runtime().spawn(async move {
            let result = tokio::select! {
                biased;
                _ = request_token.cancelled() => Err(anyhow::anyhow!("Ответ остановлен")),
                result = services::agent_modes::run_reply(first_config, messages, request_token.clone(), tx, context, allow_inline) => result,
            };
            let (metrics, totals) = usage.snapshot();
            (result, metrics, totals)
        });
        let (mut text_open, mut events_open) = (true, true);
        let period = std::time::Duration::from_secs(1);
        let mut checkpoint = tokio::time::interval_at(
            tokio::time::Instant::now() + period, period,
        );
        checkpoint.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut last_saved = Vec::new();
        let mut updates = ReplyUpdates::default();
        // Bound Markdown rendering to one update per interval, not one per SSE fragment.
        let mut paint = tokio::time::interval(std::time::Duration::from_millis(32));
        paint.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut sample = tokio::time::interval(std::time::Duration::from_millis(100));
        sample.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        while text_open || events_open {
            tokio::select! {
                _ = token.cancelled() => break,
                _ = sample.tick() => {
                    if let Some(count) = meter.live()
                        && state.peek().live_tokens.get(&request_id) != Some(&count) {
                        state.write().live_tokens.insert(request_id, count);
                    }
                }
                _ = paint.tick(), if updates.pending() => updates.flush(state, id, request_id),
                _ = checkpoint.tick() => {
                    updates.flush(state, id, request_id);
                    let actions = state.peek().action_history.get(&request_id).cloned().unwrap_or_default();
                    if actions != last_saved {
                        let store = store.clone();
                        match services::runtime::blocking(move || {
                            task_history::save(&store, request_id, &actions)?;
                            Ok(actions)
                        }).await {
                            Ok(actions) => last_saved = actions,
                            Err(error) => tracing::warn!("Не удалось сохранить ход работы: {error:#}"),
                        }
                    }
                },
                delta = rx.recv(), if text_open => {
                    match delta {
                        Some(delta) => {
                            if agent_settings.enabled {
                                updates.finish(&delta);
                            }
                        },
                        None => text_open = false,
                    }
                }
                event = event_rx.recv(), if events_open => {
                    match event {
                        Some(services::agent::Event::Text(text)) => {
                            updates.preview(&text);
                        },
                        Some(services::agent::Event::ResetText) => if !updates.finished {
                            updates.text.clear();
                            state.write().with_run_mut(id, |run| run.streaming.clear());
                        }
                        Some(services::agent::Event::NotesApplied { ids, .. }) => {
                            state.write().with_run_mut(id, |run| {
                                for id in ids {
                                    run.requests.statuses.insert(id, RequestStatus::Applying);
                                }
                            });
                        }
                        Some(services::agent::Event::ModelStarted { id }) => {
                            let mut value = state.write();
                            let actions = value.action_history.entry(request_id).or_default();
                            let label = match actions.iter().rev().find(|a| a.tool != task_history::MODEL_STEP).map(|a| a.tool.as_str()) {
                                None => "Анализирую запрос",
                                Some("tool" | "discover_tools") => "Изучаю доступные инструменты",
                                Some("search_web" | "search_web_advanced") => "Изучаю результаты поиска",
                                Some("read_website") => "Анализирую страницу",
                                Some("search_memory" | "read_user_memory") => "Учитываю контекст памяти",
                                Some("save_memory" | "save_memory_batch") => "Проверяю обновление памяти",
                                Some("delete_memory") => "Проверяю удаление из памяти",
                                Some("run_code") => "Проверяю результат кода",
                                Some("read_project_file" | "search_project" | "list_project_files") => "Анализирую файлы проекта",
                                Some("Формат ответа") => "Исправляю вызов инструмента",
                                _ => "Формулирую ответ",
                            };
                            actions.push(Action {
                                id,
                                tool: task_history::MODEL_STEP.into(),
                                state: "running".into(),
                                arguments: serde_json::json!({"label": label}),
                                output: serde_json::json!({"result": ""}),
                                ..Default::default()
                            });
                        }
                        Some(services::agent::Event::ModelSummary { id, text }) => {
                            updates.summaries.entry(id).or_default().push_str(&text);
                        }
                        Some(services::agent::Event::ModelFinished { id: step_id, state: phase, seconds }) => {
                            updates.flush(state, id, request_id);
                            if let Some(action) = state.write().action_history.entry(request_id)
                                .or_default().iter_mut().find(|action| action.id == step_id) {
                                action.state = phase.into();
                                action.seconds = seconds;
                            }
                        }
                        Some(services::agent::Event::AssistantNote { id: note_id, text }) => {
                            updates.flush(state, id, request_id);
                            state.write().action_history.entry(request_id).or_default().push(Action {
                                id: note_id,
                                tool: task_history::ASSISTANT_NOTE.into(),
                                state: "completed".into(),
                                output: serde_json::json!({"result": text}),
                                ..Default::default()
                            });
                        }
                        Some(services::agent::Event::Deliberation {id: step_id, title, text, state: phase}) => {
                            let mut value = state.write();
                            if phase == "running" {
                                let title_copy = title.clone();
                                value.with_run_mut(id, |run| *run.agent_progress = title_copy);
                            }
                            let actions = value.action_history.entry(request_id).or_default();
                            let action = Action {
                                id: step_id,
                                tool: task_history::WORK_STEP.into(),
                                arguments: serde_json::json!({"title": title}),
                                output: serde_json::json!({"result": text}),
                                state: phase,
                                ..Default::default()
                            };
                            if let Some(previous) = actions.iter_mut().find(|a| a.id == step_id) {
                                *previous = action;
                            } else {
                                actions.push(action);
                            }
                        }
                        Some(services::agent::Event::Progress(progress)) => {
                            state.write().with_run_mut(id, |run| *run.agent_progress = progress);
                        }
                        Some(services::agent::Event::Approval(approval)) => {
                            let mut value = state.write();
                            if let Some(action) = value.action_history.entry(request_id).or_default().iter_mut().rev()
                                .find(|a| a.state == "running" && !a.is_service_step() && a.tool != task_history::TEAM_SUMMARY) {
                                action.state = "approval".into();
                            }
                            value.with_run_mut(id, |run| *run.approval = Some(approval));
                            if value.active != Some(id) {
                                value.unread_chats.insert(id);
                            }
                        }
                        Some(services::agent::Event::Question(question)) => {
                            let mut value = state.write();
                            if let Some(action) = value.action_history.entry(request_id).or_default().iter_mut().rev()
                                .find(|a| a.state == "running" && !a.is_service_step() && a.tool != task_history::TEAM_SUMMARY) {
                                action.state = "approval".into();
                            }
                            value.with_run_mut(id, |run| *run.question = Some(question));
                            if value.active != Some(id) {
                                value.unread_chats.insert(id);
                            }
                        }
                        Some(services::agent::Event::LiveGesture(action)) => {
                            let app = state.peek();
                            if direct_gesture != Some(action) && app.live_active && app.active == Some(id) && !token.is_cancelled() {
                                services::live::animate(action);
                            }
                        }
                        Some(services::agent::Event::CanvasDraft(text)) => {
                            if state.peek().active == Some(id) {
                                state.write().canvas_preview = Some((request_id,text));
                            }
                        }
                        Some(services::agent::Event::ToolResult { .. }) => {}
                        Some(services::agent::Event::ToolStarted { id, tool, mut arguments }) => {
                            if matches!(tool.as_str(), "read_project_file" | "write_project_file") && let Some(fields) = arguments.as_object_mut() {
                                fields.insert("_workspace".into(), workspace_id.clone().into());
                            }
                            state.write().action_history.entry(request_id).or_default().push(
                                services::task_history::Action {
                                    id,
                                    tool,
                                    arguments,
                                    state: "running".into(),
                                    ..Default::default()
                                },
                            );
                        }
                        Some(services::agent::Event::ToolFinished { id: tool_id, output, seconds, interrupted }) => {
                            let mut new_chat_title = None;
                            let mut changed_project = false;
                            let mut canvas = None;
                            if let Some(action) = state.write().action_history.entry(request_id)
                                .or_default().iter_mut().find(|action| action.id == tool_id)
                            {
                                action.state = if interrupted { "interrupted" } else if output["ok"] == true { "completed" } else { "failed" }.into();
                                if !interrupted && output["ok"] == true && action.tool == "rename_chat" {
                                    new_chat_title = output["title"].as_str().map(str::to_owned);
                                }
                                changed_project = !interrupted && output["ok"] == true && action.tool == "write_project_file";
                                if matches!(action.tool.as_str(),"create_canvas"|"update_canvas") {
                                    canvas = Some(output["result"]["id"].as_str().filter(|_| action.state=="completed").map(str::to_owned));
                                }
                                action.output = output;
                                action.seconds = seconds;
                            }
                            if let Some(target) = canvas {
                                let mut app = state.write();
                                if app.canvas_preview.as_ref().is_some_and(|(key,_)| *key==request_id) {
                                    app.canvas_preview = None;
                                }
                                if app.watching_canvas == Some(request_id) {
                                    app.watching_canvas = None;
                                    if app.active == Some(id) && app.screen == super::Screen::Canvas {
                                        app.canvas_target = target;
                                    }
                                }
                            }
                            if changed_project {
                                let mut app = state.write();
                                if app.active == Some(id) && app.workspace.as_ref().is_some_and(|w| w.id == workspace_id && !w.folder.is_empty()) {
                                    app.workspace_view = true;
                                    app.workspace_files_revision = app.workspace_files_revision.wrapping_add(1);
                                }
                            }
                            if let Some(title) = new_chat_title {
                                renamed_by_tool = true;
                                apply_chat_title(state, id, title);
                            }
                        }
                        Some(services::agent::Event::Team(event)) => {
                            update_team(state.write().action_history.entry(request_id).or_default(), event);
                        }
                        None => events_open = false,
                    }
                }
            }
        }
        updates.flush(state, id, request_id);
        {
            let mut app = state.write();
            if app.canvas_preview.as_ref().is_some_and(|(key,_)| *key==request_id) {
                app.canvas_preview = None;
            }
            if app.watching_canvas == Some(request_id) { app.watching_canvas = None; }
        }
        let (outcome, metrics, totals) = match task.await {
            Ok(measured) => measured,
            Err(error) => (Err(error.into()), None, Default::default()),
        };
        if token.is_cancelled() {
            return Ok(None);
        }
        let services::api_chat::ChatReply { text: answer, image } = outcome?;
        let repair_reply = title_history.iter().find(|item| item.id == request_id).filter(|item| {
            item.reply_to_id().is_some() && services::code_blocks::repair_index(&item.content).is_some()
        }).map(|item| item.id);
        let requests = state.peek().active_requests_for(id, request_id, &title_history);
        if let Some(image) = image {
            let worker_store = store.clone();
            let worker_token = token.clone();
            let reply = (answer.clone(), image);
            let seconds = started.elapsed().as_secs_f64();
            let worker_requests = requests.clone();
            let message = services::runtime::blocking(move || services::api_chat::generated_images::append_reply(
                &worker_store, id, repair_reply, reply, seconds, &worker_token, &worker_requests,
            )).await?;
            let mut value = state.write();
            let reply_id = message.id;
            value.append_visible_for(id, message);
            set_request_statuses_for(&mut value, id, &requests, RequestStatus::Completed, Some(reply_id));
            value.with_run_mut(id, |run| run.streaming.clear());
        } else {
            let reply_id = publish_reply_for(state, &store, id, &answer, Some(started.elapsed().as_secs_f64()), repair_reply, |db, reply_id| {
                RequestStatus::Completed.save_all(db, &requests, Some(reply_id))
            })?;
            set_request_statuses_for(&mut state.write(), id, &requests, RequestStatus::Completed, Some(reply_id));
        }
        reply_saved = true;
        state.write().note_background_reply(id);
        if !renamed_by_tool {
            let intent = services::chat_title::parse_user_intent(&title_request);
            let is_first_user = title_history.iter().filter(|item| item.role == "user").count() == 1;
            match intent {
                Some(services::chat_title::TitleIntent::Explicit(new_title)) => {
                    let title_store = store.clone();
                    let saved_title = new_title.clone();
                    if services::runtime::blocking(move || {
                        title_store.with(|db| Ok(db.rename_chat(id, &saved_title)?))?;
                        Ok(())
                    }).await.is_ok() {
                        apply_chat_title(state, id, new_title);
                    }
                }
                Some(services::chat_title::TitleIntent::Generate) => {
                    let title_store = store.clone();
                    let title_answer = answer.clone();
                    let bg_config = title_config.clone();
                    let bg_history = title_history.clone();
                    dioxus::core::spawn_forever(async move {
                        spawn_chat_title_generation(state, title_store, id, bg_config, bg_history, title_answer).await;
                    });
                }
                None if is_first_user && !state.peek().live_active => {
                    let check_store = store.clone();
                    let enabled = services::runtime::blocking(move || {
                        services::chat_title::is_enabled(&check_store)
                    }).await.unwrap_or(true);
                    if enabled {
                        let title_store = store.clone();
                        let title_answer = answer.clone();
                        let bg_config = title_config.clone();
                        let bg_history = title_history.clone();
                        dioxus::core::spawn_forever(async move {
                            spawn_chat_title_generation(state, title_store, id, bg_config, bg_history, title_answer).await;
                        });
                    }
                }
                None => {}
            }
        }
        follow_config = (requests.len() == 1 && !state.peek().live_active).then_some(config);
        generation = metrics.map(|metrics| ChatGeneration {
            chat: id,
            model,
            local,
            elapsed: started.elapsed(),
            metrics,
            totals,
        });
        Ok(Some(answer))
    }.await;
    let cancelled = token.is_cancelled();
    let phase = if reply_saved {
        "completed"
    } else if cancelled {
        "interrupted"
    } else if result.is_err() {
        "failed"
    } else {
        "completed"
    };
    let saved = (|| {
        if !reply_saved {
            let status = if cancelled {
                RequestStatus::Interrupted
            } else {
                RequestStatus::Failed
            };
            let (requests, partial) = {
                let value = state.peek();
                (
                    value.active_requests_for(
                        id,
                        request_id,
                        &cached_title_history,
                    ),
                    value.streaming_for(id),
                )
            };
            let reply_id = if partial.trim().is_empty() {
                store.with(|db| {
                    status.save_all(db, &requests, None)
                })?;
                None
            } else {
                Some(publish_reply_for(
                    state,
                    &store,
                    id,
                    &partial,
                    Some(started.elapsed().as_secs_f64()),
                    None,
                    |db, reply_id| {
                        status.save_all(
                            db,
                            &requests,
                            Some(reply_id),
                        )
                    },
                )?)
            };
            set_request_statuses_for(
                &mut state.write(),
                id,
                &requests,
                status,
                reply_id,
            );
        }
        Ok::<_, anyhow::Error>(())
    })();
    let actions = {
        let mut value = state.write();
        let actions = value
            .action_history
            .entry(request_id)
            .or_default();
        for action in actions.iter_mut() {
            if matches!(
                action.state.as_str(),
                "running" | "approval"
            ) {
                action.state = phase.into();
            }
        }
        if phase != "completed" {
            actions.push(Action {
                id: REPLY_ACTIVITY_ACTION,
                tool: task_history::REPLY_ACTIVITY.into(),
                state: phase.into(),
                output: serde_json::json!({"result": result.as_ref().err().filter(|_| !cancelled).map(|error| format!("{error:#}"))}),
                ..Default::default()
            });
        }
        actions.clone()
    };
    {
        let mut value = state.write();
        value.live_tokens.remove(&request_id);
        value.clear_pending_prompts(id);
        if value.active == Some(id) {
            value.agent_control = None;
            value.agent_progress.clear();
            value.streaming.clear();
            value.active_request = None;
            value.request_started = None;
            value.restore_queue();
        } else {
            let db_messages =
                store.with(|db| Ok(db.get_messages(id)?));
            value.with_run_mut(id, |run| {
                *run.agent_control = None;
                run.agent_progress.clear();
                run.streaming.clear();
                *run.active_request = None;
                *run.request_started = None;
                if let Ok(messages) = db_messages {
                    *run.message_queue =
                        AppState::queue_from(
                            &messages,
                            run.requests,
                        );
                }
            });
        }
    }
    // Optional replies lack tool receipts and can contradict the result.
    let conversation_only =
        actions.iter().all(Action::is_service_step);
    let journal_store = store.clone();
    let journal = services::runtime::blocking(move || {
        task_history::save(
            &journal_store,
            request_id,
            &actions,
        )
    })
    .await;
    let mut follow_totals =
        services::generation::metrics::Totals::default();
    if let Some(config) = follow_config
        && conversation_only
        && journal.is_ok()
        && !token.is_cancelled()
        && state.peek().is_chat_queue_empty(id)
    {
        let follow_token = token.child_token();
        state.write().with_run_mut(id, |run| {
            *run.follow_up =
                Some((request_id, follow_token.clone()));
        });
        if let Err(error) = send_follow_ups(
            state,
            &store,
            id,
            request_id,
            config,
            &follow_token,
            &mut follow_totals,
        )
        .await
        {
            tracing::warn!(
                "Не удалось продолжить серию реплик: {error:#}"
            );
        }
    }
    {
        let mut value = state.write();
        value.with_run_mut(id, |run| {
            *run.follow_up = None;
            *run.cancelled = None;
        });
        if let Some(mut generation) = generation {
            generation.totals._merge(follow_totals);
            if generation.totals.present {
                value
                    .session_usage
                    .entry(id)
                    .or_default()
                    .add(
                        &generation.model,
                        generation.totals,
                    );
            }
            if value.active == Some(id) {
                value.last_generation = Some(generation);
            }
        }
    }
    saved?;
    journal?;
    if token.is_cancelled() {
        Ok(None)
    } else {
        result
    }
}

/// Отмечает ожидание решения в карточке и однократно отвечает запросу подтверждения.
pub fn answer_action(
    mut state: Signal<AppState>,
    accepted: bool,
) {
    let mut value = state.write();
    if let Some(approval) = value.approval.take() {
        if let Some(request) = value.active_request
            && let Some(actions) =
                value.action_history.get_mut(&request)
        {
            for action in actions
                .iter_mut()
                .filter(|action| action.state == "approval")
            {
                action.state = if accepted {
                    "running"
                } else {
                    "failed"
                }
                .into();
            }
        }
        approval.answer(accepted);
    }
}

/// Передаёт выбранный вариант или текст «Другое» в ожидающий инструмент ask_user.
pub fn answer_question(
    mut state: Signal<AppState>,
    answer: Option<String>,
) {
    let mut value = state.write();
    if let Some(question) = value.question.take() {
        if let Some(request) = value.active_request
            && let Some(actions) =
                value.action_history.get_mut(&request)
        {
            for action in actions
                .iter_mut()
                .filter(|action| action.state == "approval")
            {
                action.state = if answer.is_some() {
                    "running"
                } else {
                    "failed"
                }
                .into();
            }
        }
        question.answer(answer);
    }
}

/// Отменяет активную генерацию и выполняемые инструменты через общий токен.
pub fn cancel(state: Signal<AppState>) {
    // Отмена останавливает текущую серию. Другие отправленные сообщения ждут своей очереди.
    if let Some(token) = &state.read().cancelled {
        token.cancel();
    }
}

fn publish_reply_for(
    mut state: Signal<AppState>,
    store: &Store,
    chat: i64,
    answer: &str,
    elapsed_seconds: Option<f64>,
    repair_reply: Option<i64>,
    on_saved: impl FnOnce(
        &advanced_xopilot::db::Database,
        i64,
    ) -> Result<()>,
) -> Result<i64> {
    anyhow::ensure!(
        !answer.trim().is_empty(),
        "Модель вернула пустой ответ"
    );
    let message = store.with(|db| {
        db.append_chat_message_with(
            chat,
            "ai",
            answer,
            repair_reply,
            &[],
            elapsed_seconds,
            false,
            |id| on_saved(db, id),
        )
    })?;
    let mut value = state.write();
    let id = message.id;
    value.append_visible_for(chat, message);
    value.with_run_mut(chat, |run| run.streaming.clear());
    Ok(id)
}

fn set_request_statuses_for(
    value: &mut AppState,
    chat_id: i64,
    ids: &[i64],
    status: RequestStatus,
    reply: Option<i64>,
) {
    value.with_run_mut(chat_id, |run| {
        for &id in ids {
            run.requests.statuses.insert(id, status);
            if let Some(reply) = reply {
                run.requests.replies.insert(id, reply);
            }
        }
    });
    if value.active == Some(chat_id) {
        value.history_revision += 1;
    } else {
        value.background_revision += 1;
    }
}

pub(super) fn update_team(
    actions: &mut Vec<Action>,
    event: services::agent::TeamSignal,
) {
    use serde_json::json;
    use services::agent::TeamSignal;
    if let TeamSignal::Plan { specialists } = event {
        let members = specialists.into_iter().map(|member| json!({
            "role": member.role, "task": member.task, "state": "pending"
        })).collect::<Vec<_>>();
        actions.push(Action {
            id: usize::MAX
                - 1000
                - actions
                    .iter()
                    .filter(|action| {
                        action.tool
                            == task_history::TEAM_SUMMARY
                    })
                    .count(),
            tool: task_history::TEAM_SUMMARY.into(),
            state: "running".into(),
            output: json!({"members": members}),
            ..Default::default()
        });
    } else if let Some(action) =
        actions.iter_mut().rev().find(|action| {
            action.tool == task_history::TEAM_SUMMARY
        })
    {
        match event {
            TeamSignal::Member {
                index,
                state,
                detail,
            } => {
                if let Some(member) =
                    action.output["members"].get_mut(index)
                {
                    member["state"] = state.into();
                    member["detail"] = detail.into();
                }
            }
            TeamSignal::Done { summary } => {
                action.state = "completed".into();
                action.output["summary"] = summary.into();
            }
            TeamSignal::Plan { .. } => {}
        }
    }
}

/// Итоговая карточка этапов ответа: краткая сводка, как в ChatGPT.
const REPLY_ACTIVITY_ACTION: usize = usize::MAX - 2;

/// Не публикует дополнительную реплику, подготовленную до нового сообщения пользователя.
async fn send_follow_ups(
    state: Signal<AppState>,
    store: &Store,
    chat: i64,
    request_id: i64,
    config: services::generation::Configuration,
    token: &CancellationToken,
    totals: &mut services::generation::metrics::Totals,
) -> Result<()> {
    use services::{generation, reply_series};
    let (history, links) = with_history(
        state,
        store,
        chat,
        false,
        |messages, requests, _| {
            Ok((
                messages.to_vec(),
                requests.replies.clone(),
            ))
        },
    )
    .await?;
    if reply_series::should_skip_follow_ups(
        &history,
        request_id,
        links.get(&request_id).copied(),
    ) {
        return Ok(());
    }
    let current = || {
        let app = state.peek();
        // Window revisions also change for messages in other chats.
        // The request and its cancellation token follow this chat only.
        let pending = if app.active == Some(chat) {
            app.follow_up.as_ref()
        } else {
            app.chat_runs
                .get(&chat)
                .and_then(|run| run.follow_up.as_ref())
        };
        !token.is_cancelled()
            && pending.is_some_and(|(id, token)| {
                *id == request_id && !token.is_cancelled()
            })
            && app.is_chat_queue_empty(chat)
            && app.store.as_ref().is_some_and(|current| {
                current.same_database(store)
            })
    };
    let code_store = store.clone();
    let prepared = services::runtime::blocking(move || {
        let history =
            reply_series::model_history(&history, &links);
        let mut messages = reply_series::batch_prompt(
            &history, request_id,
        );
        let context = services::code_blocks::model_context(
            &code_store,
            chat,
            &history,
        )?;
        services::code_blocks::attach_model_context(
            &mut messages,
            &context,
        );
        Ok((history, messages))
    })
    .await;
    if !current() {
        return Ok(());
    }
    let (history, messages) = prepared?;
    let request_token = token.clone();
    let request_store = store.clone();
    let (answers, call_totals) = services::runtime::background(async move {
        let usage = generation::metrics::Accumulator::default();
        let output = match config {
            generation::Configuration::Api(api) => services::api_chat::REQUEST_STORE.scope(request_store, services::api_chat::generate_follow_ups(api, messages, request_token, Some(&usage))).await,
            local => {
                let (tx, _) = tokio::sync::mpsc::unbounded_channel();
                generation::reply_measured(local, messages, request_token, tx, Some(&usage)).await
            }
        };
        (output.and_then(|output| reply_series::batch_replies(&output, &history)), usage.snapshot().1)
    }).await;
    totals._merge(call_totals);
    if !current() {
        return Ok(());
    }
    // Публикуем в порядке модели без await между репликами, чтобы пользовательская отправка не вклинилась.
    for answer in answers? {
        publish_reply_for(
            state,
            store,
            chat,
            &answer,
            None,
            Some(request_id),
            |_, _| Ok(()),
        )?;
        let mut state = state;
        state.write().note_background_reply(chat);
    }
    Ok(())
}
