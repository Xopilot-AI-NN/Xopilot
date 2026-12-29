// Файл: App/services/chat/api_chat/mod.rs
// Описание: Потоковый совместимый API; поддерживает также локальный llama-server/Ollama.
#[path = "../generated_images.rs"]
pub(crate) mod generated_images;
#[path = "../image_generation.rs"]
pub(crate) mod image_generation;
#[allow(dead_code)]
#[path = "../music_generation.rs"]
pub(crate) mod music_generation;
#[path = "../reasoning.rs"]
pub mod reasoning;

mod client;
pub mod codex_auth;
mod config;
mod messages;
pub(crate) mod onefast;
mod registry;
mod responses;

#[cfg(test)]
#[path = "../inline_png_tests.rs"]
mod inline_png_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
use crate::services::{db::Store, generation::metrics};
#[cfg(test)]
use anyhow::Result;
#[cfg(test)]
use base64::{Engine, prelude::BASE64_STANDARD};
use client::is_google_ai_studio;
pub use client::{check_connection, generate_reply};
pub(crate) use client::{
    generate_chat_reply, generate_follow_ups,
};
#[cfg(test)]
use client::{
    read_chat_response, retry_delay, send_request,
    supports_usage_option,
};
pub(crate) use config::require_chat;
pub use config::{ApiConfig, endpoint, private_http_hint};
pub(crate) use messages::{ChatReply, reasoning_control};
pub use messages::{EventDecoder, build_messages};
#[cfg(test)]
use messages::{
    GeminiThoughts, InlineImage, MAX_INLINE_PNG_BYTES,
    Usage, configure_chat_reasoning, decode_line,
    reject_chat_images, report_reasoning_summary,
    request_gemini_summaries,
};
pub(crate) use registry::{
    CatalogModel, ConnectResult, KeyRotationMode,
    ProviderSummary, add_provider_key, catalog_models,
    connect_provider, disconnect_provider,
    discover_migrated_catalogs, providers,
    refresh_provider, remove_provider_key,
    saved_configuration, select_provider_key,
    selected_context_cache, set_model_hidden,
    set_provider_key_mode,
};
pub use registry::{
    KEY, SavedApiModel, configuration, is_api_selected,
    remove_saved_model, save_configuration, saved_models,
    select_saved_model, selected_configuration,
    trust_and_select_saved_model, update_saved_model,
};
#[cfg(test)]
use registry::{PROVIDER_KEY, SAVED_MODELS_KEY};
#[cfg(test)]
use serde_json::{Value, json};
#[cfg(test)]
use tokio_util::sync::CancellationToken;

tokio::task_local! {
    pub(crate) static REQUEST_STORE: crate::services::db::Store;
}
