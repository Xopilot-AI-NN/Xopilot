// Поток ответа и текущий этап работы отображаются непосредственно в ленте.
use crate::app::{
    chat::messages::message::markdown_html,
    tasks::task_messages,
};
use dioxus::prelude::*;

#[component]
pub fn build_reply_activity(text: String) -> Element {
    rsx! {
        div {
            class: "reply-in-flight",
            task_messages::build_task_messages {
                waiting: text.is_empty(),
            }
            if !text.is_empty() {
                article {
                    class: "message assistant",
                    "aria-live": "polite",
                    div {
                        class: "message-bubble",
                        div {
                            class: "markdown",
                            dangerous_inner_html: markdown_html(&text),
                        }
                    }
                }
            }
        }
    }
}
