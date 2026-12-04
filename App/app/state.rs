// Файл: App/app/state.rs
// Описание: Состояние окна и обработчики; сервисы не зависят от Dioxus.
use crate::services::{
    self,
    chat_store::{Chat, Snapshot},
    db::Store,
    drafts::Draft,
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
    pub history_revision: u64,
    pub reply_jump: Option<i64>,
    pub changing_chat: bool,
    pub writing_workspace: bool,
    pub screen: Screen,
    pub sidebar: bool,
    pub theme: String,
    pub model: String,
    pub model_local: bool,
    pub agent: services::agent::Settings,
    pub agent_control: Option<services::agent::Control>,
    pub agent_progress: String,
    pub action_history: std::collections::HashMap<
        i64,
        Vec<services::task_history::Action>,
    >,
    pub task_completion: Option<(String, bool)>,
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
}

impl AppState {
    pub(crate) fn workspace_locked(&self) -> bool {
        self.changing_chat || self.writing_workspace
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
            Ok(db.append_chat_message(
                chat,
                "user",
                &draft.text,
                draft.reply_to,
                &draft.files,
                None,
                clear_draft,
            )?)
        })?;
        self.message_queue.push_back(message.id);
        self.append_visible(message);
        Ok(())
    }

    fn append_visible(&mut self, message: StoredMessage) {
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
        self.bookmarks = snapshot.bookmarks;
        self.draft = snapshot.draft;
        self.theme = snapshot.theme;
        self.workspace_name = snapshot.workspace_name;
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
    if state.read().busy
        || !state.read().message_queue.is_empty()
    {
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
    if state.read().busy
        || !state.read().message_queue.is_empty()
    {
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
    if state.read().busy
        || !state.read().message_queue.is_empty()
    {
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
        value.enqueue_message(&draft, true)?;
        value.draft = Draft::default();
    }
    send_pending(state).await.map(|_| ())
}

/// Live отправляет расшифровку, сохраняя набираемый вручную черновик.
pub async fn send_live(
    mut state: Signal<AppState>,
    text: String,
) -> Result<String> {
    anyhow::ensure!(
        !state.read().busy && !state.read().uploading,
        "Предыдущая задача ещё выполняется"
    );
    state.write().enqueue_message(
        &Draft {
            text,
            ..Default::default()
        },
        false,
    )?;
    Ok(send_pending(state).await?.unwrap_or_default())
}

/// Владелец очереди выбирается до первого await. Следующие отправки только добавляют ID.
async fn send_pending(
    mut state: Signal<AppState>,
) -> Result<Option<String>> {
    if state.read().busy
        || state.read().message_queue.is_empty()
    {
        return Ok(None);
    }
    state.write().busy = true;
    let mut first = None;
    loop {
        let next = state.write().message_queue.pop_front();
        let Some(request_id) = next else { break };
        let result = send_one(state, request_id).await;
        if first.is_none() {
            first = Some(result);
        } else {
            report(state, result.map(|_| ()));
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
    let token = CancellationToken::new();
    {
        let mut value = state.write();
        value.streaming.clear();
        value.cancelled = Some(token.clone());
        value.error = None;
        value.task_completion = None;
    }
    let started = std::time::Instant::now();
    let agent_settings = state.read().agent.clone();
    let control = services::agent::Control::default();
    state.write().agent_control = Some(control.clone());
    let result = async {
        let history = {
            let value = state.read();
            services::reply_series::history_for_request(&value.messages, request_id, &value.message_queue)?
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
            Ok(services::api_chat::build_messages(&history, &instructions))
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
        let task = services::runtime::runtime().spawn(async move {
            services::agent_modes::run(first_config, messages, request_token, tx, context).await
        });
        let (mut text_open, mut events_open) = (true, true);
        while text_open || events_open {
            tokio::select! {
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
                        Some(services::agent::Event::Text(text)) => state.write().streaming.push_str(&text),
                        Some(services::agent::Event::ResetText) => state.write().streaming.clear(),
                        Some(services::agent::Event::NotesApplied { .. }) => {}
                        Some(services::agent::Event::Deliberation {id,title,text,state:phase}) => {
                            let mut value = state.write();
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
                            if let Some(action) = value.action_history.entry(request_id).or_default().last_mut() {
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
                        Some(services::agent::Event::ToolFinished { id, output, seconds }) => {
                            if let Some(action) = state.write().action_history.entry(request_id)
                                .or_default().iter_mut().find(|action| action.id == id)
                            {
                                action.state = if output["ok"] == true { "completed" } else { "failed" }.into();
                                action.output = output;
                                action.seconds = seconds;
                            }
                        }
                        None => events_open = false,
                    }
                }
            }
        }
        let outcome=task.await.map_err(anyhow::Error::from).and_then(|result|result);
        {
            let mut value=state.write();
            for action in value.action_history.entry(request_id).or_default() {
                if matches!(action.state.as_str(),"running"|"approval") {
                    action.state=if token.is_cancelled(){"interrupted"}else{"failed"}.into();
                }
            }
        }
        let actions=state.peek().action_history.get(&request_id).cloned().unwrap_or_default();
        if !actions.is_empty(){
            let store=store.clone();
            services::runtime::blocking(move || services::task_history::save(&store,request_id,&actions)).await?;
        }
        let answer = outcome?;
        if token.is_cancelled() {
            return Ok(None);
        }
        publish_reply(state, &store, id, &answer, started)?;
        state.write().agent_control = None;
        if !state.peek().live_active
            && let Err(error) = send_follow_ups(state, &store, id, request_id, config, &token).await
        {
            tracing::warn!("Не удалось продолжить серию реплик: {error:#}");
        }
        Ok(Some(answer))
    }.await;
    {
        let mut value = state.write();
        value.cancelled = None;
        value.agent_control = None;
        value.agent_progress.clear();
        value.approval = None;
        value.streaming.clear();
        if agent_settings.enabled {
            let actions =
                value.action_history.get(&request_id);
            let tools_ok = actions.is_none_or(|actions| {
                actions
                    .iter()
                    .all(|a| a.state == "completed")
            });
            let count = actions.map_or(0, |actions| {
                actions
                    .iter()
                    .filter(|a| a.tool != "thinking")
                    .count()
            });
            value.task_completion = Some(
                if token.is_cancelled() {
                    ("Задача остановлена".into(), false)
                } else if result.is_ok() && tools_ok {
                    (
                        if count == 0 {
                            "Ответ готов".into()
                        } else {
                            format!(
                                "Работа агента завершена · {count} действий"
                            )
                        },
                        true,
                    )
                } else {
                    (
                        "Есть невыполненные действия"
                            .into(),
                        false,
                    )
                },
            );
        }
    }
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
fn publish_reply(
    mut state: Signal<AppState>,
    store: &Store,
    chat: i64,
    answer: &str,
    started: std::time::Instant,
) -> Result<()> {
    anyhow::ensure!(
        !answer.trim().is_empty(),
        "Модель вернула пустой ответ"
    );
    let message = store.with(|db| {
        Ok(db.append_chat_message(
            chat,
            "ai",
            answer,
            None,
            &[],
            Some(started.elapsed().as_secs_f64()),
            false,
        )?)
    })?;
    let mut value = state.write();
    value.append_visible(message);
    value.streaming.clear();
    Ok(())
}

/// Черновик второй и третьей реплики не стримится в историю. Если во время генерации
/// пришла новая реплика, передаю модели свежую ленту и прошу сверить черновик.
async fn send_follow_ups(
    mut state: Signal<AppState>,
    store: &Store,
    chat: i64,
    request_id: i64,
    config: services::generation::Configuration,
    token: &CancellationToken,
) -> Result<()> {
    use services::reply_series::{
        self, MAX_PENDING, MAX_REPLIES, MAX_REVISIONS,
    };
    for _ in 1..MAX_REPLIES {
        let started = std::time::Instant::now();
        let mut draft = None;
        let mut published = false;
        for _ in 0..MAX_REVISIONS {
            if token.is_cancelled() {
                return Ok(());
            }
            let (revision, history, pending) = {
                let value = state.read();
                (
                    value.history_revision,
                    value.messages.clone(),
                    value
                        .message_queue
                        .iter()
                        .copied()
                        .collect::<Vec<_>>(),
                )
            };
            // При большой очереди обрабатываем запросы по порядку, без короткого обзора всех тем.
            if pending.len() > MAX_PENDING {
                return Ok(());
            }
            let allowed = history
                .iter()
                .filter(|message| {
                    pending.contains(&message.id)
                        && reply_series::can_cover(message)
                })
                .map(|message| message.id)
                .collect::<Vec<_>>();
            let messages = reply_series::prompt(
                &history,
                request_id,
                &pending,
                draft.as_ref(),
            );
            let (tx, _) =
                tokio::sync::mpsc::unbounded_channel();
            let config = config.clone();
            let request_token = token.clone();
            let output =
                services::runtime::background(async move {
                    services::generation::reply(
                        config,
                        messages,
                        request_token,
                        tx,
                    )
                    .await
                })
                .await?;
            draft = reply_series::decide(
                &output, draft, &allowed,
            )?;
            if token.is_cancelled() {
                return Ok(());
            }
            // От проверки до записи нет await: обработчик отправки не может вмешаться
            // между публикацией ответа и снятием отвеченных уточнений с очереди.
            if state.peek().history_revision != revision {
                continue;
            }
            let Some(answer) = draft else { return Ok(()) };
            if history.iter().any(|message| {
                message.role == "ai"
                    && message.content.trim() == answer.text
            }) {
                return Ok(());
            }
            publish_reply(
                state,
                store,
                chat,
                &answer.text,
                started,
            )?;
            state
                .write()
                .message_queue
                .retain(|id| !answer.covered.contains(id));
            published = true;
            break;
        }
        if !published {
            break;
        }
    }
    Ok(())
}
