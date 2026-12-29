// Описание: Действия связаны с конкретным запросом; журнал не исчезает при смене чата.
use super::db::Store;
use advanced_xopilot::db::{Database, StoredMessage};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
#[derive(
    Clone, Default, Debug, Serialize, Deserialize, PartialEq,
)]
#[serde(default)]
pub struct Action {
    pub id: usize,
    pub tool: String,
    pub arguments: Value,
    pub state: String,
    pub output: Value,
    pub seconds: f64,
}
pub(crate) const TEAM_SUMMARY: &str = "adaptive_team_v1";
pub(crate) const REPLY_ACTIVITY: &str = "reply_activity_v1";
pub(crate) const MODEL_STEP: &str = "model_step_v1";
pub(crate) const WORK_STEP: &str = "work_step_v1";
pub(crate) const ASSISTANT_NOTE: &str = "assistant_note_v1";

impl Action {
    pub(crate) fn is_service_step(&self) -> bool {
        matches!(
            self.tool.as_str(),
            MODEL_STEP | WORK_STEP | "thinking"
        )
    }

    pub(crate) fn is_work_log_entry(&self) -> bool {
        // Старые версии сохраняли сырое reasoning и статусы ChatGPT Dot.
        !matches!(
            self.tool.as_str(),
            "model_reasoning" | "reply_follow_up"
        )
    }

    pub(crate) fn status_label(&self) -> &'static str {
        match self.state.as_str() {
            "running" => "Выполняется",
            "approval" => "Нужно разрешение",
            "completed" => "Готово",
            "interrupted" => "Прервано",
            _ => "Не выполнено",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestStatus {
    Queued,
    Running,
    Applying,
    Completed,
    Interrupted,
    Failed,
}

#[derive(Clone, Default)]
pub struct Requests {
    pub statuses: HashMap<i64, RequestStatus>,
    pub replies: HashMap<i64, i64>,
}

impl RequestStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "В очереди",
            Self::Running => "Готовится ответ",
            Self::Applying => "Уточнение принято",
            Self::Completed => "Обработано",
            Self::Interrupted => "Ответ прерван",
            Self::Failed => "Ошибка ответа",
        }
    }

    fn key(id: i64) -> String {
        format!("chat_request_v1:{id}")
    }

    pub(crate) fn load(
        db: &Database,
        messages: &[StoredMessage],
    ) -> Result<Requests> {
        let mut requests = Requests::default();
        for message in messages
            .iter()
            .filter(|message| message.role == "user")
        {
            let Some(saved) =
                db.get_setting(&Self::key(message.id))?
            else {
                continue;
            };
            let (phase, reply) = saved
                .split_once(':')
                .unwrap_or((&saved, ""));
            let status = match phase {
                "queued" => Self::Queued,
                "running" | "applying" | "interrupted" => {
                    Self::Interrupted
                }
                "completed" => Self::Completed,
                "failed" => Self::Failed,
                _ => continue,
            };
            requests.statuses.insert(message.id, status);
            if let Ok(reply) = reply.parse() {
                requests.replies.insert(message.id, reply);
            }
        }
        Ok(requests)
    }

    pub(crate) fn save(
        self,
        db: &Database,
        id: i64,
    ) -> Result<()> {
        self.save_with_reply(db, id, None)
    }

    pub(crate) fn save_with_reply(
        self,
        db: &Database,
        id: i64,
        reply: Option<i64>,
    ) -> Result<()> {
        let status = match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Applying => "applying",
            Self::Completed => "completed",
            Self::Interrupted => "interrupted",
            Self::Failed => "failed",
        };
        let value = reply.map_or_else(
            || status.to_owned(),
            |reply| format!("{status}:{reply}"),
        );
        Ok(db.set_setting(&Self::key(id), &value)?)
    }

    pub(crate) fn save_all(
        self,
        db: &Database,
        ids: &[i64],
        reply: Option<i64>,
    ) -> Result<()> {
        for &id in ids {
            self.save_with_reply(db, id, reply)?;
        }
        Ok(())
    }
}

/// Восстанавливает карточки только для сообщений открытого чата.
pub fn load(
    store: &Store,
    messages: &[StoredMessage],
) -> Result<HashMap<i64, Vec<Action>>> {
    let mut result = HashMap::new();
    for message in messages {
        if message.role == "user" {
            let mut actions: Vec<Action> = store.read(
                &format!("agent_actions_v1:{}", message.id),
            )?;
            actions.retain(Action::is_work_log_entry);
            for action in &mut actions {
                if matches!(
                    action.state.as_str(),
                    "running" | "approval"
                ) {
                    action.state = "interrupted".into();
                }
            }
            if !actions.is_empty() {
                result.insert(message.id, actions);
            }
        }
    }
    Ok(result)
}
/// Записывает завершённые и прерванные шаги в ту же SQLCipher, что и переписку.
pub fn save(
    store: &Store,
    message: i64,
    actions: &[Action],
) -> Result<()> {
    store.with(|db| save_in(db, message, actions))
}

pub(crate) fn save_in(
    db: &Database,
    message: i64,
    actions: &[Action],
) -> Result<()> {
    super::db::write_json(
        db,
        &format!("agent_actions_v1:{message}"),
        &actions,
    )
}
/// Даёт человеку название действия вместо имени внутренней функции.
pub fn title(tool: &str) -> &str {
    match tool {
        "Формат ответа" => {
            "Проверка формата вызова"
        }
        "list_project_files" => "Файлы проекта",
        "inspect_computer_folder" => {
            "Доступ к разрешённой папке"
        }
        "read_project_file" => "Чтение файла",
        "write_project_file" => "Изменение файла",
        "search_project" => "Поиск в проекте",
        "run_project_command" => "Запуск команды",
        "git_project" => "Изменения Git",
        "inspect_workspace" => "Список файлов проекта",
        "create_execution" => "Запрос запуска в песочнице",
        "get_execution_status" => "Статус запуска",
        "read_execution_output" => "Вывод запуска",
        "write_execution_input" => "Ввод в песочницу",
        "stop_execution" => "Запрос остановки",
        "list_executions" => "Запуски в песочнице",
        "collect_workspace_changes" => {
            "Предпросмотр предложенных изменений"
        }
        "list_canvases" => "Документы Canvas",
        "read_canvas" => "Чтение Canvas",
        "create_canvas" => "Создание Canvas",
        "update_canvas" => "Изменение Canvas",
        "search_memory" => "Поиск в памяти",
        "search_web_advanced" => "Расширенный веб-поиск",
        "phone_control" => "Управление телефоном",
        "open_app" => "Запуск приложения",
        "run_command" => "Выполнение команды",
        "save_memory" | "save_memory_batch" => {
            "Сохранение в память"
        }
        "delete_memory" => "Удаление из памяти",
        "onefast_mcp" => "OneFast MCP",
        "search_web" => "Поиск в интернете",
        "read_website" => "Чтение сайта",
        "search_chats" => "Поиск в истории",
        "run_code" => "Выполнение кода",
        "list_recent_chats" => "Последние чаты",
        "rename_chat" => "Переименование чата",
        "ask_user" => "Вопрос пользователю",
        "delegate_specialists" => "Команда специалистов",
        "tool" | "discover_tools" => "Доступные действия",
        MODEL_STEP => "Запрос к модели",
        _ => "Действие агента",
    }
}
