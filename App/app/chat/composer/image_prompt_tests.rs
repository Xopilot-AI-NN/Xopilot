use super::*;
use crate::services::{
    api_chat::{self, ApiConfig},
    db::Store,
};
use advanced_xopilot::db::Database;

#[component]
fn Fixture(
    url: String,
    selected_model: String,
    local: bool,
    custom: bool,
) -> Element {
    let state: Signal<AppState> = use_context_provider(
        || {
            let store = Store::new(
                Database::open(":memory:", "test-key")
                    .unwrap(),
            );
            api_chat::save_configuration(
                &store,
                &ApiConfig {
                    url,
                    model: selected_model.clone(),
                    key: "test-key".into(),
                    http_private: false,
                },
            )
            .unwrap();
            if local {
                store
                    .with(|db| {
                        Ok(db.set_setting(
                            "chat_provider",
                            "local",
                        )?)
                    })
                    .unwrap();
            }
            if custom {
                compatible::activate(&store, compatible::CompatibleConfig {
                    url: "https://images.example.com/proxy/v1".into(),
                    model: "studio/image-v2".into(),
                    key: "never-render-this-secret".into(),
                }).unwrap();
            }
            Signal::new(AppState {
                store: Some(store),
                model: selected_model,
                model_local: local,
                active: Some(1),
                draft: Draft {
                    text: "Кот на Луне".into(),
                    ..Draft::default()
                },
                ..AppState::default()
            })
        },
    );
    let model = model(&state.read());
    rsx! { ImageControls { model } }
}

#[test]
fn image_control_only_renders_for_selected_supported_api_model()
 {
    for (url, selected_model, local, expected) in [
        (
            "https://api.openai.com/v1",
            "gpt-image-1",
            false,
            true,
        ),
        (
            "https://api.openai.com/v1",
            "gpt-4o",
            false,
            false,
        ),
        (
            "https://api.openai.com/v1",
            "unrecognized",
            false,
            false,
        ),
        (
            "https://another-provider.test/v1",
            "gpt-image-1",
            false,
            true,
        ),
        (
            "https://api.openai.com/v1",
            "gpt-image-1",
            true,
            false,
        ),
    ] {
        let mut dom = VirtualDom::new_with_props(
            Fixture,
            FixtureProps {
                url: url.into(),
                selected_model: selected_model.into(),
                local,
                custom: false,
            },
        );
        dom.rebuild_in_place();
        assert_eq!(
            dioxus_ssr::render(&dom)
                .contains("Создать изображение"),
            expected,
            "{url} {selected_model} local={local}"
        );
    }
}

#[test]
fn a_stale_compatible_button_cannot_send_to_another_host_or_to_openai()
 {
    let store = Store::new(
        Database::open(":memory:", "test-key").unwrap(),
    );
    let mut app = AppState {
        store: Some(store.clone()),
        model: "gpt-image-1".into(),
        ..AppState::default()
    };
    api_chat::save_configuration(
        &store,
        &ApiConfig {
            url: "https://first.example.com/v1".into(),
            model: "gpt-image-1".into(),
            key: "image-only".into(),
            http_private: false,
        },
    )
    .unwrap();
    let first = model(&app).unwrap();
    api_chat::save_configuration(
        &store,
        &ApiConfig {
            url: "https://second.example.com/v1".into(),
            model: "gpt-image-1".into(),
            key: "image-only".into(),
            http_private: false,
        },
    )
    .unwrap();
    assert!(route_for_target(&app, &first).is_err());
    let second = model(&app).unwrap();
    api_chat::save_configuration(
        &store,
        &ApiConfig {
            url: "https://api.openai.com/v1".into(),
            model: "gpt-image-1".into(),
            key: "official-key".into(),
            http_private: false,
        },
    )
    .unwrap();
    app.model = "gpt-image-1".into();
    assert!(matches!(
        selection(&app).unwrap(),
        Some((_, Route::OpenAi(_)))
    ));
    assert!(route_for_target(&app, &second).is_err());
}

#[component]
fn BackgroundImageFixture() -> Element {
    let store = Store::new(
        Database::open(":memory:", "test-key").unwrap(),
    );
    let (source, target) = store
        .with(|db| {
            Ok((
                db.create_chat("Изображение")?,
                db.create_chat("Текст")?,
            ))
        })
        .unwrap();
    let snapshot = |id| {
        store
            .with(|db| {
                crate::services::chat_store::load(
                    db,
                    Some(id),
                )
            })
            .unwrap()
    };
    let mut state = use_signal(|| AppState {
        store: Some(store.clone()),
        ..Default::default()
    });
    state.write().apply(snapshot(source));
    let token = CancellationToken::new();
    state.write().with_run_mut(source, |run| {
        *run.busy = true;
        *run.cancelled = Some(token.clone());
        *run.streaming = "Создаём изображение…".into();
    });
    let operation = InFlight {
        state,
        chat: source,
        store: store.clone(),
        token,
    };
    state.write().apply(snapshot(target));
    state.write().with_run_mut(target, |run| {
        *run.busy = true;
        *run.streaming = "Другой ответ".into();
    });
    let reply = store
        .with(|db| {
            Ok(db.append_chat_message(
                source,
                "ai",
                "Изображение готово",
                None,
                &[],
                None,
                true,
            )?)
        })
        .unwrap();
    {
        let mut app = state.write();
        app.append_visible_for(source, reply);
        app.note_background_reply(source);
    }
    drop(operation);
    {
        let app = state.peek();
        assert!(app.is_chat_busy(target));
        assert_eq!(app.streaming, "Другой ответ");
        assert!(app.messages.is_empty());
        assert!(!app.chat_runs.contains_key(&source));
        assert!(app.unread_chats.contains(&source));
    }
    state.write().apply(snapshot(source));
    assert!(!state.peek().unread_chats.contains(&source));
    assert_eq!(
        state.peek().messages[0].content,
        "Изображение готово"
    );
    rsx! {}
}

#[test]
fn image_completion_keeps_the_other_chat_running_and_marks_the_source_unread()
 {
    let mut dom = VirtualDom::new(BackgroundImageFixture);
    dom.rebuild_in_place();
}

#[test]
fn compatible_control_discloses_the_destination_and_model_but_not_its_key()
 {
    let mut dom = VirtualDom::new_with_props(
        Fixture,
        FixtureProps {
            url: "https://images.example.com/proxy/v1"
                .into(),
            selected_model: "flux-pro".into(),
            local: false,
            custom: false,
        },
    );
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    assert!(html.contains("Создать изображение"));
    assert!(html.contains("https://images.example.com/proxy/v1/images/generations"));
    assert!(html.contains("flux-pro"));
    assert!(!html.contains("test-key"));
}
