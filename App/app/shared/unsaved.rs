// Описание: Единая защита форм, которые сохраняются явной кнопкой.
use crate::app::state::AppState;
use dioxus::prelude::*;

/// Связывает изменённую форму с общей защитой переходов.
pub fn use_unsaved(dirty: Signal<bool>) {
    use_unsaved_when(move || *dirty.read());
}

pub fn use_unsaved_when(
    dirty: impl Fn() -> bool + 'static,
) {
    let mut state = use_context::<Signal<AppState>>();
    use_effect(move || state.write().unsaved = dirty());
    use_drop(move || {
        if let Ok(mut value) = state.try_write() {
            value.unsaved = false;
        }
    });
}
