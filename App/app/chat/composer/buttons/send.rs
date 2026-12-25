use crate::app::i18n::tr;
use crate::app::{
    menu::buttons::brand,
    state::{self, AppState},
};
use dioxus::prelude::*;

/// Отправка остаётся доступной рядом с остановкой текущей серии.
#[component]
pub fn build_send_button(has_draft: bool) -> Element {
    let state = use_context::<Signal<AppState>>();
    let value = state.read();
    let busy = value.busy;
    let preparing = value.changing_chat
        || value.uploading
        || (value.live_active
            && value.active_request.is_none());
    rsx! {
        if has_draft {
            brand::build_brand_button {
                icon: "send_rounded",
                label: tr("Отправить сообщение"),
                role: "create",
                disabled: preparing,
                onclick: move |_| {
                    dioxus::core::spawn_forever(async move {
                        let result = state::send(state).await;
                        state::report(state, result);
                    });
                },
            }
        }
        if busy {
            brand::build_brand_button {
                icon: "stop",
                label: tr("Остановить ответ"),
                role: "danger",
                onclick: move |_| state::cancel(state),
            }
        }
    }
}
