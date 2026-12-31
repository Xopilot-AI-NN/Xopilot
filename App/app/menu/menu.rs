// Файл: App/app/menu/menu.rs
// Описание: Rail 76px и выезжающая панель 280px с общей палитрой приложения.
use crate::app::i18n::tr;
use crate::{
    app::{
        menu::buttons::brand,
        shared::{icons, popover},
        state::{self, AppState, Screen},
    },
    services,
};
use dioxus::prelude::*;

const TOP: &[(&str, &str, &str, Screen)] = &[
    (
        "chat_bubble_outline",
        "Чаты",
        "navigate",
        Screen::Chats,
    ),
    (
        "library_books_outlined",
        "Материалы",
        "navigate",
        Screen::Materials,
    ),
    (
        "lock_outlined",
        "Защищённые чаты",
        "navigate",
        Screen::Private,
    ),
];

#[derive(Clone, PartialEq)]
struct ProfileSummary {
    name: String,
    avatar: String,
    plan: String,
}

impl Default for ProfileSummary {
    fn default() -> Self {
        Self {
            name: "Аккаунт".to_owned(),
            avatar: String::new(),
            plan: String::new(),
        }
    }
}

fn use_profile_summary(
    state: Signal<AppState>,
) -> ProfileSummary {
    let mut summary = use_signal(ProfileSummary::default);
    // The window is keyed by session. Reload on account changes, not on
    // drawer toggles or every edit to the chat draft.
    let refresh = use_memo(move || {
        let app = state.read();
        (app.ready, app.screen == Screen::Account)
    });
    let _load = use_resource(move || {
        let (ready, account) = refresh();
        async move {
            if !ready || account {
                return;
            }
            let Some(store) = state.peek().store.clone()
            else {
                return;
            };
            let loaded = services::runtime::blocking(move || {
                let profile = services::profile::read(&store)?;
                let name = profile["name"]
                    .as_str()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .unwrap_or("Аккаунт")
                    .to_owned();
                let avatar = profile["avatar"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let plan = services::cloud_account::subscription_text(
                    services::cloud_account::state(&store)?.as_ref(),
                )
                .to_owned();
                Ok::<_, anyhow::Error>(ProfileSummary { name, avatar, plan })
            })
            .await;
            if let Ok(value) = loaded {
                summary.set(value);
            }
        }
    });
    summary()
}

/// Строит основную панель навигации.
#[component]
pub fn build_menu() -> Element {
    let state = use_context::<Signal<AppState>>();
    let profile = use_profile_summary(state);
    let (open, changing_chat) = use_memo(move || {
        let app = state.read();
        (app.sidebar_open(), app.changing_chat)
    })();
    rsx! {
        aside {
            class: if open { "navigation-rail rail-hidden" } else { "navigation-rail" },
            "aria-label": tr("Главное меню"),
            inert: if open { Some("") } else { None },
            div {
                class: "rail-group",
                brand::build_brand_button {
                    icon: "menu",
                    label: tr("Открыть меню"),
                    size: 50,
                    onclick: move |_| state.peek().set_sidebar(true),
                }
                brand::build_brand_button {
                    icon: "add_comment",
                    label: tr("Новый чат"),
                    shortcut: "Ctrl+N",
                    role: "create",
                    size: 50,
                    disabled: changing_chat,
                    onclick: move |_| {
                        spawn(async move {
                            let result = state::new_chat(state).await;
                            state::report(state, result);
                        });
                    },
                }
                for &(icon, label, role, screen) in TOP {
                    brand::build_brand_button {
                        icon,
                        label: tr(label),
                        role,
                        shortcut: (screen == Screen::Chats).then_some("Ctrl+K"),
                        size: 50,
                        onclick: move |_| state::navigate(state, screen),
                    }
                }
            }
            div {
                class: "rail-group",
                brand::build_brand_button {
                    icon: "settings",
                    label: tr("Настройки"),
                    size: 50,
                    onclick: move |_| state::navigate(state, Screen::Settings),
                }
                button {
                    class: "rail-avatar-button",
                    title: "{profile.name}",
                    "aria-label": tr("Аккаунт"),
                    onclick: move |_| state::navigate(state, Screen::Account),
                    if profile.avatar.is_empty() {
                        icons::build_icon { name: "person" }
                    } else {
                        img {
                            class: "rail-avatar-img",
                            src: "data:image/png;base64,{profile.avatar}",
                            alt: "",
                        }
                    }
                }
            }
        }
    }
}

/// Открывает доступное выдвижное меню на узком экране.
#[component]
pub fn build_menu_overlay() -> Element {
    let state = use_context::<Signal<AppState>>();
    use_future(move || async move {
        let mut shortcuts = document::eval(
            r#"
            window.xopilotShortcuts?.abort();
            const controller = new AbortController();
            window.xopilotShortcuts = controller;
            document.addEventListener('keydown', event => {
                if (event.isComposing || event.defaultPrevented || !document.querySelector('.app[data-ready="true"] .layout')) return;
                const key = event.key.toLowerCase();
                // code also recognizes Ctrl+N / Ctrl+K on non-Latin layouts.
                if (event.ctrlKey && !event.altKey && !event.shiftKey && !event.metaKey) {
                    const action = key === 'n' || event.code === 'KeyN' ? 'new' : key === 'k' || event.code === 'KeyK' ? 'search' : null;
                    if (action) {
                        event.preventDefault();
                        if (!event.repeat && !document.querySelector('.chat-edit-dialog')) dioxus.send(action);
                    }
                } else if (key === 'escape' && !event.repeat && !event.ctrlKey && !event.altKey && !event.shiftKey && !event.metaKey
                    && !document.querySelector('[aria-modal="true"], .floating-menu, [data-mentions-open]')) {
                    dioxus.send('cancel');
                }
            }, {signal: controller.signal});
            await new Promise(() => {});
        "#,
        );
        while let Ok(action) =
            shortcuts.recv::<String>().await
        {
            match action.as_str() {
                "new" => {
                    if !state.peek().changing_chat {
                        spawn(async move {
                            state::report(
                                state,
                                state::new_chat(state)
                                    .await,
                            );
                        });
                    }
                }
                "search" => {
                    state::navigate(state, Screen::Chats);
                    document::eval(
                        r#"
                        await new Promise(requestAnimationFrame);
                        await new Promise(requestAnimationFrame);
                        const field = document.getElementById('all-chats-search');
                        if (field && field.closest('[aria-modal="true"]') === [...document.querySelectorAll('[aria-modal="true"]')].pop()) {
                            field.focus({preventScroll:true});
                        }
                    "#,
                    );
                }
                "cancel" => state::cancel(state),
                _ => {}
            }
        }
    });
    #[cfg(target_os = "android")]
    let webview = {
        use dioxus::mobile::wry::WebViewExtAndroid;
        dioxus::mobile::use_window().webview.handle()
    };
    let profile = use_profile_summary(state);
    let mut projects = use_signal(|| false);
    let mut tab_switched = use_signal(|| false);
    let mut pins = use_signal(Pins::new);
    let toggle = use_callback(move |key: String| {
        toggle_pin(state, pins, key)
    });
    let mut selected = use_signal(|| None::<i64>);
    let open =
        use_memo(move || state.read().sidebar_open())();
    let changing_chat =
        use_memo(move || state.read().changing_chat)();
    let ready = use_memo(move || state.read().ready);
    use_effect(move || {
        if ready() {
            spawn(async move {
                let result = async {
                    let store = state::store(state)?;
                    let saved = services::runtime::blocking(move || store.with(|db| services::db::read_json::<Pins>(db,PIN_KEY))).await?;
                    if *pins.peek() != saved {
                        pins.set(saved);
                    }
                    Ok(())
                }.await;
                state::report(state, result);
            });
        }
    });
    use_effect(use_reactive((&open,), move |(open,)| {
        if open {
            #[cfg(target_os = "android")]
            {
                spawn(async move {
                    // Don't resize the WebView for the IME while the drawer is moving.
                    let focused =
                        document::eval(include_str!(
                            "../shared/dialog_focus.js"
                        ))
                        .await;
                    if focused
                        .ok()
                        .and_then(|value| value.as_bool())
                        == Some(true)
                        && state.peek().sidebar_open()
                    {
                        crate::app::shared::android_drawer::hide_keyboard(webview);
                    }
                });
            }
            #[cfg(not(target_os = "android"))]
            document::eval(include_str!(
                "../shared/dialog_focus.js"
            ));
        } else {
            selected.set(None);
            #[cfg(target_os = "android")]
            document::eval(
                r#"
                await new Promise(requestAnimationFrame);
                if (!document.querySelector('[aria-modal="true"]')) {
                    const menu = [...document.querySelectorAll('button[data-menu-trigger]')]
                        .find(button => button.getClientRects().length);
                    menu?.focus({preventScroll:true});
                }
            "#,
            );
            #[cfg(not(target_os = "android"))]
            document::eval(
                r#"
                await new Promise(requestAnimationFrame);
                const drawer = document.querySelector('.app[data-os="linux"] .drawer-layer:not(.open) > .drawer');
                if (drawer) {
                    const slide = drawer.getAnimations().find(a => a.transitionProperty === 'transform');
                    if (slide) {
                        const focused = document.activeElement;
                        try { await slide.finished; } catch { return; }
                        if (!drawer.isConnected || document.activeElement !== focused) return;
                    }
                }
                if (!document.querySelector('[aria-modal="true"]')) {
                    document.getElementById('chat-prompt')?.focus({preventScroll:true});
                }
            "#,
            );
        }
    }));
    rsx! {
        // HTML inert — булев атрибут: даже inert="false" блокирует клики.
        // При открытии удаляем атрибут целиком, а не меняем его строковое значение.
        div {
            class: if open { "drawer-layer open" } else { "drawer-layer" },
            inert: if open { None } else { Some("") },
            button {
                class: "drawer-scrim",
                "aria-label": tr("Закрыть меню"),
                tabindex: -1,
                onclick: move |_| state.peek().set_sidebar(false),
            }
            aside {
                class: "drawer",
                "aria-label": tr("Навигация и ваши чаты"),
                role: if open { Some("dialog") } else { None },
                "aria-modal": if open { Some("true") } else { None },
                tabindex: -1,
                onkeydown: move |event| {
                    if event.key() == Key::Escape {
                        event.stop_propagation();
                        state.peek().set_sidebar(false);
                    }
                },
                div { class:"drawer-tabs",
                    for (tab,label) in [(false,"Чаты"),(true,"Рабочие пространства")] {
                        button {
                            "aria-pressed": projects() == tab,
                            onclick: move |_| {
                                if projects() != tab {
                                    tab_switched.set(true);
                                }
                                selected.set(None);
                                projects.set(tab);
                            },
                            {tr(label)}
                        }
                    }
                }
                div {
                    key: if projects() { "drawer-tab-projects" } else { "drawer-tab-chats" },
                    class: "drawer-tab-panel",
                    "data-tab": if projects() { "projects" } else { "chats" },
                    "data-switched": if tab_switched() { "true" } else { "false" },
                    if projects() {
                        DrawerProjects { pins, toggle }
                    } else {
                        nav {
                            class: "drawer-navigation",
                            button {
                                class: "drawer-item",
                                disabled: changing_chat,
                                onclick: move |_| {
                                    spawn(async move {
                                        let result = state::new_chat(state).await;
                                        state::report(state, result);
                                    });
                                },
                                span {
                                    class: "drawer-badge tone-create",
                                    icons::build_icon {
                                        name: "add_comment",
                                    }
                                }
                                span {
                                    {tr("Новый чат")}
                                }
                            }
                            for (icon, label, screen) in [
                                ("chat_bubble_outline", "Все чаты", Screen::Chats),
                                ("library_books_outlined", "Материалы", Screen::Materials),
                                ("lock_outlined", "Защищённые чаты", Screen::Private),
                            ]
                            {
                                button {
                                    class: "drawer-item",
                                    onclick: move |_| state::navigate(state, screen),
                                    span {
                                        class: "drawer-badge tone-navigate",
                                        icons::build_icon {
                                            name: icon,
                                        }
                                    }
                                    span {
                                        {tr(label)}
                                    }
                                }
                            }
                        }
                        DrawerHistory { selected, pins }
                    }
                }
                div {
                    class: "drawer-bottom drawer-account-row",
                    button {
                        class: "drawer-account-button",
                        "aria-label": tr("Аккаунт"),
                        onclick: move |_| state::navigate(state, Screen::Account),
                        if profile.avatar.is_empty() {
                            span {
                                class: "drawer-account-avatar drawer-account-fallback",
                                icons::build_icon { name: "person" }
                            }
                        } else {
                            img {
                                class: "drawer-account-avatar",
                                src: "data:image/png;base64,{profile.avatar}",
                                alt: "",
                            }
                        }
                        span {
                            class: "drawer-account-copy",
                            strong { "{profile.name}" }
                            if !profile.plan.is_empty() {
                                small { {tr(&profile.plan)} }
                            }
                        }
                    }
                    button {
                        class: "drawer-settings-button",
                        title: tr("Настройки"),
                        "aria-label": tr("Настройки"),
                        onclick: move |_| state::navigate(state, Screen::Settings),
                        icons::build_icon { name: "settings" }
                    }
                }
            }
            if open && let Some(id) = selected() {
                ChatActions { key: "{id}", id, selected, pins, toggle }
            }
        }
    }
}

#[component]
fn ChatActions(
    toggle: Callback<String>,
    pins: Signal<Pins>,
    id: i64,
    mut selected: Signal<Option<i64>>,
) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut confirm = use_signal(|| false);
    let locked = use_memo(move || {
        let app = state.read();
        app.changing_chat || app.is_chat_busy(id)
    })();
    rsx! {
        popover::build_popover {
            key: "{confirm}",
            id: "drawer-chat-actions",
            anchor: "drawer-chat-more-{id}",
            role: "dialog",
            label: tr("Действия чата"),
            onclose: move |_| selected.set(None),
            if confirm() {
                p {
                    class: "popover-description",
                    style: "margin: 0 0 4px; padding: 6px 12px 8px; font-weight: 600; font-size: 13px; border-bottom: 1px solid var(--line);",
                    {tr("Удалить чат?")}
                }
                button {
                    class: "popup-item",
                    onclick: move |_| selected.set(None),
                    icons::build_icon { name: "close" }
                    {tr("Отмена")}
                }
                button {
                    class: "popup-item danger",
                    disabled: locked,
                    onclick: move |_| {
                        selected.set(None);
                        dioxus::core::spawn_forever(async move {
                            state::report(state, state::delete_chat(state, id).await);
                        });
                    },
                    icons::build_icon { name: "delete_outline" }
                    {tr("Удалить")}
                }
            } else {
                button {
                    class: "popup-item",
                    onclick: move |_| {
                        selected.set(None);
                        if state.peek().active == Some(id) {
                            state.peek().set_sidebar(false);
                            return;
                        }
                        dioxus::core::spawn_forever(async move {
                            state::report(state, state::switch_chat(state, id).await);
                        });
                    },
                    icons::build_icon { name: "chat_bubble_outline" }
                    {tr("Открыть")}
                }
                button {
                    class: "popup-item",
                    onclick: move |_| { selected.set(None); toggle.call(format!("chat:{id}")); },
                    icons::build_icon {
                        name: if pins.read().contains(&format!("chat:{id}")) {
                            "star"
                        } else {
                            "star_outline"
                        }
                    }
                    if pins.read().contains(&format!("chat:{id}")) { {tr("Открепить")} } else { {tr("Закрепить")} }
                }
                button {
                    class: "popup-item",
                    onclick: move |_| {
                        selected.set(None);
                        let mut app = state.write();
                        app.set_sidebar(false);
                        app.chat_edit = Some(id);
                    },
                    icons::build_icon { name: "edit" }
                    {tr("Редактировать чат")}
                }
                button {
                    class: "popup-item danger",
                    disabled: locked,
                    onclick: move |_| confirm.set(true),
                    icons::build_icon { name: "delete_outline" }
                    {tr("Удалить чат")}
                }
            }
        }
    }
}

#[component]
fn DrawerHistory(
    pins: Signal<Pins>,
    mut selected: Signal<Option<i64>>,
) -> Element {
    let state = use_context::<Signal<AppState>>();
    const PAGE: usize = 36;
    let mut limit = use_signal(|| PAGE);
    let mut query = use_signal(String::new);
    let mut long_press_token = use_signal(|| 0u64);
    let mut long_press_opened = use_signal(|| None::<i64>);
    let rows = use_memo(move || {
        let app = state.read();
        let needle = query.read().to_lowercase();
        let mut rows = app
            .chats
            .iter()
            .filter(|chat| {
                needle.is_empty()
                    || chat
                        .title
                        .to_lowercase()
                        .contains(&needle)
            })
            .map(|chat| {
                (
                    chat.clone(),
                    app.active == Some(chat.id),
                    app.is_chat_busy(chat.id),
                    app.unread_chats.contains(&chat.id),
                )
            })
            .collect::<Vec<_>>();
        let pinned = pins.read();
        if !pinned.is_empty() {
            rows.sort_by_cached_key(|(chat, ..)| {
                !pinned
                    .contains(&format!("chat:{}", chat.id))
            });
        }
        rows
    });
    let changing_chat =
        use_memo(move || state.read().changing_chat)();
    let rows = rows.read();
    let visible = limit();
    let more = rows.len() > visible;
    rsx! {
        div { class: "drawer-history",
            h3 { {tr("Ваши чаты")} }
            label { class: "outlined-search",
                icons::build_icon { name: "search" }
                input {
                    id: "drawer-chat-search",
                    placeholder: tr("Найти чат"),
                    "aria-label": tr("Найти чат"),
                    value: "{query}",
                    oninput: move |e| {
                        limit.set(PAGE);
                        query.set(e.value());
                    },
                }
            }
            div { class: "recent-chats",
                onscroll: move |event| {
                    let remaining = f64::from(event.scroll_height() - event.client_height()) - event.scroll_top();
                    if more && remaining < 360.0 && *limit.peek() == visible {
                        limit.set(visible + PAGE);
                    }
                },
                for (chat, active, busy, unread) in rows.iter().take(visible).cloned() {
                    div {
                        key: "{chat.id}",
                        class: "recent-chat-row",
                        "data-highlighted": active || selected() == Some(chat.id),
                        oncontextmenu: move |event| {
                            event.prevent_default();
                            if !changing_chat { selected.set(Some(chat.id)); }
                        },
                        onkeydown: move |event| {
                            long_press_opened.set(None);
                            if !changing_chat && (event.key() == Key::ContextMenu ||
                                (event.key() == Key::F10 && event.modifiers().shift())) {
                                event.prevent_default();
                                event.stop_propagation();
                                selected.set(Some(chat.id));
                            }
                        },
                        button {
                            class: if active { "recent-chat active" } else { "recent-chat" },
                            disabled: changing_chat,
                            id: "drawer-chat-{chat.id}",
                            "aria-current": active,
                            "aria-keyshortcuts": "Shift+F10",
                            "data-status": busy.then_some("busy").or_else(|| unread.then_some("unread")),
                            onpointerdown: move |event| {
                                long_press_opened.set(None);
                                if changing_chat || event.pointer_type() != "touch" {
                                    return;
                                }
                                let next = long_press_token.peek().wrapping_add(1);
                                long_press_token.set(next);
                                let id = chat.id;
                                spawn(async move {
                                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                                    if *long_press_token.peek() == next {
                                        long_press_opened.set(Some(id));
                                        selected.set(Some(id));
                                    }
                                });
                            },
                            onpointerup: move |_| {
                                let next = long_press_token.peek().wrapping_add(1);
                                long_press_token.set(next);
                            },
                            onpointercancel: move |_| {
                                let next = long_press_token.peek().wrapping_add(1);
                                long_press_token.set(next);
                            },
                            onpointerleave: move |_| {
                                let next = long_press_token.peek().wrapping_add(1);
                                long_press_token.set(next);
                            },
                            onclick: move |_| {
                                if *long_press_opened.peek() == Some(chat.id) {
                                    long_press_opened.set(None);
                                    return;
                                }
                                if state.peek().active == Some(chat.id) {
                                    state.peek().set_sidebar(false);
                                    return;
                                }
                                let id = chat.id;
                                dioxus::core::spawn_forever(async move {
                                    state::report(state, state::switch_chat(state, id).await);
                                });
                            },
                            if busy {
                                span {
                                    class: "recent-chat-spinner",
                                    title: tr("В работе"),
                                    "aria-hidden": "true",
                                }
                            } else if unread {
                                span {
                                    class: "recent-chat-dot",
                                    title: tr("Новый ответ"),
                                    "aria-hidden": "true",
                                }
                            } else {
                                icons::build_icon { name: "chat_bubble_outline" }
                            }
                            span { class: "recent-chat-copy",
                                strong { if pins.read().contains(&format!("chat:{}",chat.id)) { "★ " } {crate::app::i18n::chat_title(&chat.title)} }
                                small { {crate::app::i18n::chat_subtitle(chat.workspace_name.as_deref(), chat.count)} }
                            }
                        }
                        button {
                            class: "recent-chat-more",
                            id: "drawer-chat-more-{chat.id}",
                            r#type: "button",
                            disabled: changing_chat,
                            title: tr("Действия чата"),
                            "aria-label": format!("{} · {}", tr("Действия чата"), crate::app::i18n::chat_title(&chat.title)),
                            "aria-haspopup": "dialog",
                            "aria-expanded": selected() == Some(chat.id),
                            "aria-controls": (selected() == Some(chat.id)).then_some("drawer-chat-actions"),
                            onclick: move |_| selected.set(Some(chat.id)),
                            icons::build_icon { name: "more_horiz" }
                        }
                    }
                }
                if more {
                    button { class: "button", r#type: "button",
                        onclick: move |_| limit.set(visible + PAGE),
                        {tr("Показать ещё")}
                    }
                }
            }
        }
    }
}

type Pins = std::collections::BTreeSet<String>;
const PIN_KEY: &str = "drawer_pins_v1";

fn toggle_pin(
    state: Signal<AppState>,
    mut pins: Signal<Pins>,
    key: String,
) {
    spawn(async move {
        let result = async {
            let store = state::store(state)?;
            let saved =
                services::runtime::blocking(move || {
                    store.with(|db| {
                        let mut saved: Pins =
                            services::db::read_json(
                                db, PIN_KEY,
                            )?;
                        if !saved.remove(&key) {
                            saved.insert(key);
                        }
                        services::db::write_json(
                            db, PIN_KEY, &saved,
                        )?;
                        Ok(saved)
                    })
                })
                .await?;
            pins.set(saved);
            Ok(())
        }
        .await;
        state::report(state, result);
    });
}

#[component]
fn DrawerProjects(
    pins: Signal<Pins>,
    toggle: Callback<String>,
) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut query = use_signal(String::new);
    let mut items = use_signal(Vec::new);
    // Keep the selected tab mounted while the drawer slides out.
    let managing = use_memo(move || {
        state.read().screen == Screen::Workspaces
    });
    use_effect(move || {
        if managing() {
            return;
        }
        spawn(async move {
            let result = async {
                let store = state::store(state)?;
                let data = services::runtime::blocking(move || {
                    services::workspaces::list_workspaces(&store)
                }).await?;
                items.set(data.items);
                Ok(())
            }.await;
            state::report(state, result);
        });
    });
    let mut rows = items();
    let pinned = pins.read();
    rows.sort_by_key(|item| {
        !pinned.contains(&format!("project:{}", item.id))
    });
    let needle = query.read().to_lowercase();
    let mut open = move |id: String| {
        if state.peek().unsaved
            || state.peek().workspace_locked()
        {
            return;
        }
        state::navigate(state, Screen::Workspaces);
        if state.peek().screen == Screen::Workspaces {
            state.write().project_target = Some(id);
        }
    };
    rsx! {
        div { class:"drawer-history",
            button { class:"button primary", onclick:move |_| open(String::new()), icons::build_icon {name:"add"} {tr("Новое пространство")} }
            button { class:"drawer-item", onclick:move |_| state::navigate(state,Screen::Workspaces), icons::build_icon {name:"workspaces"} {tr("Все проекты")} }
            label { class:"outlined-search", icons::build_icon {name:"search"}
                input { placeholder:tr("Поиск пространств"), value:"{query}", oninput:move |e|query.set(e.value()) }
            }
            div {class:"recent-chats",
                for project in rows.into_iter().filter(|p| p.name.to_lowercase().contains(&needle)) {
                    {
                        let key=format!("project:{}",project.id);
                        let active=pinned.contains(&key);
                        rsx! {
                            div { class:"drawer-project", key:"{key}",
                                button { class:"drawer-item", onclick:move |_|open(project.id.clone()), icons::build_icon {name:"folder_open"} "{project.name}" }
                                button {class:"plain-icon", "aria-pressed":active, title:if active {tr("Открепить")} else {tr("Закрепить")}, onclick:move |_|toggle.call(key.clone()), if active {"★"} else {"☆"} }
                            }
                        }
                    }
                }
            }
        }
    }
}
