use crate::{
    app::state::{self, AppState},
    services::{api_chat::generated_images, runtime},
};
use dioxus::prelude::*;

#[component]
pub(crate) fn GeneratedImage(path: String) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut source = use_signal(|| None::<(String, bool)>);
    let loading = use_signal(|| false);
    let mut saving = use_signal(|| false);
    let preview_path = path.clone();
    let open_path = path.clone();
    let preview = move |_: MouseEvent| {
        if source.peek().is_some() {
            source.set(None);
        } else {
            load(
                preview_path.clone(),
                true,
                state,
                source,
                loading,
            );
        }
    };
    rsx! {
        div { class: "generated-image", style: "min-width: 0; max-width: 100%;",
            div { class: "row",
                button { class: "attachment", disabled: *loading.read(), onclick: preview,
                    if source.read().is_some() { "Скрыть изображение" } else { "Предпросмотр PNG" }
                }
                if let Some((_, true)) = source.read().as_ref() {
                    button { class: "attachment", disabled: *loading.read(),
                        onclick: move |_| load(open_path.clone(), false, state, source, loading),
                        "Открыть в полном размере"
                    }
                }
                button { class: "attachment", disabled: *saving.read(),
                    onclick: move |_| {
                        if *saving.peek() { return; }
                        saving.set(true);
                        let path = path.clone();
                        spawn(async move {
                            let result = runtime::blocking(move || generated_images::download(&path)).await;
                            saving.set(false);
                            match result {
                                Ok(path) => state.write().notice = Some(format!("Изображение сохранено: {}", path.display())),
                                Err(error) => state::report(state, Err(error)),
                            }
                        });
                    },
                    "Скачать PNG"
                }
            }
            if let Some((url, thumbnail)) = source.read().as_ref() {
                div { style: "max-width: 100%; max-height: 65vh; overflow: auto; margin-top: .5rem;",
                    img {
                        src: "{url}", alt: "Сгенерированное изображение",
                        style: if *thumbnail { "display:block; max-width:100%; height:auto;" } else { "display:block; max-width:none; height:auto;" },
                    }
                }
            }
        }
    }
}

fn load(
    path: String,
    thumbnail: bool,
    state: Signal<AppState>,
    mut source: Signal<Option<(String, bool)>>,
    mut loading: Signal<bool>,
) {
    if *loading.peek() {
        return;
    }
    loading.set(true);
    spawn(async move {
        let result = runtime::blocking(move || {
            generated_images::data_url(&path, thumbnail)
        })
        .await;
        loading.set(false);
        match result {
            Ok(url) => source.set(Some((url, thumbnail))),
            Err(error) => state::report(state, Err(error)),
        }
    });
}
