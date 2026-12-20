// Описание: Настройки оформления, инструкций и моделей ИИ.
use crate::app::i18n::tr;
use crate::{
    app::{
        shared::icons,
        state::{self, AppState, Screen},
        theme::palette::THEMES,
    },
    services::{self, profile},
};
use dioxus::prelude::*;

/// Показывает оформление, память и выбор автоматического ускорения.
#[component]
pub fn build_personalizations(
    #[props(default)] memory_only: bool,
) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let mut memory = use_signal(String::new);
    let mut saved_memory = use_signal(String::new);
    let entry_dirty = use_signal(|| false);
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    let editor_form = use_signal(|| None);
    let mut saving = use_signal(|| false);
    let mut saving_ui = use_signal(|| false);
    let mut language = use_signal(|| "ru".to_owned());
    let mut auto_chat_title = use_signal(|| true);
    let mut status = use_signal(String::new);
    let mut loaded = use_signal(|| false);
    let mut live_choice = use_signal(|| "chat".to_owned());
    let mut live_options =
        use_signal(Vec::<(String, String)>::new);
    let mut saving_live = use_signal(|| false);
    let mut backend = use_signal(|| "auto".to_string());
    crate::app::shared::unsaved::use_unsaved_when(
        move || {
            let instructions_dirty =
                *memory.read() != *saved_memory.read();
            let entry_changed = *entry_dirty.read();
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            let editor_changed = !memory_only
                && editor_form.read().as_ref().is_some_and(
                    super::external_editor::EditorForm::is_dirty,
                );
            #[cfg(not(any(
                target_os = "linux",
                target_os = "windows"
            )))]
            let editor_changed = false;
            instructions_dirty
                || entry_changed
                || editor_changed
        },
    );
    use_future(move || async move {
        let result = async {
            let store = state::store(state)?;
            let selected_backend = store.with(|db| {
                Ok(db
                    .get_setting("llm_backend")?
                    .unwrap_or_else(|| "auto".into()))
            })?;
            backend.set(selected_backend);
            if !memory_only {
                let db=store.clone();
                let (choice,mut choices)=services::runtime::blocking(move || {
                    Ok((services::generation::live_choice(&db)?,services::generation::live_models(&db)?))
                }).await?;
                choices.insert(0,("chat".into(),tr("Как в чате").into()));
                if !choices.iter().any(|(id,_)| id==&choice){
                    choices.push((choice.clone(),tr("Модель недоступна").into()));
                }
                live_choice.set(choice);
                live_options.set(choices);
            }
            let (personal, saved_language, saved_auto_title) =
                services::runtime::blocking(move || {
                    store.with(|db| {
                        Ok((
                            db.get_setting(
                                "personal_instructions",
                            )?
                            .unwrap_or_default(),
                            db.get_setting(
                                "response_language",
                            )?
                            .unwrap_or_else(|| "ru".into()),
                            db.get_setting(
                                services::chat_title::SETTING_KEY,
                            )?
                            .as_deref()
                                != Some("false"),
                        ))
                    })
                })
                .await?;
            saved_memory.set(personal.clone());
            memory.set(personal);
            language.set(saved_language);
            auto_chat_title.set(saved_auto_title);
            loaded.set(true);
            Ok(())
        }
        .await;
        state::report(state, result);
    });
    let theme = state.read().theme.clone();
    let mut backends = vec![
        ("auto".into(), "Автоматически · GPU / CPU".into()),
        ("cpu".into(), "CPU".into()),
        ("gpu".into(), "GPU".into()),
    ];
    if services::litert::npu_backend_supported() {
        backends.push((
            "npu".into(),
            "NPU · совместимый драйвер и модель".into(),
        ));
    }
    #[cfg(all(
        feature = "desktop",
        not(target_os = "android")
    ))]
    let pets = rsx! { crate::app::settings::pet_settings::build_pet_settings {} };
    #[cfg(not(all(
        feature = "desktop",
        not(target_os = "android")
    )))]
    let pets = rsx! { p { class:"notice", "Питомцы доступны в настольной версии Xopilot." } };
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    let editor = rsx! {
        self::build_preference_card {
            icon: "code",
            title: tr("Внешний редактор"),
            description: tr("Редактор для открытия файлов по умолчанию на Desktop."),
            super::external_editor::build_external_editor { form: editor_form }
        }
    };
    #[cfg(not(any(
        target_os = "linux",
        target_os = "windows"
    )))]
    let editor = rsx! {};
    rsx! {
        if memory_only {
            style { {include_str!("memory.css")} }
            div { class: "memory-page",
                section { class: "memory-card", "aria-labelledby": "memory-instructions-title",
                    header { class: "memory-card-header memory-instructions-heading",
                        span { class: "memory-icon", icons::build_icon { name: "description" } }
                        div {
                            h2 { id: "memory-instructions-title", {tr("Личные инструкции")} }
                            p { {tr("Задайте правила и стиль ответов для будущих разговоров.")} }
                        }
                    }
                    textarea {
                        class: "memory-instructions",
                        "aria-label": tr("Личные инструкции для модели"),
                        placeholder: tr("Например: отвечай по-русски и начинай с краткого вывода."),
                        disabled: !*loaded.read(),
                        value: "{memory}",
                        oninput: move |e| {
                            memory.set(e.value());
                            status.set(String::new());
                        },
                    }
                    footer { class: "memory-instructions-footer",
                        p { class: "notice", role: "status", "{status}" }
                        button {
                            class: "button primary",
                            disabled: !*loaded.read() || *saving.read() || *memory.read() == *saved_memory.read(),
                            onclick: move |_| {
                                if *saving.peek() { return; }
                                let snapshot = memory.peek().clone();
                                saving.set(true);
                                spawn(async move {
                                    let result = async {
                                        let store = state::store(state)?;
                                        let written = services::runtime::blocking(move || {
                                            profile::save_personal_instructions(&store, &snapshot)?;
                                            Ok(snapshot)
                                        }).await?;
                                        let unchanged = *memory.peek() == written;
                                        saved_memory.set(written);
                                        if unchanged { status.set("Инструкции сохранены".into()); }
                                        Ok(())
                                    }.await;
                                    saving.set(false);
                                    state::report(state, result);
                                });
                            },
                            {tr("Сохранить инструкции")}
                        }
                    }
                }
                super::memory::build_memory { dirty: entry_dirty }
            }
        } else {
            h2 {
                class: "section-title",
                {tr("Внешний вид")}
            }
            div {
                class: "preference-row",
                div {
                    class: "preference-heading",
                    span {
                        class: "preference-icon tone-navigate",
                        icons::build_icon {
                            name: "dark_mode_outlined",
                        }
                    }
                    span {
                        class: "catalog-copy",
                        strong {
                            {tr("Тема оформления")}
                        }
                        small {
                            {tr("Семь палитр для чата и всех окон")}
                        }
                    }
                }
                crate::app::shared::select::build_select {
                    id: "theme-choice",
                    label: tr("Тема оформления"),
                    value: theme,
                    options: THEMES
                        .iter()
                        .map(|(key, title)| (key.to_string(), tr(title).to_string()))
                        .collect::<Vec<_>>(),
                    onchange: move |theme: String| {
                        state.write().theme = theme.clone();
                        spawn(async move {
                            let result = async {
                                let store = state::store(state)?;
                                services::runtime::blocking(move || {
                                        store
                                            .with(|db| {
                                                db.set_setting("theme", &theme)?;
                                                Ok(())
                                            })
                                    })
                                    .await?;
                                status.set("Тема применена".into());
                                Ok(())
                            }
                                .await;
                            state::report(state, result);
                        });
                    },
                }
            }
            div { class: "preference-row",
                div { class: "preference-heading",
                    span { class: "preference-icon tone-navigate", icons::build_icon { name: "language" } }
                    strong { {tr("Язык интерфейса")} }
                }
                crate::app::shared::select::build_select {
                    id: "ui-language-choice", label: tr("Язык интерфейса"),
                    value: crate::app::i18n::code().to_owned(),
                    disabled: saving_ui(),
                    options: vec![("ru".into(), "Русский".into()), ("en".into(), "English".into())],
                    onchange: move |code: String| {
                        if *saving_ui.peek() || code == crate::app::i18n::code() { return; }
                        saving_ui.set(true);
                        dioxus::core::spawn_forever(async move {
                            let result = crate::app::i18n::save(state, code).await;
                            state::report(state, result);
                            if let Ok(mut saving) = saving_ui.try_write() { *saving = false; }
                        });
                    },
                }
            }
            div {
                class: "preference-row",
                div {
                    class: "preference-heading",
                    span {
                        class: "preference-icon tone-navigate",
                        icons::build_icon {
                            name: "language",
                        }
                    }
                    span {
                        class: "catalog-copy",
                        strong {
                            {tr("Язык ответов ИИ")}
                        }
                        small {
                            {tr("Предпочтительный язык обычного чата и Live")}
                        }
                    }
                }
                crate::app::shared::select::build_select {
                    id: "language-choice",
                    label: tr("Язык ответов ИИ"),
                    value: language.read().clone(),
                    options: vec![("ru".into(), "Русский".into()), ("en".into(), "English".into())],
                    onchange: move |value: String| {
                        language.set(value.clone());
                        spawn(async move {
                            let result = async {
                                let store = state::store(state)?;
                                services::runtime::blocking(move || {
                                        store
                                            .with(|db| {
                                                db.set_setting("response_language", &value)?;
                                                Ok(())
                                            })
                                    })
                                    .await?;
                                status.set("Язык ответов сохранён".into());
                                Ok(())
                            }
                                .await;
                            state::report(state, result);
                        });
                    },
                }
            }
            button {
                id: "auto-chat-title-toggle",
                r#type: "button",
                class: "preference-row preference-switch-row",
                role: "switch",
                "aria-checked": if *auto_chat_title.read() { "true" } else { "false" },
                "aria-label": tr("Автоназвание чата"),
                onclick: move |_| {
                    let enabled = !*auto_chat_title.peek();
                    auto_chat_title.set(enabled);
                    spawn(async move {
                        let result = async {
                            let store = state::store(state)?;
                            services::runtime::blocking(move || {
                                services::chat_title::set_enabled(&store, enabled)
                            })
                            .await?;
                            status.set(if enabled {
                                "Автоназвание чата включено".into()
                            } else {
                                "Автоназвание чата выключено".into()
                            });
                            Ok(())
                        }
                        .await;
                        state::report(state, result);
                    });
                },
                div {
                    class: "preference-heading",
                    span {
                        class: "preference-icon tone-ai",
                        icons::build_icon {
                            name: "edit_note",
                        }
                    }
                    span {
                        class: "catalog-copy",
                        strong {
                            {tr("Автоназвание чата")}
                        }
                        small {
                            {tr("Генерировать короткое название по первому сообщению в чате")}
                        }
                    }
                }
                span { class: "preference-switch-track", "aria-hidden": "true" }
            }
            {editor}
            h2 {
                class: "section-title",
                {tr("ИИ и Live")}
            }
            button {
                class: "settings-navigation-row",
                onclick: move |_| state::navigate(state, Screen::Memory),
                span {
                    class: "preference-icon tone-navigate",
                    icons::build_icon {
                        name: "psychology_outlined",
                    }
                }
                span {
                    class: "catalog-copy",
                    strong {
                        {tr("Память обо мне")}
                    }
                    small {
                        {tr("Сохранённые сведения, предпочтения и управление памятью")}
                    }
                }
                icons::build_icon {
                    name: "chevron_right",
                }
            }
            self::build_preference_card {
                icon: "memory",
                title: tr("Устройство вычислений"),
                description: tr("Авто выбирает GPU при достаточной памяти и переходит на CPU при нехватке или ошибке. История хранится отдельно в SQLCipher."),
                crate::app::shared::select::build_select {
                    id: "backend-choice",
                    label: tr("Ускорение ИИ"),
                    value: backend.read().clone(),
                    options: backends,
                    disabled: state.read().busy,
                    onchange: move |selected: String| {
                        backend.set(selected.clone());
                        spawn(async move {
                            let result = async {
                                let store = state::store(state)?;
                                services::runtime::blocking(move || {
                                        services::litert::unload()?;
                                        store
                                            .with(|db| {
                                                db.set_setting("llm_backend", &selected)?;
                                                Ok(())
                                            })
                                    })
                                    .await
                            }
                                .await;
                            state::report(state, result);
                        });
                    },
                }
            }
            self::build_preference_card {
                icon: "smart_toy_outlined",
                title: tr("Модель чата"),
                description: tr("Основная модель для обычных сообщений."),
                button {
                    class: "preference-select choice-trigger",
                    onclick: move |_| state::navigate(state, Screen::Model),
                    span {
                        if state.read().model.is_empty() {
                            {tr("Модель не выбрана")}
                        } else if state.read().model_local {
                            "{state.read().model}"
                        } else {
                            "API · {state.read().model}"
                        }
                    }
                    icons::build_icon {
                        name: "expand_more",
                    }
                }
            }
            self::build_preference_card {
                icon: "graphic_eq",
                title: tr("Модель Live"),
                description: tr("Для звонков и диктовки выберите установленную или подключённую модель с поддержкой аудио. Выбор применяется со следующего звонка."),
                crate::app::shared::select::build_select {
                    id:"live-model-choice",
                    label:tr("Модель Live"),
                    value:live_choice.read().clone(),
                    options:live_options.read().clone(),
                    disabled:*saving_live.read(),
                    onchange:move |selected:String|{
                        saving_live.set(true);
                        spawn(async move{
                            let result=async{
                                let store=state::store(state)?;
                                let choice=selected.clone();
                                services::runtime::blocking(move||store.with(|db|{db.set_setting("live_model",&choice)?;Ok(())})).await?;
                                live_choice.set(selected);
                                Ok(())
                            }.await;
                            saving_live.set(false);
                            state::report(state,result);
                        });
                    }
                }
            }
            self::build_preference_card {
                icon: "auto_awesome",
                title: tr("Питомцы"),
                description: tr("Выберите персонажа, добавьте свой атлас и настройте, где он будет жить."),
                {pets}
            }
            self::build_preference_card {
                icon: "record_voice_over",
                title: tr("Голос Live"),
                description: "Linux: базовый eSpeak NG. Дополнительно Piper с голосом Руслан (CC BY-NC-SA 4.0, некоммерческое использование). Android и Windows: локальный системный голос.",
                button {
                    class: "preference-select choice-trigger",
                    onclick: move |_| {
                        let token=services::speech::begin();
                        spawn(async move {
                            let result=services::speech::speak("Привет! Это проверка голоса Xopilot.".into(),token).await;
                            state::report(state,result);
                        });
                    },
                    {tr("Проверить голос")}
                }
                if cfg!(all(target_os="linux",feature="desktop")) {
                    div {
                        class:"row",
                        button {
                            class:"button",disabled:state.read().live_active,
                            onclick:move |_|{
                                let token=services::speech::begin_download();
                                spawn(async move {
                                    let result=services::speech::install_piper(token.clone()).await;
                                    if !token.is_cancelled(){state::report(state,result);}
                                });
                            },
                            {tr("Скачать и включить Piper · Руслан")}
                        }
                        button {class:"button",disabled:state.read().live_active,
                            onclick:move |_|state::report(state,services::speech::use_system_voice()),
                            {tr("Базовый голос")}
                        }
                    }
                    p {class:"notice",{tr("Piper: около 63 МБ для голоса, нативный движок около 26 МБ. Условия голоса: CC BY-NC-SA 4.0.")}}
                }
            }
        }
        if !memory_only {
            p { class: "notice", role: "status", "{status}" }
        }
    }
}

/// Собирает одинаковую строку параметра с заголовком и управляющим элементом.
#[component]
fn build_preference_card(
    icon: String,
    title: String,
    description: String,
    children: Element,
) -> Element {
    rsx! {
        section {
            class: "preference-card",
            div {
                class: "preference-heading",
                span {
                    class: "preference-icon tone-ai",
                    icons::build_icon {
                        name: icon,
                    }
                }
                span {
                    class: "catalog-copy",
                    strong {
                        "{title}"
                    }
                    small {
                        "{description}"
                    }
                }
            }
            {children}
        }
    }
}
