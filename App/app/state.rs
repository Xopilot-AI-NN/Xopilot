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
    pub active: Option<i64>,
    pub messages: Vec<StoredMessage>,
    pub bookmarks: std::collections::HashSet<i64>,
    pub draft: Draft,
    pub message_queue: std::collections::VecDeque<i64>,
    pub requests: task_history::Requests,
    pub active_request: Option<i64>,
    pub follow_up: Option<CancellationToken>,
    pub history_revision: u64,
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
    pub session_usage:
        std::collections::HashMap<i64, SessionUsage>,
    pub agent: services::agent::Settings,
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
        if let Some(token) = &self.follow_up {
            token.cancel();
        }
        self.append_visible(message);
        Ok(())
    }

    pub(crate) fn append_visible(
        &mut self,
        message: StoredMessage,
    ) {
        if let Some(chat) = self
            .chats
            .iter_mut()
            .find(|item| Some(item.id) == self.active)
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
        self.messages.push(message);
        self.history_revision += 1;
    }

    /// Применяет снимок текущего чата к сигналам окна.
    pub fn apply(&mut self, snapshot: Snapshot) {
        self.chats = snapshot.chats;
        self.active = Some(snapshot.active);
        self.messages = snapshot.messages;
        if !self.busy {
            self.requests = snapshot.requests;
            self.restore_queue();
        }
        self.bookmarks = snapshot.bookmarks;
        self.draft = snapshot.draft;
        self.theme = snapshot.theme;
        self.workspace_name = snapshot.workspace_name;
    }

    fn restore_queue(&mut self) {
        self.message_queue = self
            .messages
            .iter()
            .filter_map(|message| {
                (self.requests.statuses.get(&message.id)
                    == Some(&RequestStatus::Queued))
                .then_some(message.id)
            })
            .collect();
    }

    fn active_requests(&self, primary: i64) -> Vec<i64> {
        std::iter::once(primary)
            .chain(self.messages.iter().filter_map(
                |message| {
                    (self
                        .requests
                        .statuses
                        .get(&message.id)
                        == Some(&RequestStatus::Applying))
                    .then_some(message.id)
                },
            ))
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
    let (active, session, revision) = {
        let value = state.peek();
        (
            value.active,
            value.session_revision,
            value.history_revision,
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
    if value.active == Some(snapshot.active)
        && value.history_revision != revision
    {
        value.bookmarks = snapshot.bookmarks;
        return Ok(());
    }
    value.apply(snapshot);
    value.agent = agent;
    if !value.busy {
        value.action_history = actions;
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
        anyhow::ensure!(
            !state.read().busy,
            "Дождитесь завершения ответа"
        );
        anyhow::ensure!(
            !state.read().changing_chat,
            "Подождите, пока откроется чат"
        );
        anyhow::ensure!(
            !state.read().writing_workspace,
            "Дождитесь завершения операции в проекте"
        );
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
    if state.read().busy {
        anyhow::bail!(
            "Остановите текущий ответ перед сменой чата"
        );
    }
    let _change = ChatChange::begin(state)?;
    persist_draft(state).await?;
    services::runtime::blocking(
        services::litert::reset_context,
    )
    .await?;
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
    services::runtime::blocking(
        services::litert::reset_context,
    )
    .await?;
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
    state: Signal<AppState>,
    workspace: Option<String>,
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
        "Сохраните или закройте редактор перед созданием чата"
    );
    if state.read().busy {
        anyhow::bail!(
            "Остановите текущий ответ перед созданием чата"
        );
    }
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
    services::runtime::blocking(
        services::litert::reset_context,
    )
    .await?;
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
    if state.read().busy {
        anyhow::bail!(
            "Остановите текущий ответ перед удалением чата"
        );
    }
    let _change = ChatChange::begin(state)?;
    let store = store(state)?;
    services::runtime::background(async move {
        store
            .run(move |db| {
                db.delete_chat(id)?;
                Ok(())
            })
            .await
    })
    .await?;
    services::runtime::blocking(
        services::litert::reset_context,
    )
    .await?;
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
    {
        let mut value = state.write();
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
        if let (Some(store), Some(chat)) =
            (value.store.as_ref(), value.active)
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
    }
    send_pending(state).await.map(|_| ())
}

/// Live отправляет расшифровку, сохраняя набираемый вручную черновик.
pub async fn send_live(
    mut state: Signal<AppState>,
    chat: i64,
    text: String,
    frame: Option<(&'static str, Vec<u8>)>,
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
    Ok(send_pending(state).await?.unwrap_or_default())
}

/// Владелец очереди выбирается до первого await. Следующие отправки только добавляют ID.
pub(crate) async fn send_pending(
    mut state: Signal<AppState>,
) -> Result<Option<String>> {
    if state.read().busy
        || state.read().changing_chat
        || state.read().message_queue.is_empty()
    {
        return Ok(None);
    }
    state.write().busy = true;
    let mut first = None;
    loop {
        let next =
            state.peek().message_queue.front().copied();
        let Some(request_id) = next else { break };
        let result = send_one(state, request_id).await;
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
    state.write().busy = false;
    first.unwrap_or(Ok(None))
}

/// Выполняю первую реплику с прежним стримингом и инструментами агента.
async fn send_one(
    mut state: Signal<AppState>,
    request_id: i64,
) -> Result<Option<String>> {
    let id =
        state.read().active.context("Чат не выбран")?;
    let store = store(state)?;
    store.with(|db| {
        RequestStatus::Running.save(db, request_id)
    })?;
    let token = CancellationToken::new();
    {
        let mut value = state.write();
        value.message_queue.pop_front();
        value
            .requests
            .statuses
            .insert(request_id, RequestStatus::Running);
        value.history_revision += 1;
        value.active_request = Some(request_id);
        value.streaming.clear();
        value.cancelled = Some(token.clone());
        value.error = None;
        value.last_generation = None;
    }
    let started = std::time::Instant::now();
    let agent_settings = state.read().agent.clone();
    let control = services::agent::Control::default();
    state.write().agent_control = Some(control.clone());
    let mut reply_saved = false;
    let result = async {
        let history = {
            let value = state.read();
            let history = services::reply_series::model_history(&value.messages, &value.requests.replies);
            services::reply_series::history_for_request(&history, request_id, &value.message_queue)?
        };
        let request = history.last().context("Сообщение отсутствует в истории")?.content.clone();
        let worker_store = store.clone();
        let (config, workspace) = services::runtime::blocking(move || {
            // Ошибка извлечения памяти не должна мешать ответу на сохранённое сообщение.
            if let Err(error) = services::user_memory::capture(&worker_store, &request) {
                tracing::warn!("Не удалось автоматически сохранить память: {error}");
            }
            Ok((
                services::generation::selected(&worker_store)?,
                services::workspaces::chat_workspace(&worker_store, id)?,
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
        let context = services::agent::ContextData {
            store: store.clone(),
            chat: id,
            workspace,
            settings: worker_settings.clone(),
            control,
            events,
        };
        let first_config = config.clone();
        let (model, local) = {
            let value = state.peek();
            (value.model.clone(), value.model_local)
        };
        let allow_inline = !agent_settings.enabled && !state.peek().live_active;
        let task = services::runtime::runtime().spawn(services::generation::metrics::measure(
            services::agent_modes::run_reply(first_config, messages, request_token, tx, context, allow_inline),
        ));
        let (mut text_open, mut events_open) = (true, true);
        let period = std::time::Duration::from_secs(1);
        let mut checkpoint = tokio::time::interval_at(
            tokio::time::Instant::now() + period, period,
        );
        checkpoint.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut last_saved = Vec::new();
        while text_open || events_open {
            tokio::select! {
                _ = checkpoint.tick() => {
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
                            if agent_settings.enabled {state.write().streaming.push_str(&delta);}
                        },
                        None => text_open = false,
                    }
                }
                event = event_rx.recv(), if events_open => {
                    match event {
                        Some(services::agent::Event::Text(text)) => {
                            state.write().streaming.push_str(&text)
                        },
                        Some(services::agent::Event::ResetText) => state.write().streaming.clear(),
                         Some(services::agent::Event::NotesApplied { ids, .. }) => {
                             let mut value = state.write();
                             for id in ids {
                                 value.requests.statuses.insert(id, RequestStatus::Applying);
                             }
                         }
                         Some(services::agent::Event::ModelStarted { id }) => {
                             state.write().action_history.entry(request_id).or_default().push(Action {
                                 id, tool: task_history::MODEL_STEP.into(), state: "running".into(),
                                 output: serde_json::json!({"result": ""}),
                                 ..Default::default()
                             });
                         }
                         Some(services::agent::Event::ModelSummary { id, text }) => {
                             if let Some(action) = state.write().action_history.entry(request_id)
                                 .or_default().iter_mut().find(|action| action.id == id)
                                 && let serde_json::Value::String(summary) = &mut action.output["result"]
                             {
                                 summary.push_str(&text);
                             }
                         }
                         Some(services::agent::Event::ModelFinished { id, state: phase, seconds }) => {
                             if let Some(action) = state.write().action_history.entry(request_id)
                                 .or_default().iter_mut().find(|action| action.id == id) {
                                 action.state = phase.into();
                                 action.seconds = seconds;
                             }
                         }
                        Some(services::agent::Event::Deliberation {id,title,text,state:phase}) => {
                            let mut value = state.write();
                            if phase == "running" {
                                value.agent_progress = title.clone();
                            }
                            let actions = value.action_history.entry(request_id).or_default();
                            let action = services::task_history::Action {
                                id,tool:"thinking".into(), arguments:serde_json::json!({"title":title}),
                                output:serde_json::json!({"result":text}),state:phase,..Default::default()
                            };
                            if let Some(previous)=actions.iter_mut().find(|a|a.id==id){*previous=action;}else{actions.push(action);}
                        }
                        Some(services::agent::Event::Progress(progress)) => {
                            state.write().agent_progress = progress;
                        }
                        Some(services::agent::Event::Approval(approval)) => {
                            let mut value = state.write();
                             if let Some(action) = value.action_history.entry(request_id).or_default().iter_mut().rev()
                                 .find(|a| a.state == "running" && a.tool != "thinking" && a.tool != task_history::MODEL_STEP && a.tool != task_history::TEAM_SUMMARY) {
                                action.state = "approval".into();
                            }
                            value.approval = Some(approval);
                        }
                        Some(services::agent::Event::ToolResult { .. }) => {}
                        Some(services::agent::Event::ToolStarted { id, tool, arguments }) => {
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
                         Some(services::agent::Event::ToolFinished { id, output, seconds, interrupted }) => {
                            if let Some(action) = state.write().action_history.entry(request_id)
                                .or_default().iter_mut().find(|action| action.id == id)
                            {
                                 action.state = if interrupted { "interrupted" } else if output["ok"] == true { "completed" } else { "failed" }.into();
                                action.output = output;
                                action.seconds = seconds;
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
        let (outcome, metrics, mut totals) = match task.await {
            Ok(measured) => measured,
            Err(error) => (Err(error.into()), None, Default::default()),
        };
        let services::api_chat::ChatReply { text: answer, image } = outcome?;
        if token.is_cancelled() {
            return Ok(None);
        }
        let repair_reply = state.peek().messages.iter().find(|item| item.id == request_id).filter(|item| {
            item.reply_to_id().is_some() && services::code_blocks::repair_index(&item.content).is_some()
        }).map(|item| item.id);
        let requests = state.peek().active_requests(request_id);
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
            value.append_visible(message);
            set_request_statuses(&mut value, &requests, RequestStatus::Completed, Some(reply_id));
            value.streaming.clear();
        } else {
            let reply_id = publish_reply(state, &store, id, &answer, started, repair_reply, |db, reply_id| {
                RequestStatus::Completed.save_all(db, &requests, Some(reply_id))
            })?;
            set_request_statuses(&mut state.write(), &requests, RequestStatus::Completed, Some(reply_id));
        }
        reply_saved = true;
        {
            let mut value = state.write();
            value.agent_control = None;
            value.restore_queue();
        }
        if requests.len() == 1 && state.peek().message_queue.is_empty() && !state.peek().live_active {
            let progress = "Проверяю, нужна ли дополнительная реплика…";
            trace_follow_up(
                &mut state,
                request_id,
                progress,
                "running",
            );
            state.write().agent_progress = progress.into();
            let follow_token = token.child_token();
            state.write().follow_up = Some(follow_token.clone());
            let mut follow_totals =
                services::generation::metrics::Totals::default();
            let follow_up = send_follow_ups(
                state,
                &store,
                id,
                request_id,
                config,
                &follow_token,
                &mut follow_totals,
            )
            .await;
            state.write().follow_up = None;
            if follow_totals.present {
                totals._merge(follow_totals);
            }
            match follow_up {
                Ok(sent) => {
                    let text = if token.is_cancelled() {
                        "Проверка остановлена".into()
                    } else if !state.peek().message_queue.is_empty() {
                        "Проверка завершена: поступило новое сообщение".into()
                    } else if sent == 0 {
                        "Дополнительные ответы не требуются"
                            .into()
                    } else {
                        format!("Дополнительных ответов: {sent}")
                    };
                    trace_follow_up(
                        &mut state,
                        request_id,
                        &text,
                        if token.is_cancelled() {
                            "interrupted"
                        } else {
                            "completed"
                        },
                    );
                }
                Err(error) => {
                    trace_follow_up(
                        &mut state,
                        request_id,
                        &format!("{error:#}"),
                        if token.is_cancelled() {
                            "interrupted"
                        } else {
                            "failed"
                        },
                    );
                    tracing::warn!(
                        "Не удалось продолжить серию реплик: {error:#}"
                );
                }
            }
        }
        if let Some(metrics) = metrics {
            let mut value = state.write();
            value.last_generation = Some(ChatGeneration {
                chat: id,
                model: model.clone(),
                local,
                elapsed: started.elapsed(),
                metrics,
                totals,
            });
            if totals.present {
                value
                    .session_usage
                    .entry(id)
                    .or_default()
                    .add(&model, totals);
            }
        }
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
                    value.active_requests(request_id),
                    value.streaming.clone(),
                )
            };
            let reply_id = if partial.trim().is_empty() {
                store.with(|db| {
                    status.save_all(db, &requests, None)
                })?;
                None
            } else {
                Some(publish_reply(
                    state,
                    &store,
                    id,
                    &partial,
                    started,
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
            set_request_statuses(
                &mut state.write(),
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
    let journal = services::runtime::blocking(move || {
        task_history::save(&store, request_id, &actions)
    })
    .await;
    {
        let mut value = state.write();
        value.cancelled = None;
        value.agent_control = None;
        value.agent_progress.clear();
        value.approval = None;
        value.streaming.clear();
        value.active_request = None;
        value.restore_queue();
    }
    saved?;
    journal?;
    if cancelled { Ok(None) } else { result }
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
fn publish_reply(
    mut state: Signal<AppState>,
    store: &Store,
    chat: i64,
    answer: &str,
    started: std::time::Instant,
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
            Some(started.elapsed().as_secs_f64()),
            false,
            |id| on_saved(db, id),
        )
    })?;
    let mut value = state.write();
    let id = message.id;
    value.append_visible(message);
    value.streaming.clear();
    Ok(id)
}

fn set_request_statuses(
    value: &mut AppState,
    ids: &[i64],
    status: RequestStatus,
    reply: Option<i64>,
) {
    for &id in ids {
        value.requests.statuses.insert(id, status);
        if let Some(reply) = reply {
            value.requests.replies.insert(id, reply);
        }
    }
    value.history_revision += 1;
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

/// Карточка подготовки дополнительной реплики остаётся в журнале текущего запроса.
const FOLLOW_UP_ACTION: usize = usize::MAX - 1;
/// Итоговая карточка этапов ответа: краткая сводка, как в ChatGPT.
const REPLY_ACTIVITY_ACTION: usize = usize::MAX - 2;

fn trace_follow_up(
    state: &mut Signal<AppState>,
    request_id: i64,
    text: &str,
    phase: &str,
) {
    let action = services::task_history::Action {
        id: FOLLOW_UP_ACTION,
        tool: "reply_follow_up".into(),
        arguments: serde_json::json!({
            "title": "Дополнительный ответ",
        }),
        output: serde_json::json!({"result": text}),
        state: phase.into(),
        ..Default::default()
    };
    let mut value = state.write();
    let actions =
        value.action_history.entry(request_id).or_default();
    if let Some(previous) = actions
        .iter_mut()
        .find(|action| action.id == FOLLOW_UP_ACTION)
    {
        *previous = action;
    } else {
        actions.push(action);
    }
}

/// Не публикует дополнительную реплику, подготовленную до нового сообщения пользователя.
async fn send_follow_ups(
    state: Signal<AppState>,
    store: &Store,
    chat: i64,
    request_id: i64,
    config: services::generation::Configuration,
    token: &CancellationToken,
    totals: &mut services::generation::metrics::Totals,
) -> Result<usize> {
    use services::reply_series::{self, MAX_REPLIES};
    let mut sent = 0usize;
    for _ in 1..MAX_REPLIES {
        let started = std::time::Instant::now();
        if token.is_cancelled()
            || !state.peek().message_queue.is_empty()
        {
            break;
        }
        let (revision, history) = {
            let value = state.peek();
            (
                value.history_revision,
                reply_series::model_history(
                    &value.messages,
                    &value.requests.replies,
                ),
            )
        };
        let mut messages = reply_series::prompt(
            &history,
            request_id,
            &[],
            None,
        );
        let code_store = store.clone();
        let (history, code_context) =
            services::runtime::blocking(move || {
                let context =
                    services::code_blocks::model_context(
                        &code_store,
                        chat,
                        &history,
                    )?;
                Ok((history, context))
            })
            .await?;
        services::code_blocks::attach_model_context(
            &mut messages,
            &code_context,
        );
        let (tx, _) =
            tokio::sync::mpsc::unbounded_channel();
        let config = config.clone();
        let request_token = token.clone();
        let (output, _, call_totals) =
            services::runtime::background(async move {
                services::generation::metrics::measure(
                    services::generation::reply(
                        config,
                        messages,
                        request_token,
                        tx,
                    ),
                )
                .await
            })
            .await;
        if call_totals.present {
            totals._merge(call_totals);
        }
        if token.is_cancelled()
            || state.peek().history_revision != revision
        {
            break;
        }
        let output = output?;
        let Some(answer) =
            reply_series::decide(&output, None, &[])?
        else {
            break;
        };
        if history.iter().any(|message| {
            message.role == "ai"
                && message.content.trim() == answer.text
        }) {
            break;
        }
        publish_reply(
            state,
            store,
            chat,
            &answer.text,
            started,
            None,
            |_, _| Ok(()),
        )?;
        sent += 1;
    }
    Ok(sent)
}
