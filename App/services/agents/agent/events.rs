// Описание: События выполнения, запросы подтверждения и контекст запуска агента.
use super::Settings;
use super::control::Control;
use crate::services::{
    db::Store, generation, workspaces::Workspace,
};
use anyhow::Result;
use serde_json::Value;
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct Approval {
    pub title: String,
    pub details: String,
    pub comparison: Option<Arc<(String, String)>>,
    pub response: Arc<Mutex<Option<oneshot::Sender<bool>>>>,
}
impl Approval {
    /// Однократно передаёт решение пользователя ожидающему инструменту.
    pub fn answer(&self, accepted: bool) {
        if let Ok(mut response) = self.response.lock()
            && let Some(response) = response.take()
        {
            let _ = response.send(accepted);
        }
    }
}

/// Интерактивный вопрос ИИ пользователю с вариантами и обязательным полем «Другое».
#[derive(Clone)]
pub struct Question {
    pub question: String,
    pub options: Vec<String>,
    pub response:
        Arc<Mutex<Option<oneshot::Sender<Option<String>>>>>,
}
impl Question {
    /// Однократно передаёт выбранный вариант или произвольный текст пользователя.
    pub fn answer(&self, text: Option<String>) {
        if let Ok(mut response) = self.response.lock()
            && let Some(response) = response.take()
        {
            let _ = response.send(text);
        }
    }
}
/// Вариант «Другое» интерфейс добавляет сам, дубликат от модели не нужен.
pub(super) fn is_other_option(option: &str) -> bool {
    matches!(
        option.to_lowercase().as_str(),
        "другое" | "other"
    )
}

pub enum Event {
    CanvasDraft(String),
    LiveGesture(&'static str),
    Deliberation {
        id: usize,
        title: String,
        text: String,
        state: String,
    },
    /// Живое состояние команды адаптивного агента для одной карточки в переписке.
    Team(TeamSignal),
    NotesApplied {
        messages: Vec<advanced_xopilot::db::StoredMessage>,
        notes: Vec<String>,
        ids: Vec<i64>,
    },
    ModelStarted {
        id: usize,
    },
    ModelSummary {
        id: usize,
        text: String,
    },
    ModelFinished {
        id: usize,
        state: &'static str,
        seconds: f64,
    },
    AssistantNote {
        id: usize,
        text: String,
    },
    ResetText,
    Text(String),
    Progress(String),
    Approval(Approval),
    Question(Question),
    ToolResult {
        tool: String,
        output: String,
    },
    ToolStarted {
        id: usize,
        tool: String,
        arguments: Value,
    },
    ToolFinished {
        id: usize,
        output: Value,
        seconds: f64,
        interrupted: bool,
    },
}

/// Участник команды из плана координатора.
#[derive(Clone, Debug)]
pub struct TeamMember {
    pub role: String,
    pub task: String,
}

/// Сигнал живого состояния команды для интерфейса.
#[derive(Clone, Debug)]
pub enum TeamSignal {
    /// Координатор собрал команду: список специалистов.
    Plan { specialists: Vec<TeamMember> },
    /// Статус отдельного специалиста.
    Member {
        index: usize,
        state: String,
        detail: String,
    },
    /// Команда завершила работу.
    Done { summary: String },
}
#[derive(Clone)]
pub struct ContextData {
    pub store: Store,
    pub chat: i64,
    pub workspace: Workspace,
    pub settings: Settings,
    pub control: Control,
    pub events: mpsc::UnboundedSender<Event>,
}
impl ContextData {
    pub(in crate::services) fn metrics(
        &self,
    ) -> Option<&generation::metrics::Accumulator> {
        self.control.metrics.as_ref()
    }

    pub(in crate::services) async fn model_step<T>(
        &self,
        token: &CancellationToken,
        request: impl std::future::Future<Output = Result<T>>,
    ) -> Result<T> {
        let id = 4_000_000
            + self.control.model_step_ids.fetch_add(
                1,
                std::sync::atomic::Ordering::Relaxed,
            );
        let events = self.events.clone();
        let started = std::time::Instant::now();
        let _ = events.send(Event::ModelStarted { id });
        let result = generation::ReasoningSummary::scope(
            self.settings.reasoning_effort,
            move |text| {
                let _ = events.send(Event::ModelSummary {
                    id,
                    text: text.into(),
                });
            },
            crate::services::api_chat::REQUEST_STORE
                .scope(self.store.clone(), request),
        )
        .await;
        let state = if token.is_cancelled() {
            "interrupted"
        } else if result.is_err() {
            "failed"
        } else {
            "completed"
        };
        let _ = self.events.send(Event::ModelFinished {
            id,
            state,
            seconds: started.elapsed().as_secs_f64(),
        });
        result
    }
}

#[cfg(test)]
mod tests {
    use super::is_other_option;

    #[test]
    fn other_option_is_recognised_in_any_case() {
        for option in ["Другое", "другое", "Other"]
        {
            assert!(is_other_option(option), "{option}");
        }
        assert!(!is_other_option("Другой файл"));
    }
}
