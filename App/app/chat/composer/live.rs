use crate::{
    app::{
        shared::icons,
        state::{self, AppState},
    },
    services,
};
use dioxus::prelude::*;
use tokio_util::sync::CancellationToken;

#[path = "live_panel.rs"]
mod panel;
pub(super) use panel::LiveButton;

/// Готовый ответ можно прослушать отдельно от Live и остановить повторным нажатием.
fn toggle_speech(
    state: Signal<AppState>,
    text: String,
    mut active: Signal<bool>,
    mut cancellation: Signal<Option<CancellationToken>>,
) {
    if let Some(token) = cancellation.read().as_ref() {
        token.cancel();
        return;
    }
    let token = services::speech::begin();
    cancellation.set(Some(token.clone()));
    active.set(true);
    spawn(async move {
        let result =
            services::speech::speak(text, token.clone())
                .await;
        active.set(false);
        cancellation.set(None);
        if !token.is_cancelled() {
            state::report(state, result);
        }
    });
}

/// Отдельный компонент владеет только своим воспроизведением, не чужой задачей чата.
#[component]
pub fn build_speech_button(text: String) -> Element {
    let state = use_context::<Signal<AppState>>();
    let active = use_signal(|| false);
    let cancellation =
        use_signal(|| None::<CancellationToken>);
    use_drop(move || {
        if let Some(token) = cancellation.read().as_ref() {
            token.cancel();
        }
    });
    let label = if *active.read() {
        "Остановить озвучивание"
    } else {
        "Озвучить ответ"
    };
    rsx! {
        button {
            class: "message-action",
            title: label,
            "aria-label": label,
            disabled: state.read().live_active,
            onclick: move |_| toggle_speech(state,text.clone(),active,cancellation),
            icons::build_icon {
                name: if *active.read(){"stop"}else{"volume_up"},
            }
        }
    }
}
