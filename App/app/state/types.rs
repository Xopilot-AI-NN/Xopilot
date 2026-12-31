// Описание: Структуры состояния приложения, генерации, команды и метрик сессии.
use crate::services::{
    self,
    chat_store::{Chat, Snapshot},
    db::Store,
    drafts::Draft,
    task_history::{self, RequestStatus},
};
use advanced_xopilot::db::StoredMessage;
use anyhow::Result;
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
    pub scheduled: Vec<ScheduledPrompt>,
    pub message_queue: std::collections::VecDeque<i64>,
    pub requests: task_history::Requests,
    pub live_tokens:
        std::collections::HashMap<i64, (u64, u64)>,
    pub active_request: Option<i64>,
    pub request_started: Option<std::time::Instant>,
    pub follow_up: Option<(i64, CancellationToken)>,
    pub history_revision: u64,
    pub background_revision: u64,
    pub title_revision: u64,
    pub reply_jump: Option<i64>,
    pub changing_chat: bool,
    pub writing_workspace: bool,
    pub screen: Screen,
    pub panel_docked: bool,
    // The drawer has its own subscribers. Toggling it must not invalidate
    // the message history, workspace and composer. Headless states omit it.
    pub sidebar: Option<Signal<bool>>,
    pub pc_panel_chat: Option<i64>,
    pub project_target: Option<String>,
    pub canvas_preview: Option<(i64, String)>,
    pub watching_canvas: Option<i64>,
    pub canvas_target: Option<String>,
    pub canvas_import: Option<services::canvases::Document>,
    pub theme: String,
    pub background: std::sync::Arc<
        crate::app::theme::background::Background,
    >,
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
    pub question: Option<services::agent::Question>,
    pub busy: bool,
    pub uploading: bool,
    pub live_active: bool,
    pub saving_live_model: bool,
    pub live_model_revision: u64,
    pub live_avatar: bool,
    pub live_transcript: Option<(i64, String)>,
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
    pub notifications_muted: bool,
    pub privacy_blur_media: bool,
    pub settings_section: Option<usize>,
    pub api_provider_target: Option<&'static str>,
    pub api_connection_target: Option<String>,
    pub dialog_history: Vec<Screen>,
    pub session_scrolls:
        std::collections::HashMap<String, f64>,
    pub chat_scroll: f64,
    pub last_generation: Option<ChatGeneration>,
    pub chat_runs:
        std::collections::HashMap<i64, ChatRunState>,
}

/// Session-only prompts. The timer owns the permission snapshot, never the UI.
#[derive(Clone)]
pub struct ScheduledPrompt {
    pub(crate) id: uuid::Uuid,
    pub(crate) chat: i64,
    pub(crate) text: String,
    pub(crate) end: std::time::Instant,
    pub(crate) cancel: CancellationToken,
}

#[derive(Clone, Default)]
pub struct ChatRunState {
    pub busy: bool,
    pub message_queue: std::collections::VecDeque<i64>,
    pub requests: task_history::Requests,
    pub active_request: Option<i64>,
    pub approval: Option<services::agent::Approval>,
    pub question: Option<services::agent::Question>,
    pub request_started: Option<std::time::Instant>,
    pub follow_up: Option<(i64, CancellationToken)>,
    pub agent_control: Option<services::agent::Control>,
    pub agent_progress: String,
    pub streaming: String,
    pub cancelled: Option<CancellationToken>,
}

/// A timer can start in a chat whose earlier requests were evicted.
/// Persisted running requests load as Interrupted, so prefer live entries.
pub(super) fn restore_missing_requests(
    live: &mut task_history::Requests,
    saved: task_history::Requests,
) {
    for (id, status) in saved.statuses {
        live.statuses.entry(id).or_insert(status);
    }
    for (id, reply) in saved.replies {
        live.replies.entry(id).or_insert(reply);
    }
}

pub(crate) struct ChatRunMut<'a> {
    pub busy: &'a mut bool,
    pub message_queue:
        &'a mut std::collections::VecDeque<i64>,
    pub requests: &'a mut task_history::Requests,
    pub active_request: &'a mut Option<i64>,
    pub approval: &'a mut Option<services::agent::Approval>,
    pub question: &'a mut Option<services::agent::Question>,
    pub request_started: &'a mut Option<std::time::Instant>,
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
    pub cached_input: u64,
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
            .then_some(self.output as f64 / self.seconds)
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
        self.cached_input = self
            .cached_input
            .saturating_add(totals.cached_input);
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
    pub(crate) fn scheduled_chats(&self) -> Vec<i64> {
        self.scheduled.iter().map(|job| job.chat).collect()
    }

    pub(crate) fn take_scheduled(
        &mut self,
        id: uuid::Uuid,
    ) -> Option<ScheduledPrompt> {
        let index = self
            .scheduled
            .iter()
            .position(|job| job.id == id)?;
        let job = self.scheduled.remove(index);
        job.cancel.cancel();
        Some(job)
    }

    pub(crate) fn sidebar_open(&self) -> bool {
        self.sidebar.is_some_and(|open| open())
    }

    pub(crate) fn set_sidebar(&self, visible: bool) {
        if let Some(mut open) = self.sidebar
            && *open.peek() != visible
        {
            open.set(visible);
        }
    }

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
                approval: &mut self.approval,
                question: &mut self.question,
                request_started: &mut self.request_started,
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
                approval: &mut run.approval,
                question: &mut run.question,
                request_started: &mut run.request_started,
                follow_up: &mut run.follow_up,
                agent_control: &mut run.agent_control,
                agent_progress: &mut run.agent_progress,
                streaming: &mut run.streaming,
                cancelled: &mut run.cancelled,
            };
            f(&mut view)
        }
    }

    /// Убирает карточки, на которые завершённый запрос уже не ждёт ответа.
    pub(crate) fn clear_pending_prompts(
        &mut self,
        chat_id: i64,
    ) {
        self.with_run_mut(chat_id, |run| {
            *run.approval = None;
            *run.question = None;
        });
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
                approval: self.approval.take(),
                question: self.question.take(),
                request_started: self
                    .request_started
                    .take(),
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
            self.approval = None;
            self.question = None;
            self.request_started = None;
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
        if let Some(pos) = self
            .chats
            .iter()
            .position(|item| item.id == chat_id)
            && pos > 0
        {
            let item = self.chats.remove(pos);
            self.chats.insert(0, item);
        }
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
        } else {
            self.background_revision += 1;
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
        self.scheduled.retain(|job| {
            let keep = self
                .chats
                .iter()
                .any(|chat| chat.id == job.chat);
            if !keep {
                job.cancel.cancel();
            }
            keep
        });
        self.unread_chats.retain(|id| {
            *id != snapshot.active
                && self
                    .chats
                    .iter()
                    .any(|chat| chat.id == *id)
        });
        self.active = Some(snapshot.active);
        self.messages = snapshot.messages;
        self.history_revision += 1;
        if let Some(run) =
            self.chat_runs.remove(&snapshot.active)
        {
            self.busy = run.busy;
            self.message_queue = run.message_queue;
            self.requests = run.requests;
            restore_missing_requests(
                &mut self.requests,
                snapshot.requests,
            );
            self.active_request = run.active_request;
            self.approval = run.approval;
            self.question = run.question;
            self.request_started = run.request_started;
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

    pub(super) fn restore_queue(&mut self) {
        self.message_queue = Self::queue_from(
            &self.messages,
            &self.requests,
        );
    }

    pub(super) fn queue_from(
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

    pub(super) fn active_requests_for(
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
