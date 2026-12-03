// Возраст необязателен и хранится только в локальном профиле.
use crate::app::{
    shared::icons,
    state::{self, AppState},
};
use dioxus::prelude::*;

const AGE_KEY: &str = "profile_age_v1";

fn parse_age(value: &str) -> anyhow::Result<Option<u8>> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let age = value
        .parse::<u8>()
        .ok()
        .filter(|age| *age <= 130)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "Укажите целый возраст от 0 до 130 лет"
            )
        })?;
    Ok(Some(age))
}

#[component]
pub fn build_profile_details(
    subscription: String,
) -> Element {
    let state = use_context::<Signal<AppState>>();
    let mut age = use_signal(|| {
        state::store(state)
            .ok()
            .and_then(|store| {
                store.read::<Option<u8>>(AGE_KEY).ok()
            })
            .flatten()
            .filter(|age| *age <= 130)
    });
    let mut draft = use_signal(String::new);
    let mut editing = use_signal(|| false);
    let mut error = use_signal(String::new);
    // Сохраняем при выходе из поля. Escape закрывает ввод без записи,
    // поэтому запоздалый blur после удаления поля пропускаем.
    let mut save_age = move || {
        if !*editing.peek() {
            return;
        }
        let result = parse_age(draft.peek().as_str())
            .and_then(|next| {
                if *age.peek() != next {
                    state::store(state)?
                        .write(AGE_KEY, &next)?;
                }
                Ok(next)
            });
        match result {
            Ok(next) => {
                age.set(next);
                editing.set(false);
                error.set(String::new());
            }
            Err(err) => error.set(err.to_string()),
        }
    };
    rsx! {
        section {
            class: "profile-details",
            "aria-labelledby": "profile-details-title",
            h2 {
                class: "profile-section-label",
                id: "profile-details-title",
                "О пользователе"
            }
            dl {
                class: "profile-details-values",
                div {
                    class: "profile-age-row",
                    dt {
                        if *editing.read() {
                            label { r#for: "profile-age-input", "Возраст" }
                        } else {
                            "Возраст"
                        }
                    }
                    dd {
                        if *editing.read() {
                            input {
                                id: "profile-age-input",
                                class: "profile-age-input",
                                inputmode: "numeric",
                                maxlength: 3,
                                placeholder: "Не указан",
                                value: "{draft}",
                                "aria-invalid": (!error.read().is_empty()).to_string(),
                                "aria-describedby": if error.read().is_empty() { None } else { Some("profile-age-error") },
                                onmounted: move |event| async move {
                                    let _ = event.data().set_focus(true).await;
                                },
                                oninput: move |event| {
                                    draft.set(event.value());
                                    error.set(String::new());
                                },
                                onblur: move |_| save_age(),
                                onkeydown: move |event| {
                                    match event.key() {
                                        Key::Enter => {
                                            event.prevent_default();
                                            event.stop_propagation();
                                            save_age();
                                        }
                                        Key::Escape => {
                                            event.stop_propagation();
                                            editing.set(false);
                                            error.set(String::new());
                                        }
                                        _ => {}
                                    }
                                },
                            }
                            if !error.read().is_empty() {
                                p {
                                    id: "profile-age-error",
                                    class: "danger profile-age-note",
                                    role: "alert",
                                    "{error}"
                                }
                            }
                        } else {
                            button {
                                class: "profile-detail-action profile-age-value",
                                r#type: "button",
                                "aria-label": "Изменить возраст",
                                onclick: move |_| {
                                    draft.set((*age.peek()).map(|age| age.to_string()).unwrap_or_default());
                                    editing.set(true);
                                },
                                if let Some(value) = *age.read() {
                                    "{value}"
                                } else {
                                    "Не указан"
                                }
                                icons::build_icon {
                                    name: "edit",
                                }
                            }
                        }
                    }
                }
                div {
                    dt { "Подписка Xopilot" }
                    dd { "{subscription}" }
                }
            }

        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse_age;

    #[test]
    fn age_is_optional_and_validated() {
        assert_eq!(parse_age(" ").unwrap(), None);
        assert_eq!(parse_age(" 42 ").unwrap(), Some(42));
        for value in ["-1", "131", "20.5", "текст"] {
            assert!(parse_age(value).is_err());
        }
    }
}
