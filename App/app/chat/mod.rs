// Сохраняем прежний путь app/chat/chat по просьбе о структуре проекта.
#[allow(clippy::module_inception)]
pub mod chat;
pub mod chats;
pub mod composer;
pub(super) mod edit_chat;
pub mod messages;
pub(crate) mod timer;
