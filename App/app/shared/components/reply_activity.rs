// Поток ответа и текущий этап работы отображаются непосредственно в ленте.
use crate::app::{
    chat::messages::message::markdown_html, state::AppState,
};
use dioxus::prelude::*;

pub(in crate::app) fn ink_class(
    animate: bool,
    bytes: usize,
) -> &'static str {
    match (animate, bytes <= 4096) {
        (true, true) => "reply-ink-enter reply-ink-sweep",
        (true, false) => "reply-ink-enter",
        _ => "",
    }
}

#[component]
pub(in crate::app) fn ReplySparks() -> Element {
    rsx! {
        span {
            class: "reply-ink-sparks reply-ink-sparks-entry",
            "aria-hidden": "true",
            for index in 0..5 {
                span { key: "{index}", class: "reply-ink-spark" }
            }
        }
    }
}

#[component]
pub(in crate::app) fn ReplyTailEffects() -> Element {
    use_effect(|| {
        document::eval(include_str!("reply_tail.js"));
    });
    use_drop(|| {
        document::eval(
            "requestAnimationFrame(() => { const tail = window.xopilotReplyTail; if (tail && !tail.host.isConnected) tail.dispose(); });",
        );
    });
    rsx! { div { id: "chat-reply-effects", class: "reply-tail-effects", "aria-hidden": "true" } }
}

#[component]
pub fn build_reply_activity(
    text: String,
    #[props(!optional)] request: Option<(i64, i64)>,
) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let started = use_memo(move || {
        let value = state.read();
        if request == value.active.zip(value.active_request)
        {
            value.request_started
        } else {
            None
        }
    });
    let stream = request
        .map(|(chat, request)| format!("{chat}:{request}"))
        .unwrap_or_else(|| "live".into());
    rsx! {
        div {
            class: "reply-in-flight",
            if !text.trim().is_empty() {
                article {
                    class: "message assistant",
                    "aria-live": "polite",
                    div {
                        class: "message-bubble",
                        onmounted: move |_| {
                            let Some((chat, request)) = request else { return };
                            let current = state.peek();
                            let shown = current.active == Some(chat)
                                && current.active_request == Some(request)
                                && !current.streaming.trim().is_empty()
                                && current.shown_reply_request != Some(request);
                            drop(current);
                            if shown { state.write().shown_reply_request = Some(request); }
                        },
                        div {
                            class: "markdown",
                            "data-reply-tail": stream,
                            dangerous_inner_html: markdown_html(&text),
                        }

                    }
                }
            }
            if let Some(started) = started() {
                ReplyClock { started }
            }
        }
    }
}

#[component]
fn ReplyClock(started: std::time::Instant) -> Element {
    let mut tick = use_signal(std::time::Instant::now);
    use_future(move || async move {
        loop {
            tokio::time::sleep(
                std::time::Duration::from_millis(1000),
            )
            .await;
            tick.set(std::time::Instant::now());
        }
    });
    let seconds = tick
        .read()
        .saturating_duration_since(started)
        .as_secs_f64();
    rsx! { small { class: "message-duration", "Время ответа · {seconds:.0} с" } }
}
