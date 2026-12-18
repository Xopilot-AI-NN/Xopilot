// Описание: Настройки памяти и управление сохранёнными записями.
use crate::app::i18n::tr;
use crate::{
    app::{
        shared::{icons, select::build_select},
        state::{self, AppState},
    },
    services::user_memory::{
        self, CATEGORIES, MemoryChange,
    },
};
use dioxus::prelude::*;
use serde_json::Value;

#[component]
pub fn build_memory(mut dirty: Signal<bool>) -> Element {
    let state = use_context::<Signal<AppState>>();
    let mut revision = use_signal(|| 0u64);
    let mut data = use_signal(|| None::<Value>);
    let mut selected = use_signal(Value::default);
    let mut editing = use_signal(|| false);
    let mut text = use_signal(String::new);
    let mut category = use_signal(|| "fact".to_string());
    let mut load = use_resource(move || {
        let _revision = *revision.read();
        async move {
            match state::store(state)
                .and_then(|store| user_memory::read(&store))
            {
                Ok(value) => data.set(Some(value)),
                Err(error) => {
                    state::report(state, Err(error))
                }
            }
        }
    });
    let snapshot = data.read();
    let Some(snapshot) = snapshot.as_ref() else {
        return rsx! {
            section { class: "memory-card", "aria-label": "Память",
                if load.finished() {
                    p { "Не удалось загрузить память." }
                    button { class: "button", onclick: move |_| load.restart(), {tr("Повторить")} }
                } else {
                    p { role: "status", "Загружаем память…" }
                }
            }
        };
    };
    let enabled = snapshot["enabled"] != false;
    let automatic = snapshot["automatic"] != false;
    let mut items = snapshot["items"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    items.sort_by(|a, b| {
        b["updated"].as_f64().unwrap_or_default().total_cmp(
            &a["updated"].as_f64().unwrap_or_default(),
        )
    });
    let mut configure =
        move |enabled: bool, automatic: bool| {
            let result =
                state::store(state).and_then(|store| {
                    user_memory::configure(
                        &store, enabled, automatic,
                    )
                });
            if result.is_ok()
                && let Some(value) = data.write().as_mut()
            {
                value["enabled"] = enabled.into();
                value["automatic"] = automatic.into();
            }
            state::report(state, result);
        };
    rsx! {
        section { class: "memory-card", "aria-labelledby": "memory-controls-title",
            h2 { id: "memory-controls-title", "Поведение памяти" }
            div { class: "memory-switches",
                MemorySwitch {
                    icon: "psychology", label: "Использовать память",
                    description: "Учитывать сохранённые сведения в будущих ответах.",
                    checked: enabled, onclick: move |_| configure(!enabled, automatic),
                }
                MemorySwitch {
                    icon: "auto_awesome", label: "Автозапоминание",
                    description: if enabled { "Автоматически сохранять факты и предпочтения из сообщений." } else { "Доступно, когда включена память." },
                    checked: enabled && automatic, disabled: !enabled,
                    onclick: move |_| configure(enabled, !automatic),
                }
            }
        }
        section { class: "memory-card", "aria-labelledby": "memory-items-title",
            header { class: "memory-card-header",
                h2 { id: "memory-items-title", "Сохранённые сведения" span { class: "memory-count", "{items.len()}" } }
                if !*editing.read() {
                    button {
                        class: "button memory-add",
                        onclick: move |_| {
                            selected.set(Value::Null);
                            text.set(String::new());
                            category.set("fact".into());
                            dirty.set(false);
                            editing.set(true);
                        },
                        icons::build_icon { name: "add" }
                        "Добавить запись"
                    }
                }
            }
            if *editing.read() {
                div { class: "memory-entry-form",
                    label { class: "field", "Факт или предпочтение"
                        input {
                            id: "memory-entry-text",
                            "aria-label": "Запись памяти", placeholder: "Например: предпочитаю короткие ответы",
                            value: "{text}",
                            onmounted: move |event| async move { let _ = event.data().set_focus(true).await; },
                            oninput: move |event| {
                                text.set(event.value());
                                update_dirty(dirty, selected, text, category);
                            },
                        }
                    }
                    div { class: "memory-entry-actions",
                        build_select {
                            id: "memory-category", label: "Категория памяти", value: category.read().clone(),
                            options: CATEGORIES.iter().map(|(id, label, _)| ((*id).into(), (*label).into())).collect::<Vec<_>>(),
                            onchange: move |value| {
                                category.set(value);
                                update_dirty(dirty, selected, text, category);
                            },
                        }
                        button { class: "button", onclick: move |_| { dirty.set(false); editing.set(false); }, {tr("Отмена")} }
                        button {
                            class: "button primary", disabled: text.read().trim().is_empty(),
                            onclick: move |_| {
                                let item = selected.read().clone();
                                let result = state::store(state).and_then(|store| user_memory::save(&store, item["id"].as_str().unwrap_or_default(), item["text"].as_str().unwrap_or_default(), &text.read(), &category.read(), false));
                                if result.is_ok() {
                                    dirty.set(false);
                                    editing.set(false);
                                    revision += 1;
                                }
                                state::report(state, result);
                            },
                            "Сохранить запись"
                        }
                    }
                }
            }
            if items.is_empty() && !*editing.read() {
                p { class: "memory-empty", "Пока нет записей. Добавьте то, что стоит учитывать в будущих разговорах." }
            }
            for (topics, heading) in [(false, "Пользователь"), (true, "Темы")] {
                if CATEGORIES.iter().any(|(id, _, topic)| *topic == topics && items.iter().any(|item| memory_category(item) == *id)) {
                  div { class: "memory-section", key: "{heading}",
                    h3 { "{heading}" }
                    ul { class: "memory-items",
                      for (id, label, _) in CATEGORIES.iter().filter(|(_, _, topic)| *topic == topics) {
                        for item in items.iter().filter(|item| memory_category(item) == *id).cloned() {
                          li { class: "memory-item", key: "{item[\"id\"]}",
                        div { class: "memory-item-copy",
                            strong { "{label}" }
                            p { {item["text"].as_str().unwrap_or_default()} }
                            small {
                                if let Some(date) = updated_label(&item) {
                                    "Обновлено {date}"
                                    if item["automatic"] == true { " · " }
                                }
                                if item["automatic"] == true { "Автозапоминание" }
                            }
                        }
                        button {
                            class: "plain-icon", title: "Изменить запись", "aria-label": "Изменить запись",
                            disabled: *dirty.read(),
                            onclick: {
                                let item = item.clone();
                                move |_| {
                                    if *dirty.peek() { return; }
                                    text.set(item["text"].as_str().unwrap_or_default().into());
                                    category.set(memory_category(&item).into());
                                    selected.set(item.clone());
                                    editing.set(true);
                                    document::eval("document.getElementById('memory-entry-text')?.focus();");
                                }
                            },
                            icons::build_icon { name: "edit" }
                        }
                        button {
                            class: "plain-icon", title: "Удалить запись", "aria-label": "Удалить запись",
                            disabled: *dirty.read(),
                            onclick: move |_| {
                                if *dirty.peek() { return; }
                                let result = state::store(state).and_then(|store| user_memory::remove(&store, item["id"].as_str().unwrap_or_default(), item["text"].as_str().unwrap_or_default()));
                                if result.is_ok() {
                                    if selected.peek()["id"] == item["id"] { editing.set(false); }
                                    revision += 1;
                                }
                                state::report(state, result);
                            },
                            icons::build_icon { name: "delete_outline" }
                        }
                          }
                        }
                      }
                    }
                  }
                }
            }
            MemoryEditor { enabled, on_updated: move |_| revision += 1 }
        }
    }
}

fn memory_category(item: &Value) -> &str {
    item["category"]
        .as_str()
        .filter(|category| {
            CATEGORIES
                .iter()
                .any(|(id, _, _)| id == category)
        })
        .unwrap_or("fact")
}

fn updated_label(item: &Value) -> Option<String> {
    let (year, month, day) =
        user_memory::date(&item["updated"])?;
    let months = [
        "янв.",
        "февр.",
        "мар.",
        "апр.",
        "мая",
        "июня",
        "июля",
        "авг.",
        "сент.",
        "окт.",
        "нояб.",
        "дек.",
    ];
    Some(format!(
        "{day} {} {year} г.",
        months[(month - 1) as usize]
    ))
}

#[component]
fn MemoryEditor(
    enabled: bool,
    on_updated: EventHandler<()>,
) -> Element {
    let state = use_context::<Signal<AppState>>();
    let mut request = use_signal(String::new);
    let mut proposal =
        use_signal(|| None::<Vec<MemoryChange>>);
    let mut pending = use_signal(|| false);
    let cancel =
        use_hook(tokio_util::sync::CancellationToken::new);
    let on_drop = cancel.clone();
    use_drop(move || on_drop.cancel());
    rsx! {
        form { class: "memory-ai-editor",
            onsubmit: move |event| {
                event.prevent_default();
                if !enabled || pending() || request.read().trim().is_empty() {
                    return;
                }
                let query = request.read().trim().to_owned();
                let cancel = cancel.child_token();
                proposal.set(None);
                pending.set(true);
                spawn(async move {
                    let result = async {
                        let store = state::store(state)?;
                        user_memory::propose_changes(store, query, cancel).await
                    }.await;
                    match result {
                        Ok(changes) => proposal.set(Some(changes)),
                        Err(error) => state::report(state, Err(error)),
                    }
                    pending.set(false);
                });
            },
            label { class: "field", r#for: "memory-ai-request", "Изменить память с помощью ИИ" }
            div { class: "memory-entry-actions",
                input {
                    id: "memory-ai-request", value: "{request}", maxlength: 1000, disabled: !enabled || pending(),
                    placeholder: "Например, запомни, что я перешёл на Android",
                    oninput: move |event| {
                        request.set(event.value());
                        proposal.set(None);
                    }
                }
                button { class: "button", r#type: "submit", disabled: !enabled || pending() || request.read().trim().is_empty(),
                    if pending() { "Готовим правки…" } else { "Предложить правки" }
                }
            }
            if let Some(changes) = proposal.read().as_ref() {
                if changes.is_empty() {
                    p { class: "notice", role: "status", "ИИ не предложил изменений. Уточните, что запомнить, обновить или удалить." }
                } else {
                    ul {
                        for change in changes {
                            li {
                                match (&change.original, &change.replacement) {
                                    (Some(original), Some((text, _))) => rsx! { "Обновить «{original[\"text\"].as_str().unwrap_or_default()}» → {text}" },
                                    (None, Some((text, _))) => rsx! { "Запомнить · {text}" },
                                    (Some(original), None) => rsx! { "Удалить · {original[\"text\"].as_str().unwrap_or_default()}" },
                                    _ => rsx! {},
                                }
                            }
                        }
                    }
                    div { class: "memory-entry-actions",
                        button { class: "button", r#type: "button", onclick: move |_| proposal.set(None), {tr("Отмена")} }
                        button { class: "button primary", r#type: "button", disabled: !enabled,
                            onclick: move |_| {
                                let result = state::store(state).and_then(|store| {
                                    if let Some(changes) = proposal.peek().as_ref() {
                                        user_memory::apply_changes(&store, changes)?;
                                    }
                                    Ok(())
                                });
                                if result.is_ok() {
                                    proposal.set(None);
                                    request.set(String::new());
                                    on_updated.call(());
                                }
                                state::report(state, result);
                            },
                            "Применить изменения"
                        }
                    }
                }
            }
        }
    }
}

fn update_dirty(
    mut dirty: Signal<bool>,
    selected: Signal<Value>,
    text: Signal<String>,
    category: Signal<String>,
) {
    let item = selected.peek();
    let changed = *text.peek()
        != item["text"].as_str().unwrap_or_default()
        || *category.peek() != memory_category(&item);
    dirty.set(changed);
}

#[component]
fn MemorySwitch(
    icon: &'static str,
    label: &'static str,
    description: String,
    checked: bool,
    #[props(default)] disabled: bool,
    onclick: EventHandler<MouseEvent>,
) -> Element {
    rsx! {
        button {
            class: "memory-switch-row", r#type: "button", role: "switch",
            "aria-label": label, "aria-checked": checked.to_string(), disabled,
            onclick: move |event| onclick.call(event),
            span { class: "memory-icon", icons::build_icon { name: icon } }
            span { class: "memory-switch-copy", strong { "{label}" } small { "{description}" } }
            span { class: "memory-switch-track", "aria-hidden": "true" }
        }
    }
}
