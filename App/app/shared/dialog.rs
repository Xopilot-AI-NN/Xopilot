// Описание: Настройки и инструменты открываются поверх чата, с возвратом и защитой несохранённых форм.
use crate::app::i18n::tr;
use crate::app::{
    shared::icons,
    state::{self, AppState},
};
use dioxus::prelude::*;

/// Собирает общее окно с заголовком, возвратом и прокруткой содержимого.
#[component]
pub fn build_dialog(
    title: String,
    #[props(default = "general".into())] variant: String,
    #[props(default)] settings: bool,
    #[props(default)] narrow: bool,
    #[props(default)] dockable: bool,
    #[props(default = true)] immediate: bool,
    #[props(default)] back: Option<
        EventHandler<MouseEvent>,
    >,
    children: Element,
) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let docked = dockable && state.read().panel_docked;
    let covered = docked
        && !matches!(
            state.read().screen,
            state::Screen::Workspaces
                | state::Screen::Canvas
        );
    let heading =
        if docked { "dock-title" } else { "dialog-title" };
    let dock_label = if docked {
        tr("Открепить в отдельное окно")
    } else {
        tr("Закрепить справа от чата")
    };
    use_effect(use_reactive((&title,), move |_| {
        document::eval(include_str!("dialog_scroll.js"));
        document::eval(include_str!("dialog_focus.js"));
    }));
    use_drop(move || {
        document::eval(
            "document.getElementById('chat-prompt')?.focus({preventScroll:true});",
        );
    });
    rsx! {
        div {
            class: "modal-backdrop",
            inert: covered.then_some(""),
            "data-docked": docked.then_some("true"),
            onclick: move |_| {
                if !docked {
                    state::dismiss(state);
                }
            },
            section {
                class: format!(
                    "dialog dialog-{variant} {}",
                    if settings { "settings-dialog" } else if narrow { "narrow-dialog" } else { "" },
                ),
                role: if docked { "complementary" } else { "dialog" },
                "aria-modal": (!docked).to_string(),
                "aria-labelledby": heading,
                tabindex: -1,
                onclick: move |event| event.stop_propagation(),
                onkeydown: move |event| {
                    if !docked && event.key() == Key::Escape {
                        event.stop_propagation();
                        state::dismiss(state);
                    }
                },
                header {
                    class: "dialog-header",
                    div {
                        class: "dialog-title-row",
                        if let Some(back) = back {
                            button {
                                class: "plain-icon",
                                title: tr("Назад к настройкам"),
                                onclick: move |event| back.call(event),
                                icons::build_icon {
                                    name: "arrow_back",
                                }
                            }
                        }
                        div {
                            class: "dialog-heading",
                            if settings {
                                span {
                                    class: "dialog-eyebrow",
                                    "Xopilot"
                                }
                            }
                            h1 {
                                id: heading,
                                {tr(&title)}
                            }
                        }
                        if dockable && state.read().live_active {
                            button {
                                class: "dialog-live-pill",
                                title: tr("Перейти к активному звонку Live"),
                                "aria-label": tr("Перейти к активному звонку Live"),
                                onclick: move |_| {
                                    document::eval("document.getElementById('chat-live-panel')?.scrollIntoView({behavior:'smooth',block:'nearest'});document.querySelector('.live-toggle')?.focus({preventScroll:true});");
                                },
                                icons::build_icon { name: "graphic_eq" }
                                span { "Live" }
                            }
                        }
                        if dockable {
                            button {
                                class: "plain-icon dialog-dock",
                                "data-docked": docked.then_some("true"),
                                "aria-pressed": docked.to_string(),
                                title: dock_label,
                                "aria-label": dock_label,
                                onclick: move |_| {
                                    let next = !state.peek().panel_docked;
                                    state.write().panel_docked = next;
                                },
                                if docked {
                                    svg {
                                        view_box: "0 0 24 24",
                                        width: "18",
                                        height: "18",
                                        fill: "none",
                                        stroke: "currentColor",
                                        "stroke-width": "1.9",
                                        "stroke-linecap": "round",
                                        "stroke-linejoin": "round",
                                        "aria-hidden": "true",
                                        rect { x: "3", y: "5", width: "18", height: "14", rx: "2.5" }
                                        rect { x: "7", y: "8.5", width: "10", height: "7", rx: "1" }
                                    }
                                } else {
                                    svg {
                                        view_box: "0 0 24 24",
                                        width: "18",
                                        height: "18",
                                        fill: "none",
                                        stroke: "currentColor",
                                        "stroke-width": "1.9",
                                        "stroke-linecap": "round",
                                        "stroke-linejoin": "round",
                                        "aria-hidden": "true",
                                        rect { x: "3", y: "4", width: "18", height: "16", rx: "2.5" }
                                        line { x1: "14", y1: "4", x2: "14", y2: "20" }
                                        rect { x: "14", y: "4", width: "7", height: "16", rx: "1.5", fill: "currentColor", "fill-opacity": "0.28" }
                                    }
                                }
                            }
                        }
                        button {
                            class: "plain-icon dialog-close",
                            title: tr("Закрыть окно"),
                            "aria-label": tr("Закрыть окно"),
                            onclick: move |_| state::dismiss(state),
                            icons::build_icon {
                                name: "close",
                            }
                        }
                    }
                    if settings {
                        p {
                            class: "dialog-status",
                            if immediate {
                                {tr("Изменения применяются сразу")}
                            } else {
                                {tr("Сохраните изменения перед закрытием")}
                            }
                        }
                    }
                }
                div {
                    key: "{title}",
                    class: "dialog-body",
                    "data-scroll-page": title.clone(),
                    {children}
                }
            }
        }
    }
}
