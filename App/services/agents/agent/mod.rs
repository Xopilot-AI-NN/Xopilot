// Описание: Отменяемый цикл локальных инструментов с явными подтверждениями и паузой.
mod control;
mod events;
mod executor;
#[cfg(target_os = "linux")]
mod managed_tools;
pub mod permissions;
mod runner;
#[cfg(test)]
mod tests;
mod tools;

pub use control::{Control, ControlLifetime};
pub use events::{
    Approval, ContextData, Event, Question, TeamMember,
    TeamSignal,
};
pub use permissions::{
    ApprovalMode, OperationKind, PermissionDecision,
    RiskLevel,
};
pub use runner::{chat, run};
pub(crate) use runner::{
    chat_reply, requested_gesture, run_reply,
};
pub use tools::{
    Call, Reply, parse, read_only_tool, tool_title,
};

use crate::services::db::Store;
use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub approval_mode: ApprovalMode,
    /// Устаревшее поле для обратной совместимости при чтении старых настроек.
    #[serde(default, skip_serializing)]
    pub automatic: bool,
    pub max_steps: usize,
    pub depth: crate::services::agent_modes::Depth,
    /// Устаревшее поле ручных проверок; при загрузке сбрасывается в None (автовыбор координатора).
    #[serde(
        rename = "thinking",
        default,
        skip_serializing
    )]
    pub verification:
        Option<crate::services::agent_modes::Depth>,
    pub reasoning_effort: Option<
        crate::services::api_chat::reasoning::Effort,
    >,
    #[serde(skip)]
    pub read_only: bool,
    #[serde(skip)]
    pub verify_canvas_count: bool,
    #[serde(skip)]
    pub live_avatar: bool,
}

impl Default for Settings {
    /// Задаёт исходное состояние: обычный чат, ручной режим разрешений.
    fn default() -> Self {
        Self {
            enabled: false,
            approval_mode: ApprovalMode::Manual,
            automatic: false,
            max_steps: 12,
            depth: Default::default(),
            verification: None,
            reasoning_effort: None,
            read_only: false,
            verify_canvas_count: false,
            live_avatar: false,
        }
    }
}

impl Settings {
    pub fn effective_approval_mode(&self) -> ApprovalMode {
        self.approval_mode
    }
}

/// Восстанавливает разрешения агента для выбранного чата с безопасной миграцией.
pub fn settings(
    store: &Store,
    chat: i64,
) -> Result<Settings> {
    let mut advanced: Settings =
        store.read(&format!("agent_preferences:{chat}"))?;
    let legacy_automatic = advanced.automatic;
    // Ручной выбор проверочных проходов удалён: старые значения не должны влиять на выполнение.
    advanced.verification = None;
    advanced.automatic = false;

    store.with(|db| {
        let raw_approval = db.get_setting(&format!(
            "chat_approval:{chat}"
        ))?;
        let approval_mode = if advanced.approval_mode
            != ApprovalMode::Manual
        {
            match raw_approval.as_deref() {
                Some("manual") => ApprovalMode::Manual,
                Some("safe") | Some("automatic") => {
                    ApprovalMode::Safe
                }
                Some("autonomous") => {
                    ApprovalMode::Autonomous
                }
                None => advanced.approval_mode,
                Some(_) => ApprovalMode::Manual,
            }
        } else {
            ApprovalMode::from_setting(
                raw_approval.as_deref(),
                legacy_automatic,
            )
        };
        Ok(Settings {
            enabled: db
                .get_setting("agent_enabled")?
                .as_deref()
                == Some("true"),
            approval_mode,
            automatic: false,
            verification: None,
            ..advanced
        })
    })
}

/// Сохраняет явный режим работы и разрешений без повышения привилегий.
pub fn save_settings(
    store: &Store,
    chat: i64,
    settings: &Settings,
) -> Result<()> {
    let mut clean = settings.clone();
    clean.verification = None;
    clean.automatic = false;
    store.write(
        &format!("agent_preferences:{chat}"),
        &clean,
    )?;
    store.with(|db| {
        db.set_setting(
            "agent_enabled",
            if clean.enabled { "true" } else { "false" },
        )?;
        db.set_setting(
            &format!("chat_approval:{chat}"),
            clean.approval_mode.as_setting(),
        )?;
        Ok(())
    })
}
