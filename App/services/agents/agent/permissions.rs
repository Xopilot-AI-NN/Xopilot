// Описание: Единая политика разрешений для инструментов координатора, исполнителя и специалистов.
use super::events::ContextData;
use crate::services::platform_capabilities;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalMode {
    #[default]
    Manual,
    Safe,
    Autonomous,
}

impl ApprovalMode {
    pub const ALL: [Self; 3] =
        [Self::Manual, Self::Safe, Self::Autonomous];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Manual => "Ручной режим",
            Self::Safe => "Безопасный режим",
            Self::Autonomous => "Автономный режим",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::Manual => {
                "Подтверждение перед любыми действиями с проектом, сетью и системой."
            }
            Self::Safe => {
                "Свободное чтение и анализ; изменения, код и управление ПК — с подтверждением."
            }
            Self::Autonomous => {
                "Обратимые правки в рабочем пространстве без пауз; чувствительные операции — с подтверждением."
            }
        }
    }

    pub const fn as_setting(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Safe => "safe",
            Self::Autonomous => "autonomous",
        }
    }

    /// Безопасная миграция со старых настроек без незаметного повышения привилегий.
    pub fn from_setting(
        raw: Option<&str>,
        legacy_automatic: bool,
    ) -> Self {
        match raw {
            Some("autonomous") => Self::Autonomous,
            Some("safe") => Self::Safe,
            // Прежний automatic давал право только на обратимые правки Canvas,
            // поэтому при миграции не повышаем его до Autonomous.
            Some("automatic") => Self::Safe,
            Some("manual") => Self::Manual,
            _ if legacy_automatic => Self::Safe,
            _ => Self::Manual,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationKind {
    ReadLocal,
    ProjectRead,
    ExternalRead,
    ReversibleWrite,
    SensitivePrivacy,
    CodeExecution,
    ComputerControl,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RiskLevel {
    Low,
    Medium,
    High,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PermissionDecision {
    Allow,
    Confirm {
        title: &'static str,
        details: String,
    },
    Deny(String),
}

pub(crate) fn classify(
    tool: &str,
    arguments: &Value,
) -> Option<(OperationKind, RiskLevel)> {
    match tool {
        "list_canvases"
        | "read_canvas"
        | "search_memory"
        | "tool"
        | "discover_tools"
        | "rename_chat"
        | "inspect_workspace"
        | "get_execution_status"
        | "read_execution_output"
        | "list_executions"
        | "collect_workspace_changes"
        | "ask_user"
        | "delegate_specialists"
        | "run_code" => {
            Some((OperationKind::ReadLocal, RiskLevel::Low))
        }
        "search_chats" => {
            let include_other = arguments
                .get("include_other_chats")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if include_other {
                Some((
                    OperationKind::SensitivePrivacy,
                    RiskLevel::High,
                ))
            } else {
                Some((
                    OperationKind::ReadLocal,
                    RiskLevel::Low,
                ))
            }
        }
        "list_project_files" | "read_project_file"
        | "search_project" | "git_project" => Some((
            OperationKind::ProjectRead,
            RiskLevel::Low,
        )),
        "onefast_mcp"
        | "search_web"
        | "search_web_advanced"
        | "read_website" => Some((
            OperationKind::ExternalRead,
            RiskLevel::Medium,
        )),
        "create_canvas" | "update_canvas"
        | "write_project_file" => Some((
            OperationKind::ReversibleWrite,
            RiskLevel::Medium,
        )),
        "save_memory" | "save_memory_batch"
        | "delete_memory" | "list_recent_chats" => Some((
            OperationKind::SensitivePrivacy,
            RiskLevel::High,
        )),
        "create_execution"
        | "write_execution_input"
        | "stop_execution" => Some((
            OperationKind::CodeExecution,
            RiskLevel::High,
        )),
        "inspect_computer_folder"
        | "phone_control"
        | "open_app"
        | "run_command" => Some((
            OperationKind::ComputerControl,
            RiskLevel::High,
        )),
        _ => None,
    }
}

/// Единая точка принятия решений о разрешениях для координатора, исполнителя и специалистов.
pub(crate) fn evaluate(
    tool: &str,
    arguments: &Value,
    context: &ContextData,
) -> PermissionDecision {
    let Some((kind, _risk)) = classify(tool, arguments)
    else {
        return PermissionDecision::Deny(format!(
            "Неизвестный инструмент {tool}. Используйте tool (или discover_tools)"
        ));
    };

    let caps = platform_capabilities::capabilities();
    match kind {
        OperationKind::CodeExecution
            if !caps
                .local_code_execution
                .is_supported() =>
        {
            return PermissionDecision::Deny(
                caps.local_code_execution
                    .reason()
                    .unwrap_or("Выполнение кода недоступно на этой платформе.")
                    .to_owned(),
            );
        }
        OperationKind::ComputerControl
            if !(caps.computer_control.is_supported()
                || cfg!(target_os = "android")
                    && tool == "phone_control") =>
        {
            return PermissionDecision::Deny(
                caps.computer_control
                    .reason()
                    .unwrap_or("Управление компьютером недоступно на этой платформе.")
                    .to_owned(),
            );
        }
        OperationKind::ComputerControl
            if !super::super::pc_session::allowed(
                &context.store,
            )
            .unwrap_or(false) =>
        {
            return PermissionDecision::Deny(
                "Разрешите управление устройством в настройках конфиденциальности".into(),
            );
        }
        _ => {}
    }

    if matches!(
        kind,
        OperationKind::ComputerControl
            | OperationKind::SensitivePrivacy
    ) && tool != "save_memory"
        && tool != "save_memory_batch"
        && tool != "delete_memory"
        && !context.settings.enabled
    {
        return PermissionDecision::Deny(
            "Включите адаптивный агент".to_owned(),
        );
    }

    let mode = context.settings.effective_approval_mode();

    if matches!(kind, OperationKind::ExternalRead) {
        let Ok(settings) =
            crate::services::onefast_mcp::settings(
                &context.store,
            )
        else {
            return PermissionDecision::Deny(
                "Не удалось прочитать настройки сети"
                    .into(),
            );
        };
        if tool == "onefast_mcp"
            && !arguments["name"]
                .as_str()
                .and_then(|n| settings.tools.get(n))
                .is_some_and(|t| t.enabled)
        {
            return PermissionDecision::Deny("Инструмент OneFast MCP не подключён или отключён".into());
        }
        let mcp = tool == "onefast_mcp"
            || (settings.onefast
                && matches!(
                    tool,
                    "search_web" | "search_web_advanced"
                ));
        if ((tool != "onefast_mcp"
            || arguments["name"] == "web_search"
            || arguments["name"] == "web_reader")
            && settings.confirm_web)
            || (mcp && !settings.auto_mcp)
        {
            return PermissionDecision::Confirm {
                title: if mcp {
                    "Платный запрос OneFast MCP"
                } else {
                    "Запрос к внешним ресурсам"
                },
                details: format_details(
                    tool, arguments, context,
                ),
            };
        }
    }
    // Специалисты всегда работают в режиме чтения и не могут получать больше прав, чем координатор.
    if context.settings.read_only {
        return match kind {
            OperationKind::ReadLocal => {
                PermissionDecision::Allow
            }
            OperationKind::ProjectRead
            | OperationKind::ExternalRead => {
                if mode == ApprovalMode::Manual {
                    PermissionDecision::Confirm {
                        title: if matches!(
                            kind,
                            OperationKind::ProjectRead
                        ) {
                            "Чтение файлов проекта"
                        } else {
                            "Запрос к внешним ресурсам"
                        },
                        details: format_details(
                            tool, arguments, context,
                        ),
                    }
                } else {
                    PermissionDecision::Allow
                }
            }
            _ if tool == "search_chats" => PermissionDecision::Deny(
                "Исследователь может искать только в текущем чате"
                    .to_owned(),
            ),
            _ => PermissionDecision::Deny(
                "Исследователь не может изменять данные или выполнять привилегированные действия."
                    .to_owned(),
            ),
        };
    }

    if !context.settings.enabled
        && matches!(tool, "create_canvas" | "update_canvas")
    {
        return PermissionDecision::Allow;
    }

    match kind {
        OperationKind::ReadLocal => {
            PermissionDecision::Allow
        }
        OperationKind::ProjectRead => match mode {
            ApprovalMode::Manual => {
                PermissionDecision::Confirm {
                    title: "Чтение файлов проекта",
                    details: format_details(
                        tool, arguments, context,
                    ),
                }
            }
            ApprovalMode::Safe
            | ApprovalMode::Autonomous => {
                PermissionDecision::Allow
            }
        },
        OperationKind::ExternalRead => match mode {
            ApprovalMode::Manual => {
                PermissionDecision::Confirm {
                    title: "Запрос к внешним ресурсам",
                    details: format_details(
                        tool, arguments, context,
                    ),
                }
            }
            ApprovalMode::Safe
            | ApprovalMode::Autonomous => {
                PermissionDecision::Allow
            }
        },
        OperationKind::ReversibleWrite => match mode {
            ApprovalMode::Manual | ApprovalMode::Safe => {
                PermissionDecision::Confirm {
                    title: match tool {
                        "write_project_file" => {
                            "Запись файла"
                        }
                        "update_canvas" => {
                            "Изменение Canvas"
                        }
                        _ => "Создание Canvas",
                    },
                    details: format_details(
                        tool, arguments, context,
                    ),
                }
            }
            ApprovalMode::Autonomous => {
                PermissionDecision::Allow
            }
        },
        OperationKind::SensitivePrivacy => {
            PermissionDecision::Confirm {
                title: match tool {
                    "save_memory" | "save_memory_batch" => {
                        "Обновить память о вас"
                    }
                    "delete_memory" => {
                        "Удалить запись из памяти"
                    }
                    "list_recent_chats" => {
                        "Доступ к списку других чатов"
                    }
                    _ => "Поиск по другим чатам",
                },
                details: format_details(
                    tool, arguments, context,
                ),
            }
        }
        OperationKind::CodeExecution => {
            PermissionDecision::Confirm {
                title: "Запуск кода в песочнице",
                details: format_details(
                    tool, arguments, context,
                ),
            }
        }
        OperationKind::ComputerControl => match mode {
            ApprovalMode::Autonomous => {
                PermissionDecision::Allow
            }
            ApprovalMode::Safe
                if tool == "run_command"
                    && is_safe_read_command(
                        arguments["command"]
                            .as_str()
                            .unwrap_or(""),
                    ) =>
            {
                PermissionDecision::Allow
            }
            ApprovalMode::Manual | ApprovalMode::Safe => {
                PermissionDecision::Confirm {
                    title: match tool {
                        "open_app" => "Запуск приложения",
                        "run_command" => {
                            "Выполнение команды"
                        }
                        _ => "Управление устройством",
                    },
                    details: format_details(
                        tool, arguments, context,
                    ),
                }
            }
        },
    }
}

fn format_details(
    tool: &str,
    arguments: &Value,
    context: &ContextData,
) -> String {
    match tool {
        "write_project_file" => format!(
            "Проект: {}\nФайл: {}\n\n{}",
            context.workspace.folder,
            arguments["path"].as_str().unwrap_or(""),
            arguments["content"].as_str().unwrap_or("")
        ),
        "read_project_file" => format!(
            "Проект: {}\nФайл: {}",
            context.workspace.folder,
            arguments["path"].as_str().unwrap_or("")
        ),
        "search_project" => format!(
            "Проект: {}\nПоиск: {}",
            context.workspace.folder,
            arguments["query"].as_str().unwrap_or("")
        ),
        "list_project_files" | "git_project" => format!(
            "Проект: {}",
            context.workspace.folder
        ),
        "onefast_mcp" => format!("OneFast MCP\n{arguments}"),
        "search_web" => format!(
            "Поисковый запрос: {}",
            arguments["query"].as_str().unwrap_or("")
        ),
        "search_web_advanced" => format!(
            "Поисковый запрос: {}\nДомен: {}\nПериод: {}\nБудут открыты первые три источника.",
            arguments["query"].as_str().unwrap_or(""),
            arguments["site"].as_str().unwrap_or("любой"),
            arguments["period"].as_str().unwrap_or("любой"),
        ),
        "read_website" => format!(
            "URL: {}",
            arguments["url"].as_str().unwrap_or("")
        ),
        "phone_control" => format!(
            "{}{}",
            match arguments["action"].as_str() {
                Some("open_app") => "Открыть приложение",
                Some("play") => "Возобновить воспроизведение",
                Some("pause") => "Приостановить воспроизведение",
                Some("next") => "Перейти к следующей записи",
                Some("previous") => "Перейти к предыдущей записи",
                _ => "Выполнить команду телефона",
            },
            arguments["target"].as_str().map_or_else(String::new, |target| format!(" · {target}")),
        ),
        "create_canvas" => format!(
            "{}\n\n{}",
            arguments["title"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Новый Canvas"),
            arguments["content"].as_str().unwrap_or("")
        ),
        "update_canvas" => format!(
            "Canvas: {}\n\n{}",
            arguments["id"].as_str().unwrap_or(""),
            arguments["content"].as_str().unwrap_or("")
        ),
        "save_memory" => {
            let text = arguments["text"].as_str().unwrap_or("");
            match arguments["id"].as_str().filter(|id| !id.trim().is_empty()) {
                Some(id) => format!("Обновить запись {id}:\n{text}"),
                None => text.to_owned(),
            }
        }
        "save_memory_batch" => {
            serde_json::to_string_pretty(&arguments["items"])
                .unwrap_or_else(|_| "Некорректный список записей".to_owned())
        }
        "delete_memory" => {
            let id = arguments["id"].as_str().unwrap_or("");
            let preview = crate::services::user_memory::read(&context.store)
                .ok()
                .and_then(|memory| {
                    memory["items"]
                        .as_array()?
                        .iter()
                        .find(|item| item["id"] == id)
                        .and_then(|item| item["text"].as_str())
                        .map(ToOwned::to_owned)
                });
            match preview {
                Some(text) => format!("Удалить запись {id}:\n{text}"),
                None => format!("Удалить запись {id}"),
            }
        }
        "list_recent_chats" => {
            "Агент запрашивает названия и сводки других чатов. При использовании внешнего API эти данные могут быть переданы провайдеру.".to_owned()
        }
        "search_chats" => format!(
            "Чат: {}\nЗапрос: {}\nАгент запрашивает доступ к истории других чатов. При использовании внешнего API найденные фрагменты могут быть переданы провайдеру.",
            arguments["chat_id"].as_i64().map(|id|id.to_string()).unwrap_or_else(||"все".into()),
            arguments["query"].as_str().unwrap_or("")
        ),
        "open_app" => format!(
            "Приложение: {}",
            arguments["target"].as_str().unwrap_or("")
        ),
        "run_command" => format!(
            "Команда: {}{}",
            arguments["command"].as_str().unwrap_or(""),
            arguments["cwd"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map_or_else(String::new, |cwd| format!("\nПапка: {cwd}")),
        ),
        "inspect_computer_folder" => format!(
            "Команда: {}\nПапка: {}",
            arguments["command"].as_str().unwrap_or(""),
            arguments["path"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(if context.workspace.folder.is_empty() {
                    "текущая сессия ПК"
                } else {
                    context.workspace.folder.as_str()
                })
        ),
        _ => format!("{tool}: {arguments}"),
    }
}

fn is_safe_read_command(command: &str) -> bool {
    let cmd = command.trim();
    if cmd.is_empty()
        || cmd.contains([
            ';', '|', '&', '>', '<', '`', '\n', '\r',
        ])
        || cmd.contains("$(")
    {
        return false;
    }
    let mut parts = cmd.split_whitespace();
    let Some(program) = parts.next() else {
        return false;
    };
    let next = parts.next();
    matches!(
        program,
        "ls" | "pwd"
            | "whoami"
            | "uname"
            | "date"
            | "which"
            | "whereis"
            | "cat"
            | "head"
            | "tail"
            | "wc"
            | "du"
            | "df"
            | "echo"
            | "uptime"
            | "hostname"
            | "free"
            | "ps"
    ) || (program == "pacman"
        && matches!(
            next,
            Some(
                "-Q" | "-Qi"
                    | "-Qs"
                    | "-Si"
                    | "-Ss"
                    | "-Qe"
                    | "-Ql"
            )
        ))
        || (program == "git"
            && matches!(
                next,
                Some(
                    "status"
                        | "log"
                        | "diff"
                        | "branch"
                        | "show"
                )
            ))
}
