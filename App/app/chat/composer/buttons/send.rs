use crate::app::{
    menu::buttons::brand,
    state::{self, AppState},
};
use dioxus::prelude::*;

/// Отправка остаётся доступной рядом с остановкой текущей серии.
#[component]
pub fn build_send_button() -> Element {
    let state = use_context::<Signal<AppState>>();
    let value = state.read();
    let busy = value.busy;
    let has_draft = !value.draft.text.trim().is_empty()
        || !value.draft.files.is_empty();
    let preparing = value.changing_chat || value.uploading;
    rsx! {
        if busy {
            brand::build_brand_button {
                icon: "stop",
                label: "Остановить ответ",
                role: "danger",
                onclick: move |_| state::cancel(state),
            }
        }
        if has_draft {
            brand::build_brand_button {
                icon: "send_rounded",
                label: "Отправить сообщение",
                role: "create",
                disabled: preparing,
                onclick: move |_| {
                    spawn(async move {
                        let result = state::send(state).await;
                        state::report(state, result);
                    });
                },
            }
        }
    }
}
