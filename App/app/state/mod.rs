// Файл: App/app/state/mod.rs
// Описание: Состояние окна и обработчики; сервисы не зависят от Dioxus.
mod chat_ops;
mod generation_runner;
mod session;
mod types;

#[cfg(test)]
mod tests;

pub use crate::services::ui_session::Screen;
pub(crate) use chat_ops::edit_chat;
pub use chat_ops::{
    branch_chat, delete_chat, export_chat, import_chat,
    new_chat, new_project_chat, switch_chat,
};
pub(crate) use generation_runner::{
    TimerTarget, continue_request, retry, send_pending,
    send_timed,
};
pub use generation_runner::{
    answer_action, answer_question, cancel, send, send_live,
};
pub(crate) use session::{
    ChatChange, WorkspaceWrite, refresh_active_model,
    use_migrated_model_discovery,
};
pub use session::{
    discard_pending, dismiss, initialize, navigate,
    persist_draft, refresh, report,
    select_settings_section, store,
};
pub use types::{
    AppState, ChatGeneration, ChatRunState,
    ScheduledPrompt, SessionUsage, TeamMemberState,
    TeamState,
};
