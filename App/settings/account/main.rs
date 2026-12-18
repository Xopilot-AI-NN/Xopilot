use crate::app::i18n::tr;
// Описание: Профиль и вход собраны в одну страницу, по прежней архитектуре account/.
use crate::{
    app::{
        shared::icons,
        state::{self, AppState},
    },
    services::{self, profiles::Usage},
};
use dioxus::prelude::*;
/// Выбирает форму подписи для счётчиков локальной статистики.
fn count_label(count: u64, labels: [&str; 3]) -> &str {
    match (count % 100, count % 10) {
        (11..=14, _) => labels[2],
        (_, 1) => labels[0],
        (_, 2..=4) => labels[1],
        _ => labels[2],
    }
}

/// Объединяет автоматически созданный профиль, редактирование и серверный вход.
#[component]
pub fn build_account_page() -> Element {
    let state = use_context::<Signal<AppState>>();
    let mut name =
        use_signal(|| "Пользователь".to_string());
    let mut avatar = use_signal(String::new);
    let mut draft = use_signal(String::new);
    let mut editing = use_signal(|| false);
    let mut name_error = use_signal(String::new);
    let mut usage = use_signal(Usage::default);
    let mut subscription =
        use_signal(|| "Неизвестно".to_string());
    let mut revision = use_signal(|| 0u64);
    let _load = use_resource(move || {
        let _revision = *revision.read();
        async move {
            let result = async {
                let store = state::store(state)?;
                let root = services::paths::app_data_dir()?;
                let (profile, stats, plan) =
                    services::runtime::blocking(
                        move || {
                            Ok((
                                services::profile::read(
                                    &store,
                                )?,
                                services::profiles::usage(
                                    &store, &root,
                                )?,
                                services::cloud_account::subscription_text(
                                    services::cloud_account::state(&store)?.as_ref(),
                                ).to_owned(),
                            ))
                        },
                    )
                    .await?;
                name.set(
                    profile["name"]
                        .as_str()
                        .unwrap_or("Пользователь")
                        .into(),
                );
                avatar.set(
                    profile["avatar"]
                        .as_str()
                        .unwrap_or_default()
                        .into(),
                );
                usage.set(stats);
                subscription.set(plan);
                Ok(())
            }
            .await;
            state::report(state, result);
        }
    });
    // Записываем ник сразу при потере фокуса, до закрытия страницы профиля.
    let mut save_name = move || {
        if !*editing.peek() {
            return;
        }
        let requested = draft.peek().trim().to_owned();
        if requested != *name.peek() {
            let result =
                state::store(state).and_then(|store| {
                    services::profile::rename(
                        &store, &requested,
                    )
                });
            if let Err(error) = result {
                name_error.set(error.to_string());
                return;
            }
            name.set(requested);
        }
        editing.set(false);
        name_error.set(String::new());
    };
    let stats = usage.read();
    let chats = stats.chats;
    let messages = stats.messages;
    let mib =
        format!("{:.1}", stats.bytes as f64 / 1048576.0)
            .replace('.', ",");
    let chat_label =
        count_label(chats as u64, ["чат", "чата", "чатов"]);
    let message_label = count_label(
        messages.unsigned_abs(),
        ["сообщение", "сообщения", "сообщений"],
    );
    rsx! {
        div {
            class: "account-page",
            section {
                class: "profile-local",
                "aria-labelledby": "profile-local-title",
                div {
                    class: "profile-identity",
                    super::avatar::build_avatar {
                        value: avatar.read().clone(),
                        onchange: move |value| avatar.set(value),
                    }
                    div {
                        class: "profile-identity-copy",
                        h2 {
                            id: "profile-local-title",
                            class: "profile-section-label",
                            {tr("Локальный профиль")}
                        }

                        if *editing.read() {
                            input {
                                class: "profile-name-input",
                                "aria-label": tr("Имя пользователя"),
                                "aria-invalid": (!name_error.read().is_empty()).to_string(),
                                "aria-describedby": if name_error.read().is_empty() { None } else { Some("profile-name-error") },
                                value: "{draft}",
                                maxlength: 50,
                                onmounted: move |event| async move {
                                    let _ = event.data().set_focus(true).await;
                                },
                                oninput: move |event| {
                                    draft.set(event.value());
                                    name_error.set(String::new());
                                },
                                onblur: move |_| save_name(),
                                onkeydown: move |event| {
                                    match event.key() {
                                        Key::Enter => {
                                            event.prevent_default();
                                            event.stop_propagation();
                                            save_name();
                                        }
                                        Key::Escape => {
                                            event.stop_propagation();
                                            editing.set(false);
                                            name_error.set(String::new());
                                        }
                                        _ => {}
                                    }
                                },
                            }
                            if !name_error.read().is_empty() {
                                p {
                                    id: "profile-name-error",
                                    class: "danger profile-name-note",
                                    role: "alert",
                                    "{name_error}"
                                }
                            }
                        } else {
                            button {
                                class: "profile-name",
                                title: tr("Изменить имя"),
                                onclick: move |_| {
                                    draft.set(name.peek().clone());
                                    editing.set(true);
                                },

                                span { "{name}" }

                                icons::build_icon {
                                    name: "edit",
                                }
                            }
                        }

                        span {
                            class: "profile-device-badge",
                            {tr("На этом устройстве")}
                        }
                    }
                }
            }
            super::cloud::build_cloud_card {
                onchange: move |_| revision += 1,
            }
            super::details::build_profile_details {
                subscription: subscription.read().clone(),
            }
            section {
                class: "profile-usage",
                "aria-labelledby": "profile-usage-title",
                h2 {
                    id: "profile-usage-title",
                    class: "profile-section-label",
                    {tr("Локальная статистика")}
                }
                div {
                    class: "profile-statistics",
                    div {
                        class: "profile-stat",
                        strong { "{chats}" }
                        span { "{chat_label}" }
                    }
                    div {
                        class: "profile-stat",
                        strong { "{messages}" }
                        span { "{message_label}" }
                    }
                    div {
                        class: "profile-stat",
                        strong { "{mib} МиБ" }
                        span { {tr("данных")} }
                    }
                }
            }

        }
    }
}
