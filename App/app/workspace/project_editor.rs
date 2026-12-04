// Описание: Поиск, чтение, Git и сохранение с обнаружением внешних правок.
use crate::{
    app::state::{self, AppState},
    services::{
        self, project_inspection, project_tools,
        workspaces::Workspace,
    },
};
use dioxus::prelude::*;
use std::path::PathBuf;

/// Читает и сохраняет файл проекта с проверкой внешней правки.
#[component]
pub fn build_project_editor(
    workspace: Workspace,
    on_close: EventHandler<()>,
) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut path = use_signal(String::new);
    let mut content = use_signal(String::new);
    let mut original = use_signal(String::new);
    let mut opened_path = use_signal(String::new);
    let mut query = use_signal(String::new);
    let mut output = use_signal(String::new);
    let mut dirty = use_signal(|| false);
    let mut closing = use_signal(|| false);
    let mut opening = use_signal(|| false);
    let app = state.read();
    let changing_chat = app.changing_chat;
    let locked = app.workspace_locked() || *opening.read();
    drop(app);
    let mut set_dirty = move |value| {
        dirty.set(value);
        state.write().unsaved = value;
    };
    let root = PathBuf::from(&workspace.folder);
    rsx! {
        section {
            class: "section workspaces-panel workspaces-editor",
            div {
                class: "workspaces-editor-heading",
                h3 {
                    tabindex: -1,
                    onmounted: move |event| async move { let _ = event.data().set_focus(true).await; },
                    "Файлы · {workspace.name}"
                }
                button {
                    class: "button",
                    disabled: locked || *dirty.read(),
                    onclick: move |_| {
                        if !state.peek().workspace_locked() && !*opening.peek() && !*dirty.peek() {
                            on_close.call(());
                        }
                    },
                    "К обзору проекта"
                }
            }
            div {
                class: "row",
                button {
                    class: "button",
                    onclick: {
                        let root = root.clone();
                        move |_| {
                            let root = root.clone();
                            spawn(async move {
                                let result = async {
                                    output
                                        .set(
                                            services::runtime::blocking(move || Ok(
                                                    project_inspection::list_files(&root)?.join("\n"),
                                                ))
                                                .await?,
                                        );
                                    Ok(())
                                }
                                    .await;
                                state::report(state, result);
                            });
                        }
                    },
                    "Список файлов"
                }
                button {
                    class: "button",
                    onclick: {
                        let root = root.clone();
                        move |_| {
                            let root = root.clone();
                            spawn(async move {
                                let result = async {
                                    output
                                        .set(
                                            services::runtime::background(async move {
                                                    project_inspection::git(&root, false).await
                                                })
                                                .await?,
                                        );
                                    Ok(())
                                }
                                    .await;
                                state::report(state, result);
                            });
                        }
                    },
                    "Git status"
                }
                button {
                    class: "button",
                    onclick: {
                        let root = root.clone();
                        move |_| {
                            let root = root.clone();
                            spawn(async move {
                                let result = async {
                                    output
                                        .set(
                                            services::runtime::background(async move {
                                                    project_inspection::git(&root, true).await
                                                })
                                                .await?,
                                        );
                                    Ok(())
                                }
                                    .await;
                                state::report(state, result);
                            });
                        }
                    },
                    "Git diff --stat"
                }
            }
            label {
                class: "field",
                "Поиск по коду"
                input {
                    value: "{query}",
                    oninput: move |e| query.set(e.value()),
                }
            }
            button {
                class: "button",
                onclick: {
                    let root = root.clone();
                    move |_| {
                        let root = root.clone();
                        spawn(async move {
                            let result = async {
                                let q = query.read().clone();
                                output
                                    .set(
                                        services::runtime::blocking(move || Ok(
                                                project_inspection::search(&root, &q)?
                                                    .iter()
                                                    .map(|h| format!("{}:{}: {}", h.path, h.line, h.text))
                                                    .collect::<Vec<_>>()
                                                    .join("\n"),
                                            ))
                                            .await?,
                                    );
                                Ok(())
                            }
                                .await;
                            state::report(state, result);
                        });
                    }
                },
                "Найти"
            }
            if !output.read().is_empty() {
                pre {
                    class: "code",
                    "{output}"
                }
            }
            label {
                class: "field",
                "Относительный путь файла"
                input {
                    value: "{path}",
                    placeholder: "src/main.rs",
                    disabled: locked,
                    oninput: move |e| {
                        if !state.peek().workspace_locked() && !*opening.peek() {
                            path.set(e.value());
                        }
                    },
                }
            }
            button {
                class: "button",
                disabled: locked || *dirty.read(),
                onclick: {
                    let root = root.clone();
                    move |_| {
                        if state.peek().workspace_locked() || *opening.peek() || *dirty.peek() { return; }
                        let root = root.clone();
                        let relative = path.peek().clone();
                        opening.set(true);
                        spawn(async move {
                            let result = async {
                                let opened = relative.clone();
                                let text = services::runtime::blocking(move || project_inspection::read_text(
                                        &root,
                                        &relative,
                                    ))
                                    .await?;
                                if state.peek().workspace_locked() || *dirty.peek() {
                                    return Ok(());
                                }
                                original.set(project_tools::fingerprint(&text));
                                content.set(text);
                                opened_path.set(opened);
                                set_dirty(false);
                                Ok(())
                            }
                                .await;
                            opening.set(false);
                            state::report(state, result);
                        });
                    }
                },
                "Открыть файл"
            }
            if !opened_path.read().is_empty() {
                p {
                    class: "notice",
                    "Редактируется: {opened_path}"
                }
                textarea {
                    class: "editor",
                    "aria-label": "Редактор файла",
                    value: "{content}",
                    disabled: changing_chat || *opening.read() || *closing.read(),
                    oninput: move |e| {
                        if state.peek().changing_chat || *opening.peek() || *closing.peek() { return; }
                        content.set(e.value());
                        set_dirty(true);
                    },
                }
                div {
                    class: "row",
                    button {
                        class: "button primary",
                        disabled: locked || !*dirty.read() || *closing.read(),
                        onclick: {
                            let root = root.clone();
                            move |_| {
                                if *opening.peek() || !*dirty.peek() || *closing.peek() { return; }
                                let Some(write) = state::WorkspaceWrite::begin(state) else { return; };
                                let root = root.clone();
                                let relative = opened_path.peek().clone();
                                let text = content.peek().clone();
                                let expected = original.peek().clone();
                                spawn(async move {
                                    let _write = write;
                                    let result = async {
                                        let (fingerprint, saved) = services::runtime::blocking(move || {
                                            let fingerprint = project_tools::save_existing(&root, &relative, &text, &expected)?;
                                            Ok((fingerprint, text))
                                        }).await?;
                                        original.set(fingerprint);
                                        let still_dirty = *content.peek() != saved;
                                        set_dirty(still_dirty);
                                        Ok(())
                                    }
                                        .await;
                                    state::report(state, result);
                                });
                            }
                        },
                        "Сохранить файл"
                    }
                    if *dirty.read() {
                        span {
                            class: "notice",
                            "Есть несохранённые изменения"
                        }
                    }
                    button {
                        class: "button",
                        disabled: locked,
                        onclick: move |_| {
                            if state.peek().workspace_locked() || *opening.peek() { return; }
                            if *dirty.peek() {
                                closing.set(true);
                            } else {
                                opened_path.set(String::new());
                            }
                        },
                        "Закрыть редактор"
                    }
                }
                if *closing.read() {
                    div {
                        class: "row",
                        role: "alert",
                        span {
                            "Отбросить несохранённые изменения файла?"
                        }
                        button {
                            class: "button danger",
                            disabled: locked,
                            onclick: move |_| {
                                if state.peek().workspace_locked() || *opening.peek() || !*closing.peek() { return; }
                                content.set(String::new());
                                opened_path.set(String::new());
                                original.set(String::new());
                                set_dirty(false);
                                closing.set(false);
                            },
                            "Отбросить"
                        }
                        button {
                            class: "button",
                            onclick: move |_| closing.set(false),
                            "Продолжить редактирование"
                        }
                    }
                }
            }
        }
    }
}
