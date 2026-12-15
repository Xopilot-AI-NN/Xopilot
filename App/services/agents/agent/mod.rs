// Описание: Отменяемый цикл локальных инструментов с явными подтверждениями и паузой.
mod control;
mod events;
mod executor;
#[cfg(target_os = "linux")]
mod managed_tools;
mod runner;
#[cfg(test)]
mod tests;
mod tools;

pub use control::{Control, ControlLifetime};
pub use events::{
    Approval, ContextData, Event, TeamMember, TeamSignal,
};
pub(crate) use runner::chat_reply;
pub use runner::{chat, run};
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
    pub automatic: bool,
    pub max_steps: usize,
    pub depth: crate::services::agent_modes::Depth,
    /// Ручное число проверок; без явного выбора решает координатор агента.
    #[serde(rename = "thinking")]
    pub verification:
        Option<crate::services::agent_modes::Depth>,
    pub reasoning_effort: Option<
        crate::services::api_chat::reasoning::Effort,
    >,
    #[serde(skip)]
    pub read_only: bool,
    #[serde(skip)]
    pub verify_canvas_count: bool,
}
impl Default for Settings {
    /// Задаёт исходное состояние без запущенных действий.
    fn default() -> Self {
        Self {
            enabled: false,
            automatic: false,
            max_steps: 12,
            depth: Default::default(),
            verification: None,
            reasoning_effort: None,
            read_only: false,
            verify_canvas_count: false,
        }
    }
}
/// Восстанавливает разрешения агента для выбранного чата.
pub fn settings(
    store: &Store,
    chat: i64,
) -> Result<Settings> {
    let advanced: Settings =
        store.read(&format!("agent_preferences:{chat}"))?;
    store.with(|db| {
        Ok(Settings {
            enabled: db
                .get_setting("agent_enabled")?
                .as_deref()
                == Some("true"),
            automatic: db
                .get_setting(&format!(
                    "chat_approval:{chat}"
                ))?
                .as_deref()
                == Some("automatic"),
            ..advanced
        })
    })
}
/// Сохраняет явный режим подтверждений, не включая автоматические действия молча.
pub fn save_settings(
    store: &Store,
    chat: i64,
    settings: &Settings,
) -> Result<()> {
    store.write(
        &format!("agent_preferences:{chat}"),
        settings,
    )?;
    store.with(|db| {
        db.set_setting(
            "agent_enabled",
            if settings.enabled { "true" } else { "false" },
        )?;
        db.set_setting(
            &format!("chat_approval:{chat}"),
            if settings.automatic {
                "automatic"
            } else {
                "manual"
            },
        )?;
        Ok(())
    })
}
