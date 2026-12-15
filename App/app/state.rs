// Файл: App/app/state.rs
// Описание: Состояние окна и обработчики; сервисы не зависят от Dioxus.
use crate::services::{
    self,
    chat_store::{Chat, Snapshot},
    db::Store,
    drafts::Draft,
    task_history::{self, Action, RequestStatus},
};
use advanced_xopilot::db::StoredMessage;
use anyhow::{Context, Result};
use dioxus::prelude::*;
use tokio_util::sync::CancellationToken;

pub use services::ui_session::Screen;

#[derive(Clone, Default)]
pub struct AppState {
    pub store: Option<Store>,
    pub session_revision: u64,
    pub chats: Vec<Chat>,
    pub unread_chats: std::collections::HashSet<i64>,
    pub active: Option<i64>,
    pub messages: Vec<StoredMessage>,
    pub bookmarks: std::collections::HashSet<i64>,
    pub draft: Draft,
    pub message_queue: std::collections::VecDeque<i64>,
    pub requests: task_history::Requests,
    pub active_request: Option<i64>,
    pub follow_up: Option<(i64, CancellationToken)>,
    pub history_revision: u64,
    pub title_revision: u64,
    pub reply_jump: Option<i64>,
    pub changing_chat: bool,
    pub writing_workspace: bool,
    pub screen: Screen,
    pub sidebar: bool,
    pub pc_panel_chat: Option<i64>,
    pub canvas_target: Option<String>,
    pub theme: String,
    pub model: String,
    pub model_local: bool,
    pub model_metadata_revision: u64,
    pub workspace: Option<services::workspaces::Workspace>,
    pub workspace_view: bool,
    pub workspace_unsaved: bool,
    pub workspace_file: Option<(i64, String)>,
    pub workspace_files_revision: u64,
    pub chat_edit: Option<i64>,
    pub session_usage:
        std::collections::HashMap<i64, SessionUsage>,
    pub agent: services::agent::Settings,
    pub saving_agent_preferences: bool,
    pub agent_control: Option<services::agent::Control>,
    pub agent_progress: String,
    pub action_history: std::collections::HashMap<
        i64,
        Vec<services::task_history::Action>,
    >,
    pub dismissed_downloads:
        std::collections::HashSet<String>,
    pub approval: Option<services::agent::Approval>,
    pub busy: bool,
    pub uploading: bool,
    pub live_active: bool,
    pub streaming: String,
    /// Presentation state only; it is never saved with the chat.
    pub shown_reply_request: Option<i64>,
    pub reply_entrances: std::collections::VecDeque<(
        i64,
        std::time::Instant,
    )>,
    pub cancelled: Option<CancellationToken>,
    pub error: Option<String>,
    pub ready: bool,
    pub unsaved: bool,
    pub pending_screen: Option<Screen>,
    pub pending_section: Option<Option<usize>>,
    pub workspace_name: String,
    pub notice: Option<String>,
    pub settings_section: Option<usize>,
    pub dialog_history: Vec<Screen>,
    pub session_scrolls:
        std::collections::HashMap<String, f64>,
    pub chat_scroll: f64,
    pub last_generation: Option<ChatGeneration>,
    pub chat_runs:
        std::collections::HashMap<i64, ChatRunState>,
}

#[derive(Clone, Default)]
pub struct ChatRunState {
    pub busy: bool,
    pub message_queue: std::collections::VecDeque<i64>,
    pub requests: task_history::Requests,
    pub active_request: Option<i64>,
    pub follow_up: Option<(i64, CancellationToken)>,
    pub agent_control: Option<services::agent::Control>,
    pub agent_progress: String,
    pub streaming: String,
    pub cancelled: Option<CancellationToken>,
}

pub(crate) struct ChatRunMut<'a> {
    pub busy: &'a mut bool,
    pub message_queue:
        &'a mut std::collections::VecDeque<i64>,
    pub requests: &'a mut task_history::Requests,
    pub active_request: &'a mut Option<i64>,
    pub follow_up: &'a mut Option<(i64, CancellationToken)>,
    pub agent_control:
        &'a mut Option<services::agent::Control>,
    pub agent_progress: &'a mut String,
    pub streaming: &'a mut String,
    pub cancelled: &'a mut Option<CancellationToken>,
}

#[derive(Clone)]
pub struct ChatGeneration {
    pub(crate) chat: i64,
    pub(crate) model: String,
    pub(crate) local: bool,
    pub(crate) elapsed: std::time::Duration,
    pub(crate) metrics:
        services::generation::metrics::Metrics,
    pub(crate) totals:
        services::generation::metrics::Totals,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionUsage {
    pub requests: u64,
    pub calls: u32,
    pub input: u64,
    pub output: u64,
    pub seconds: f64,
    pub exact: bool,
    pub models: std::collections::HashMap<String, u64>,
}

impl SessionUsage {
    pub fn total(&self) -> u64 {
        self.input.saturating_add(self.output)
    }

    pub fn average_rate(&self) -> Option<f64> {
        (self.output > 0 && self.seconds > 0.0)
            .then(|| self.output as f64 / self.seconds)
    }

    pub fn add(
        &mut self,
        model: &str,
        totals: services::generation::metrics::Totals,
    ) {
        self.requests += 1;
        self.calls =
            self.calls.saturating_add(totals.calls);
        self.input =
            self.input.saturating_add(totals.input);
        self.output =
            self.output.saturating_add(totals.output);
        self.seconds += totals.seconds;
        if self.requests == 1 {
            self.exact = totals.exact();
        } else {
            self.exact &= totals.exact();
        }
        *self
            .models
            .entry(model.to_string())
            .or_default() += totals.total();
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TeamMemberState {
    pub role: String,
    pub task: String,
    pub state: String,
    pub detail: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TeamState {
    pub members: Vec<TeamMemberState>,
    pub summary: Option<String>,
    pub done: bool,
}

impl TeamState {
    pub fn active_count(&self) -> usize {
        self.members
            .iter()
            .filter(|m| m.state == "running")
            .count()
    }

    pub fn from_actions(
        actions: &[services::task_history::Action],
    ) -> Option<Self> {
        let action = actions.iter().rev().find(|a| {
            a.tool == services::task_history::TEAM_SUMMARY
        })?;
        let members = action.output["members"]
            .as_array()
            .or_else(|| {
                action.arguments["members"].as_array()
            })?
            .iter()
            .map(|m| TeamMemberState {
                role: m["role"]
                    .as_str()
                    .unwrap_or_default()
                    .into(),
                task: m["task"]
                    .as_str()
                    .unwrap_or_default()
                    .into(),
                state: m["state"]
                    .as_str()
                    .unwrap_or("pending")
                    .into(),
                detail: m["detail"]
                    .as_str()
                    .unwrap_or_default()
                    .into(),
            })
            .collect();
        let summary = action.output["summary"]
            .as_str()
            .map(ToOwned::to_owned);
        let done = action.output["done"]
            .as_bool()
            .unwrap_or(action.state != "running");
        Some(Self {
            members,
            summary,
            done,
        })
    }
}

impl AppState {
    pub(crate) fn workspace_locked(&self) -> bool {
        self.changing_chat || self.writing_workspace
    }

    pub fn model_connection_changed(&mut self) {
        self.model_metadata_revision =
            self.model_metadata_revision.wrapping_add(1);
    }

    pub fn any_busy(&self) -> bool {
        self.busy
            || self.chat_runs.values().any(|run| run.busy)
    }

    pub fn is_chat_busy(&self, chat_id: i64) -> bool {
        if self.active == Some(chat_id) {
            self.busy
        } else {
            self.chat_runs
                .get(&chat_id)
                .is_some_and(|run| run.busy)
        }
    }

    pub fn is_request_active(
        &self,
        request_id: i64,
    ) -> bool {
        self.active_request == Some(request_id)
            || self.chat_runs.values().any(|run| {
                run.active_request == Some(request_id)
            })
    }

    pub(crate) fn is_chat_queue_empty(
        &self,
        chat_id: i64,
    ) -> bool {
        if self.active == Some(chat_id) {
            self.message_queue.is_empty()
        } else {
            self.chat_runs.get(&chat_id).is_none_or(|run| {
                run.message_queue.is_empty()
            })
        }
    }

    pub(crate) fn next_queued_request(
        &self,
        chat_id: i64,
    ) -> Option<i64> {
        if self.active == Some(chat_id) {
            self.message_queue.front().copied()
        } else {
            self.chat_runs.get(&chat_id).and_then(|run| {
                run.message_queue.front().copied()
            })
        }
    }

    pub(crate) fn streaming_for(
        &self,
        chat_id: i64,
    ) -> String {
        if self.active == Some(chat_id) {
            self.streaming.clone()
        } else {
            self.chat_runs
                .get(&chat_id)
                .map(|run| run.streaming.clone())
                .unwrap_or_default()
        }
    }

    pub(crate) fn with_run_mut<R>(
        &mut self,
        chat_id: i64,
        f: impl FnOnce(&mut ChatRunMut<'_>) -> R,
    ) -> R {
        if self.active == Some(chat_id) {
            let mut view = ChatRunMut {
                busy: &mut self.busy,
                message_queue: &mut self.message_queue,
                requests: &mut self.requests,
                active_request: &mut self.active_request,
                follow_up: &mut self.follow_up,
                agent_control: &mut self.agent_control,
                agent_progress: &mut self.agent_progress,
                streaming: &mut self.streaming,
                cancelled: &mut self.cancelled,
            };
            f(&mut view)
        } else {
            let run =
                self.chat_runs.entry(chat_id).or_default();
            let mut view = ChatRunMut {
                busy: &mut run.busy,
                message_queue: &mut run.message_queue,
                requests: &mut run.requests,
                active_request: &mut run.active_request,
                follow_up: &mut run.follow_up,
                agent_control: &mut run.agent_control,
                agent_progress: &mut run.agent_progress,
                streaming: &mut run.streaming,
                cancelled: &mut run.cancelled,
            };
            f(&mut view)
        }
    }

    pub(crate) fn cleanup_run(&mut self, chat_id: i64) {
        if self.active != Some(chat_id)
            && self.chat_runs.get(&chat_id).is_some_and(
                |run| {
                    !run.busy
                        && run.message_queue.is_empty()
                        && run.active_request.is_none()
                },
            )
        {
            self.chat_runs.remove(&chat_id);
        }
    }

    pub(crate) fn save_active_run(&mut self) {
        let Some(old_id) = self.active else { return };
        let keep = self.busy
            || !self.message_queue.is_empty()
            || self.active_request.is_some()
            || !self.streaming.is_empty();
        if keep {
            let run = ChatRunState {
                busy: std::mem::take(&mut self.busy),
                message_queue: std::mem::take(
                    &mut self.message_queue,
                ),
                requests: std::mem::take(
                    &mut self.requests,
                ),
                active_request: self.active_request.take(),
                follow_up: self.follow_up.take(),
                agent_control: self.agent_control.take(),
                agent_progress: std::mem::take(
                    &mut self.agent_progress,
                ),
                streaming: std::mem::take(
                    &mut self.streaming,
                ),
                cancelled: self.cancelled.take(),
            };
            self.chat_runs.insert(old_id, run);
        } else {
            self.chat_runs.remove(&old_id);
            self.busy = false;
            self.message_queue.clear();
            self.active_request = None;
            self.follow_up = None;
            self.agent_control = None;
            self.agent_progress.clear();
            self.streaming.clear();
            self.cancelled = None;
        }
    }

    /// Записываю сообщение сразу. В очереди остаётся только ID для будущей генерации.
    pub fn enqueue_message(
        &mut self,
        draft: &Draft,
        clear_draft: bool,
    ) -> Result<()> {
        if draft.text.trim().is_empty()
            && draft.files.is_empty()
        {
            return Ok(());
        }
        anyhow::ensure!(
            !self.changing_chat,
            "Подождите, пока откроется чат"
        );
        let chat = self.active.context("Чат не выбран")?;
        let store = self
            .store
            .as_ref()
            .context("Хранилище ещё не открыто")?;
        let message = store.with(|db| {
            db.append_chat_message_with(
                chat,
                "user",
                &draft.text,
                draft.reply_to,
                &draft.files,
                None,
                clear_draft,
                |id| RequestStatus::Queued.save(db, id),
            )
        })?;
        let steering = self.message_queue.is_empty()
            && draft.files.is_empty()
            && draft.reply_to.is_none()
            && self
                .cancelled
                .as_ref()
                .is_some_and(|token| !token.is_cancelled())
            && self.agent_control.as_ref().is_some_and(
                |control| {
                    control
                        .submit_saved(
                            message.id,
                            &draft.text,
                        )
                        .is_ok()
                },
            );
        if !steering {
            self.message_queue.push_back(message.id);
        }
        self.requests
            .statuses
            .insert(message.id, RequestStatus::Queued);
        if let Some((_, token)) = &self.follow_up {
            token.cancel();
        }
        self.append_visible(message);
        Ok(())
    }

    pub(crate) fn append_visible(
        &mut self,
        message: StoredMessage,
    ) {
        if let Some(id) = self.active {
            self.append_visible_for(id, message);
        }
    }

    pub(crate) fn append_visible_for(
        &mut self,
        chat_id: i64,
        message: StoredMessage,
    ) {
        if let Some(chat) = self
            .chats
            .iter_mut()
            .find(|item| item.id == chat_id)
        {
            if chat.count == 0 && message.role == "user" {
                let title =
                    if message.content.trim().is_empty() {
                        message.attachments.first().map_or(
                            "Новый чат",
                            |file| file.0.as_str(),
                        )
                    } else {
                        message.content.trim()
                    };
                chat.title =
                    title.chars().take(50).collect();
            }
            chat.count += 1;
        }
        if self.active == Some(chat_id) {
            if matches!(
                message.role.as_str(),
                "ai" | "assistant"
            ) {
                let shown = self.active_request.is_some()
                    && self.active_request
                        == self.shown_reply_request;
                if shown {
                    self.shown_reply_request = None;
                } else if !message.content.trim().is_empty()
                {
                    if self.reply_entrances.len() >= 8 {
                        self.reply_entrances.pop_front();
                    }
                    self.reply_entrances.push_back((
                        message.id,
                        std::time::Instant::now(),
                    ));
                }
            }
            self.messages.push(message);
            self.history_revision += 1;
        }
    }

    pub(crate) fn can_animate_reply(
        &self,
        id: i64,
    ) -> bool {
        self.reply_entrances.iter().any(
            |(reply, arrival)| {
                *reply == id
                    && arrival.elapsed()
                        < std::time::Duration::from_secs(1)
            },
        )
    }

    pub(crate) fn note_background_reply(
        &mut self,
        chat_id: i64,
    ) {
        if self.active != Some(chat_id) {
            self.unread_chats.insert(chat_id);
        }
    }

    /// Применяет снимок текущего чата к сигналам окна.
    pub fn apply(&mut self, snapshot: Snapshot) {
        if self.active != Some(snapshot.active) {
            self.save_active_run();
            self.reply_entrances.clear();
            self.workspace_file = None;
        }
        self.chats = snapshot.chats;
        self.unread_chats.retain(|id| {
            *id != snapshot.active
                && self
                    .chats
                    .iter()
                    .any(|chat| chat.id == *id)
        });
        self.active = Some(snapshot.active);
        self.messages = snapshot.messages;
        if let Some(run) =
            self.chat_runs.remove(&snapshot.active)
        {
            self.busy = run.busy;
            self.message_queue = run.message_queue;
            self.requests = run.requests;
            self.active_request = run.active_request;
            self.follow_up = run.follow_up;
            self.agent_control = run.agent_control;
            self.agent_progress = run.agent_progress;
            self.streaming = run.streaming;
            self.cancelled = run.cancelled;
        } else if !self.busy {
            self.requests = snapshot.requests;
            self.restore_queue();
        }
        self.bookmarks = snapshot.bookmarks;
        self.draft = snapshot.draft;
        self.theme = snapshot.theme;
        self.workspace = snapshot.workspace;
        self.workspace_name = snapshot.workspace_name;
    }

    fn restore_queue(&mut self) {
        self.message_queue = Self::queue_from(
            &self.messages,
            &self.requests,
        );
    }

    fn queue_from(
        messages: &[StoredMessage],
        requests: &task_history::Requests,
    ) -> std::collections::VecDeque<i64> {
        messages
            .iter()
            .filter_map(|message| {
                (requests.statuses.get(&message.id)
                    == Some(&RequestStatus::Queued))
                .then_some(message.id)
            })
            .collect()
    }

    fn active_requests_for(
        &self,
        chat_id: i64,
        primary: i64,
        fallback_messages: &[StoredMessage],
    ) -> Vec<i64> {
        let (messages, statuses) = if self.active
            == Some(chat_id)
        {
            (&self.messages[..], &self.requests.statuses)
        } else if let Some(run) =
            self.chat_runs.get(&chat_id)
        {
            (fallback_messages, &run.requests.statuses)
        } else {
            return vec![primary];
        };
        std::iter::once(primary)
            .chain(messages.iter().filter_map(|message| {
                (statuses.get(&message.id)
                    == Some(&RequestStatus::Applying))
                .then_some(message.id)
            }))
            .collect()
    }
}

/// Передаёт ошибку действия в общий блок уведомлений над вводом.
pub fn report(
    mut state: Signal<AppState>,
    result: Result<()>,
) {
    if let Err(error) = result {
        state.write().error = Some(format!("{error:#}"));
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
        value.sidebar = false;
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
        }) => {
            // Карта прокрутки устанавливается до эффектов вновь открываемых окон.
            if let Ok(json) =
                serde_json::to_string(&session.scrolls)
            {
                document::eval(&format!(
                    "window.xopilotDialogScroll = new Map(Object.entries({json}));"
                ));
            }
            document::eval(&format!(
                "window.xopilotChatScroll = {};",
                session.chat_scroll
            ));
            let mut value = state.write();
            value.store = Some(store);
            value.agent = agent;
            value.action_history = actions;
            value.apply(snapshot);
            value.screen = session.screen;
            value.settings_section =
                session.settings_section;
            value.sidebar = session.sidebar;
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
    let store = store(state)?;
    let (active, session, revision, title_rev) = {
        let value = state.peek();
        (
            value.active,
            value.session_revision,
            value.history_revision,
            value.title_revision,
        )
    };
    let snapshot =
        services::runtime::background(async move {
            let snapshot = services::chat_store::snapshot(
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
    Ok(())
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

#[cfg(test)]
mod workspace_tests {
    use super::*;

    #[test]
    fn workspace_writes_and_chat_changes_exclude_each_other()
     {
        VirtualDom::new(|| rsx! {}).in_scope(
            ScopeId::ROOT,
            || {
                let state = Signal::new(AppState {
                    screen: Screen::Workspaces,
                    ..AppState::default()
                });

                let change =
                    ChatChange::begin(state).unwrap();
                assert!(
                    WorkspaceWrite::begin(state).is_none()
                );
                dismiss(state);
                assert_eq!(
                    state.peek().screen,
                    Screen::Workspaces
                );
                drop(change);

                let write =
                    WorkspaceWrite::begin(state).unwrap();
                assert!(ChatChange::begin(state).is_err());
                navigate(state, Screen::Chats);
                assert_eq!(
                    state.peek().screen,
                    Screen::Workspaces
                );
                drop(write);

                navigate(state, Screen::Chats);
                assert_eq!(
                    state.peek().screen,
                    Screen::Chats
                );
            },
        );
    }
}

/// Переключает чат после проверки занятости и сбрасывает контекст модели.
pub async fn switch_chat(
    state: Signal<AppState>,
    id: i64,
) -> Result<()> {
    anyhow::ensure!(
        !state.read().live_active,
        "Остановите Live перед сменой или удалением чата"
    );
    anyhow::ensure!(
        !state.read().uploading,
        "Дождитесь чтения вложений"
    );
    anyhow::ensure!(
        !state.read().unsaved,
        "Сохраните или закройте редактор перед сменой чата"
    );
    let _change = ChatChange::begin(state)?;
    persist_draft(state).await?;
    if !state.read().any_busy() {
        services::runtime::blocking(
            services::litert::reset_context,
        )
        .await?;
    }
    open_changed_chat(state, id).await
}

/// Создаёт и открывает ветку истории до выбранной реплики.
pub async fn branch_chat(
    state: Signal<AppState>,
    source: i64,
    message: i64,
) -> Result<()> {
    {
        let value = state.peek();
        anyhow::ensure!(
            value.active == Some(source),
            "Исходный чат уже закрыт"
        );
        anyhow::ensure!(
            !value.live_active,
            "Остановите Live перед ветвлением"
        );
        anyhow::ensure!(
            !value.uploading,
            "Дождитесь чтения вложений"
        );
        anyhow::ensure!(
            value.message_queue.is_empty(),
            "Дождитесь отправки сообщений"
        );
        ensure_chat_editor_clean(&value)?;
    }
    let _change = ChatChange::begin(state)?;
    persist_draft(state).await?;
    if !state.read().any_busy() {
        services::runtime::blocking(
            services::litert::reset_context,
        )
        .await?;
    }
    ensure_chat_editor_clean(&state.peek())?;
    let store = store(state)?;
    let branch =
        services::runtime::background(async move {
            store
                .run(move |db| {
                    Ok(db.branch_chat(source, message)?)
                })
                .await
        })
        .await?;
    open_changed_chat(state, branch).await
}

/// Создаёт пустой чат, предварительно сохранив предыдущий черновик.
pub async fn new_chat(
    state: Signal<AppState>,
) -> Result<()> {
    create_chat(state, None).await
}

pub async fn new_project_chat(
    state: Signal<AppState>,
    workspace: String,
) -> Result<()> {
    create_chat(state, Some(workspace)).await
}

async fn create_chat(
    mut state: Signal<AppState>,
    workspace: Option<String>,
) -> Result<()> {
    {
        let mut value = state.write();
        if value.changing_chat {
            return Ok(());
        }
        let same_workspace =
            match (&workspace, &value.workspace) {
                (None, None) => true,
                (Some(target), Some(current)) => {
                    current.id == *target
                }
                _ => false,
            };
        if value.active.is_some()
            && value.messages.is_empty()
            && value.draft == Draft::default()
            && same_workspace
        {
            value.screen = Screen::Chat;
            value.dialog_history.clear();
            value.sidebar = false;
            return Ok(());
        }
    }
    anyhow::ensure!(
        !state.read().live_active,
        "Остановите Live перед сменой или удалением чата"
    );
    anyhow::ensure!(
        !state.read().uploading,
        "Дождитесь чтения вложений"
    );
    anyhow::ensure!(
        !state.read().unsaved,
        "Сохраните или закройте редактор перед созданием чата"
    );
    let draft = if workspace.is_some() {
        Draft::default()
    } else {
        Draft {
            reply_to: None,
            ..state.read().draft.clone()
        }
    };
    let _change = ChatChange::begin(state)?;
    persist_draft(state).await?;
    if !state.read().any_busy() {
        services::runtime::blocking(
            services::litert::reset_context,
        )
        .await?;
    }
    ensure_chat_editor_clean(&state.peek())?;
    let store = store(state)?;
    let id = services::runtime::background(async move {
        store
            .run(move |db| {
                db.create_chat_with("Новый чат", |id| {
                    services::drafts::write_draft(db, id, &draft)?;
                    if let Some(workspace) = workspace {
                        services::workspaces::assign_chat_in(db, id, &workspace)?;
                    }
                    Ok(())
                })
            })
            .await
    })
    .await?;
    open_changed_chat(state, id).await
}

fn ensure_chat_editor_clean(
    value: &AppState,
) -> Result<()> {
    anyhow::ensure!(
        !value.unsaved,
        "Сохраните или закройте редактор перед сменой чата"
    );
    Ok(())
}

async fn open_changed_chat(
    mut state: Signal<AppState>,
    id: i64,
) -> Result<()> {
    ensure_chat_editor_clean(&state.peek())?;
    refresh(state, Some(id)).await?;
    let mut value = state.write();
    ensure_chat_editor_clean(&value)?;
    value.screen = Screen::Chat;
    value.dialog_history.clear();
    value.sidebar = false;
    Ok(())
}

pub(crate) async fn edit_chat(
    mut state: Signal<AppState>,
    chat: i64,
    title: String,
    placement: services::workspaces::Placement,
) -> Result<()> {
    {
        let app = state.peek();
        anyhow::ensure!(
            !app.is_chat_busy(chat),
            "Остановите ответ перед переносом чата"
        );
        anyhow::ensure!(
            !app.workspace_unsaved && !app.unsaved,
            "Сохраните изменения в редакторе перед переносом"
        );
        anyhow::ensure!(
            !app.live_active && !app.uploading,
            "Дождитесь завершения Live или чтения вложений"
        );
    }
    let _change = ChatChange::begin(state)?;
    let store = store(state)?;
    let worker = store.clone();
    let new_title = title.trim().to_owned();
    let workspace =
        services::runtime::blocking(move || {
            services::workspaces::edit_chat(
                &worker, chat, &title, placement,
            )
        })
        .await?;
    let mut app = state.write();
    if !app
        .store
        .as_ref()
        .is_some_and(|active| active.same_database(&store))
    {
        return Ok(());
    }
    app.set_chat_title(chat, new_title);
    if app.active == Some(chat) {
        let moved = app.workspace.as_ref().map(|w| &w.id)
            != workspace.as_ref().map(|w| &w.id);
        app.workspace_name =
            workspace.as_ref().map_or_else(
                || "Все чаты".into(),
                |w| w.name.clone(),
            );
        if moved {
            app.workspace_file = None;
            app.workspace_view = workspace
                .as_ref()
                .is_some_and(|w| !w.folder.is_empty());
        }
        app.workspace = workspace;
    }
    if app.chat_edit == Some(chat) {
        app.chat_edit = None;
    }
    Ok(())
}

/// Удаляет выбранный чат и обновляет доступную историю.
pub async fn delete_chat(
    state: Signal<AppState>,
    id: i64,
) -> Result<()> {
    anyhow::ensure!(
        !state.read().live_active,
        "Остановите Live перед сменой или удалением чата"
    );
    anyhow::ensure!(
        !state.read().uploading,
        "Дождитесь чтения вложений"
    );
    if state.read().is_chat_busy(id) {
        anyhow::bail!(
            "Остановите текущий ответ перед удалением чата"
        );
    }
    let _change = ChatChange::begin(state)?;
    let store = store(state)?;
    let cleanup = services::runtime::background(async move {
        store
            .run(move |db| {
                let candidates =
                    services::attachments::collect_chat_paths(
                        db, id,
                    )?;
                let deleted = db.delete_chat(id)?;
                if !deleted || candidates.is_empty() {
                    return Ok(None);
                }
                let still_referenced =
                    services::attachments::collect_referenced_paths(
                        db,
                    )?;
                Ok(Some((candidates, still_referenced)))
            })
            .await
    })
    .await?;
    if let Some((candidates, still_referenced)) = cleanup {
        services::runtime::blocking(move || {
            let root = services::paths::app_data_dir()?;
            services::attachments::cleanup_unreferenced_chat_files(
                &root,
                &candidates,
                &still_referenced,
            );
            Ok(())
        })
        .await?;
    }
    if !state.read().any_busy() {
        services::runtime::blocking(
            services::litert::reset_context,
        )
        .await?;
    }
    refresh(state, None).await
}

/// Enter и кнопка сохраняют реплику одним путём даже во время стриминга.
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
                "Управление ПК принимает только текст команды, без цитат и вложений"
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

/// Повторно запускает один запрос, очищая его прежний журнал шагов.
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
            || value.changing_chat
            || value.active_request.is_some()
            || value.message_queue.contains(&request_id)
        {
            return;
        }
        if let Some(store) = value.store.as_ref()
            && let Err(error) = store.with(|db| {
                RequestStatus::Queued.save(db, request_id)
            })
        {
            value.error = Some(format!("{error:#}"));
            return;
        }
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
struct ReplyUpdates {
    text: String,
    summaries: std::collections::HashMap<usize, String>,
}

impl ReplyUpdates {
    fn pending(&self) -> bool {
        !self.text.is_empty() || !self.summaries.is_empty()
    }

    fn flush(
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
            app.with_run_mut(chat, |run| {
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

#[cfg(test)]
mod reply_update_tests {
    use super::*;

    #[test]
    fn only_a_new_visible_reply_without_a_stream_gets_an_entrance()
     {
        let mut app = AppState {
            active: Some(1),
            active_request: Some(10),
            shown_reply_request: Some(10),
            ..AppState::default()
        };
        let reply =
            |id, role: &str, content: &str| StoredMessage {
                id,
                role: role.into(),
                content: content.into(),
                quote: None,
                reply_to: None,
                attachments: vec![],
                created_at: 0,
                elapsed_seconds: None,
            };
        app.append_visible_for(
            1,
            reply(11, "ai", "Уже было в потоке"),
        );
        assert!(!app.can_animate_reply(11));
        app.append_visible_for(
            2,
            reply(12, "ai", "Фоновый ответ"),
        );
        assert!(!app.can_animate_reply(12));
        app.append_visible_for(
            1,
            reply(13, "user", "Сообщение пользователя"),
        );
        app.append_visible_for(1, reply(14, "ai", "\n"));
        assert!(!app.can_animate_reply(13));
        assert!(!app.can_animate_reply(14));
        app.append_visible_for(
            1,
            reply(15, "assistant", "Ответ целиком"),
        );
        assert!(app.can_animate_reply(15));
    }

    #[test]
    fn batching_preserves_text_order_and_keeps_background_chat_isolated()
     {
        VirtualDom::new(|| rsx! {}).in_scope(ScopeId::ROOT, || {
            let mut app = AppState { active: Some(2), streaming: "другой чат".into(), ..AppState::default() };
            app.action_history.insert(7, vec![Action { id: 8, output: serde_json::json!({"result": "начало"}), ..Default::default() }]);
            let state = Signal::new(app);
            let mut updates = ReplyUpdates::default();
            updates.text.push_str("первый ");
            updates.text.push_str("второй");
            updates.summaries.entry(8).or_default().push_str(" и конец");
            updates.flush(state, 1, 7);
            updates.flush(state, 1, 7);
            let app = state.peek();
            assert_eq!(app.streaming, "другой чат");
            assert_eq!(app.streaming_for(1), "первый второй");
            assert_eq!(app.action_history[&7][0].output["result"], "начало и конец");
            assert!(!updates.pending());
        });
    }
}

/// Выполняю первую реплику с прежним стримингом и инструментами агента.
async fn send_one(
    mut state: Signal<AppState>,
    id: i64,
    request_id: i64,
    pinned_config: Option<
        services::generation::Configuration,
    >,
) -> Result<Option<String>> {
    let store = store(state)?;
    store.with(|db| {
        RequestStatus::Running.save(db, request_id)
    })?;
    let token = CancellationToken::new();
    let usage =
        services::generation::metrics::Accumulator::default(
        );
    let control =
        services::agent::Control::measured(usage.clone());
    {
        let mut value = state.write();
        value.with_run_mut(id, |run| {
            run.message_queue.pop_front();
            run.requests
                .statuses
                .insert(request_id, RequestStatus::Running);
            *run.active_request = Some(request_id);
            run.streaming.clear();
            *run.cancelled = Some(token.clone());
            *run.agent_control = Some(control.clone());
        });
        value.action_history.remove(&request_id);
        if value.shown_reply_request == Some(request_id) {
            value.shown_reply_request = None;
        }
        if value.active == Some(id) {
            value.history_revision += 1;
            value.last_generation = None;
        }
        value.error = None;
    }
    let started = std::time::Instant::now();
    let mut reply_saved = false;
    let mut renamed_by_tool = false;
    let mut follow_config = None;
    let mut generation = None;
    let mut cached_title_history = Vec::new();
    let result = async {
        let history = if state.peek().active == Some(id) {
            let value = state.read();
            let history = services::reply_series::model_history(&value.messages, &value.requests.replies);
            services::reply_series::history_for_request(&history, request_id, &value.message_queue)?
        } else {
            let db_store = store.clone();
            let db_messages = services::runtime::blocking(move || {
                db_store.with(|db| Ok(db.get_messages(id)?))
            }).await?;
            let value = state.peek();
            let run = value.chat_runs.get(&id);
            let empty_replies = std::collections::HashMap::new();
            let empty_queue = std::collections::VecDeque::new();
            let replies = run.map(|r| &r.requests.replies).unwrap_or(&empty_replies);
            let queue = run.map(|r| &r.message_queue).unwrap_or(&empty_queue);
            let history = services::reply_series::model_history(&db_messages, replies);
            services::reply_series::history_for_request(&history, request_id, queue)?
        };
        let request = history.last().context("Сообщение отсутствует в истории")?.content.clone();
        let title_history = history.clone();
        cached_title_history = title_history.clone();
        let title_request = request.clone();
        let worker_store = store.clone();
        let pinned_for_worker = pinned_config.clone();
        let (config, workspace, agent_settings) = services::runtime::blocking(move || {
            // Ошибка извлечения памяти не должна мешать ответу на сохранённое сообщение.
            if let Err(error) = services::user_memory::capture(&worker_store, &request) {
                tracing::warn!("Не удалось автоматически сохранить память: {error}");
            }
            let config = match pinned_for_worker {
                Some(pinned) => pinned,
                None => services::generation::selected(&worker_store)?,
            };
            Ok((
                config,
                services::workspaces::chat_workspace(&worker_store, id)?,
                services::agent::settings(&worker_store, id)?,
            ))
        }).await?;
        // Кодеки WebView работают в UI-контексте. Подготовленные данные
        // кешируются по содержимому и повторно используются из истории.
        services::media::prepare_history(&history, &token).await?;
        let worker_store = store.clone();
        let worker_workspace = workspace.clone();
        let messages = services::runtime::blocking(move || {
            let instructions = format!("{}\n{}", services::profile::instructions_for_workspace(&worker_store, &worker_workspace.id)?, worker_workspace.instructions);
            let mut messages = services::api_chat::build_messages(&history, &instructions);
            let code_context = services::code_blocks::model_context(&worker_store, id, &history)?;
            services::code_blocks::attach_model_context(&mut messages, &code_context);
            Ok(messages)
        }).await?;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let request_token = token.clone();
        let (events, mut event_rx) = tokio::sync::mpsc::unbounded_channel();
        let worker_settings = agent_settings.clone();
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
        let task = services::runtime::runtime().spawn(async move {
            let result = services::agent_modes::run_reply(first_config, messages, request_token, tx, context, allow_inline).await;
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
        while text_open || events_open {
            tokio::select! {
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
                                updates.text.push_str(&delta);
                            }
                        },
                        None => text_open = false,
                    }
                }
                event = event_rx.recv(), if events_open => {
                    match event {
                        Some(services::agent::Event::Text(text)) => {
                            updates.text.push_str(&text);
                        },
                        Some(services::agent::Event::ResetText) => {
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
                            state.write().action_history.entry(request_id).or_default().push(Action {
                                id, tool: task_history::MODEL_STEP.into(), state: "running".into(),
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
                            value.approval = Some(approval);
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
                            if let Some(action) = state.write().action_history.entry(request_id)
                                .or_default().iter_mut().find(|action| action.id == tool_id)
                            {
                                action.state = if interrupted { "interrupted" } else if output["ok"] == true { "completed" } else { "failed" }.into();
                                if !interrupted && output["ok"] == true && action.tool == "rename_chat" {
                                    new_chat_title = output["title"].as_str().map(str::to_owned);
                                }
                                changed_project = !interrupted && output["ok"] == true && action.tool == "write_project_file";
                                action.output = output;
                                action.seconds = seconds;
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
        let (outcome, metrics, totals) = match task.await {
            Ok(measured) => measured,
            Err(error) => (Err(error.into()), None, Default::default()),
        };
        let services::api_chat::ChatReply { text: answer, image } = outcome?;
        if token.is_cancelled() {
            return Ok(None);
        }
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
        value.approval = None;
        if value.active == Some(id) {
            value.agent_control = None;
            value.agent_progress.clear();
            value.streaming.clear();
            value.active_request = None;
            value.restore_queue();
        } else {
            let db_messages =
                store.with(|db| Ok(db.get_messages(id)?));
            value.with_run_mut(id, |run| {
                *run.agent_control = None;
                run.agent_progress.clear();
                run.streaming.clear();
                *run.active_request = None;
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
    for action in
        value.action_history.values_mut().flatten()
    {
        if action.state == "approval" {
            action.state =
                if accepted { "running" } else { "failed" }
                    .into();
        }
    }
    if let Some(approval) = value.approval.take() {
        approval.answer(accepted);
    }
}

/// Отменяет активную генерацию и выполняемые инструменты через общий токен.
pub fn cancel(state: Signal<AppState>) {
    // Отмена останавливает текущую серию. Другие отправленные сообщения ждут своей очереди.
    if let Some(token) = &state.read().cancelled {
        token.cancel();
    }
}

/// Записывает переписку выбранного чата в Markdown.
pub async fn export_chat(
    mut state: Signal<AppState>,
) -> Result<()> {
    let store = store(state)?;
    let root = services::paths::app_data_dir()?;
    let id =
        state.read().active.context("Чат не выбран")?;
    let path = services::runtime::blocking(move || {
        store.with(|db| {
            let title = db
                .list_chats()?
                .into_iter()
                .find(|c| c.0 == id)
                .map(|c| c.1)
                .unwrap_or_default();
            services::exports::save_markdown_at(
                &root,
                &title,
                &db.get_messages(id)?,
            )
        })
    })
    .await?;
    state.write().notice = Some(format!(
        "Экспорт сохранён: {}",
        path.display()
    ));
    Ok(())
}

/// Публикую реплику одним обновлением: поток исчезает вместе с появлением постоянного пузырька.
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

impl AppState {
    pub(crate) fn set_chat_title(
        &mut self,
        chat_id: i64,
        title: String,
    ) {
        if let Some(chat) = self
            .chats
            .iter_mut()
            .find(|item| item.id == chat_id)
        {
            chat.title = title;
            self.title_revision += 1;
        }
    }

    pub(crate) fn snapshot_stale(
        &self,
        chat_id: i64,
        history_rev: u64,
        title_rev: u64,
    ) -> bool {
        self.active == Some(chat_id)
            && (self.history_revision != history_rev
                || self.title_revision != title_rev)
    }
}

fn apply_chat_title(
    mut state: Signal<AppState>,
    chat_id: i64,
    title: String,
) {
    state.write().set_chat_title(chat_id, title);
}

async fn spawn_chat_title_generation(
    state: Signal<AppState>,
    store: Store,
    chat_id: i64,
    config: services::generation::Configuration,
    history: Vec<advanced_xopilot::db::StoredMessage>,
    answer: String,
) {
    let Some(expected) = state
        .peek()
        .chats
        .iter()
        .find(|item| item.id == chat_id)
        .map(|item| item.title.clone())
    else {
        return;
    };
    let token = CancellationToken::new();
    match services::chat_title::generate_title(
        config,
        &history,
        Some(&answer),
        token,
    )
    .await
    {
        Ok(title) => {
            let save_store = store.clone();
            let saved_title = title.clone();
            let previous = expected.clone();
            match services::runtime::blocking(move || {
                save_store.with(|db| {
                    Ok(db.rename_chat_if(
                        chat_id,
                        &previous,
                        &saved_title,
                    )?)
                })
            })
            .await
            {
                Ok(true)
                    if state
                        .peek()
                        .store
                        .as_ref()
                        .is_some_and(|active| {
                            active.same_database(&store)
                        })
                        && state
                            .peek()
                            .chats
                            .iter()
                            .any(|chat| {
                                chat.id == chat_id
                                    && chat.title
                                        == expected
                            }) =>
                {
                    apply_chat_title(state, chat_id, title)
                }
                Ok(_) => {}
                Err(error) => tracing::warn!(
                    "Не удалось сохранить название чата: {error:#}"
                ),
            }
        }
        Err(error) => {
            tracing::warn!(
                "Не удалось сгенерировать название чата: {error:#}"
            );
        }
    }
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
    }
}

fn update_team(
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
            id: usize::MAX - 3,
            tool: task_history::TEAM_SUMMARY.into(),
            state: "running".into(),
            output: json!({"members": members}),
            ..Default::default()
        });
    } else if let Some(action) =
        actions.iter_mut().find(|action| {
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
    let (revision, history, links) = {
        let value = state.peek();
        if value.active == Some(chat) {
            (
                value.history_revision,
                value.messages.clone(),
                value.requests.replies.clone(),
            )
        } else {
            let db_store = store.clone();
            let db_messages =
                services::runtime::blocking(move || {
                    db_store.with(|db| {
                        Ok(db.get_messages(chat)?)
                    })
                })
                .await?;
            let links = value
                .chat_runs
                .get(&chat)
                .map(|r| r.requests.replies.clone())
                .unwrap_or_default();
            (value.history_revision, db_messages, links)
        }
    };
    let current = || {
        !token.is_cancelled()
            && (state.peek().active != Some(chat)
                || state.peek().history_revision
                    == revision)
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
    let (answers, call_totals) = services::runtime::background(async move {
        let usage = generation::metrics::Accumulator::default();
        let output = match config {
            generation::Configuration::Api(api) => services::api_chat::generate_follow_ups(api, messages, request_token, Some(&usage)).await,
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
            None,
            |_, _| Ok(()),
        )?;
        let mut state = state;
        state.write().note_background_reply(chat);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::AppState;
    use crate::services::chat_store::Chat;
    use advanced_xopilot::db::StoredMessage;

    #[test]
    fn title_update_preserves_history_revision_and_invalidates_stale_snapshot()
     {
        let mut state = AppState {
            active: Some(7),
            chats: vec![Chat {
                id: 7,
                title: "Новый чат".into(),
                count: 1,
            }],
            ..Default::default()
        };
        let initial_history = state.history_revision;
        let initial_title = state.title_revision;

        state.set_chat_title(7, "Краткий заголовок".into());

        assert_eq!(
            state.chats[0].title,
            "Краткий заголовок"
        );
        assert_eq!(state.history_revision, initial_history);
        assert_eq!(state.title_revision, initial_title + 1);
        assert!(state.snapshot_stale(
            7,
            initial_history,
            initial_title
        ));
        assert!(!state.snapshot_stale(
            7,
            state.history_revision,
            state.title_revision
        ));

        let updated_title_rev = state.title_revision;
        state.append_visible(StoredMessage {
            id: 11,
            role: "user".into(),
            content: "Сообщение".into(),
            quote: None,
            reply_to: None,
            attachments: Vec::new(),
            created_at: 0,
            elapsed_seconds: None,
        });

        assert_eq!(state.title_revision, updated_title_rev);
        assert_eq!(
            state.history_revision,
            initial_history + 1
        );
        assert!(state.snapshot_stale(
            7,
            initial_history,
            updated_title_rev
        ));
    }
}
