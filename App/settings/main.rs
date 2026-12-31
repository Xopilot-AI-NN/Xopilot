// Файл: App/settings/main.rs
// Описание: Домашняя страница и разделы настроек.
use crate::app::i18n::tr;
use crate::{
    app::{
        chat::chats,
        dialogs,
        shared::{dialog, icons},
        state::{self, AppState, Screen},
    },
    services::ui_session::{
        INTEGRATIONS_SETTINGS_SECTION,
        PRIVACY_SETTINGS_SECTION, STORAGE_SETTINGS_SECTION,
    },
    settings::{
        abaut, integrations, personalizations,
        storage_privacy,
    },
};
use dioxus::prelude::*;

#[derive(Clone, Copy)]
enum Destination {
    Section(usize),
    Screen(Screen),
}

struct Setting {
    destination: Destination,
    icon: &'static str,
    label: &'static str,
    description: &'static str,
    keywords: &'static str,
}

fn normalize_search(text: &str) -> String {
    text.to_lowercase().replace('ё', "е")
}

impl Setting {
    fn matches(&self, terms: &[&str]) -> bool {
        if terms.is_empty() {
            return true;
        }
        let text = normalize_search(&format!(
            "{} {} {} {} {}",
            self.label,
            self.description,
            self.keywords,
            crate::app::i18n::english(self.label),
            crate::app::i18n::english(self.description)
        ));
        terms.iter().all(|term| text.contains(term))
    }
}

// Номера разделов сохраняются в сессии и не зависят от порядка групп.
const GROUPS: &[(&str, &[Setting])] = &[
    (
        "Личное",
        &[
            Setting {
                destination: Destination::Section(0),
                icon: "person_outline",
                label: "Профиль и аккаунт",
                description: "Имя и статистика использования",
                keywords: "ник аватар почта вход регистрация удалить аккаунт",
            },
            Setting {
                destination: Destination::Section(1),
                icon: "tune",
                label: "Персонализация",
                description: "Тема, язык ответов, ускорение ИИ и голос Live",
                keywords: "оформление цвет шрифт озвучивание микрофон GPU CPU автоназвание название чат",
            },
        ],
    ),
    (
        "Модели и подключения",
        &[
            Setting {
                destination: Destination::Section(2),
                icon: "download_outlined",
                label: "Модели",
                description: "Выбор, загрузка и импорт локальных моделей",
                keywords: "Gemma веса инференс скачать",
            },
            Setting {
                destination: Destination::Screen(
                    Screen::Api,
                ),
                icon: "api",
                label: "Подключить API",
                description: if cfg!(target_os = "linux") {
                    "Claude Code, Codex, OpenRouter и другие провайдеры"
                } else {
                    "OneFast, Google AI Studio, OpenRouter или свой сервер"
                },
                keywords: "Gemini API-ключ адрес облако Ollama llama-server Claude Code Codex",
            },
            Setting {
                destination: Destination::Section(
                    INTEGRATIONS_SETTINGS_SECTION,
                ),
                icon: "hub_outlined",
                label: "Интеграции",
                description: "Подключения партнёров, модели и баланс",
                keywords: "OneFast облачные провайдеры интеграция",
            },
        ],
    ),
    (
        "Данные и память",
        &[
            Setting {
                destination: Destination::Section(
                    STORAGE_SETTINGS_SECTION,
                ),
                icon: "storage",
                label: "Хранилище",
                description: "Объём локальных данных, чаты и модели",
                keywords: "размер диск место файлы папка",
            },
            Setting {
                destination: Destination::Section(
                    PRIVACY_SETTINGS_SECTION,
                ),
                icon: "lock_outline",
                label: "Конфиденциальность",
                description: "Шифрование, память и передача данных",
                keywords: "приватность защита SQLCipher",
            },
            Setting {
                destination: Destination::Section(3),
                icon: "history",
                label: "История",
                description: "Просмотр, поиск и удаление чатов",
                keywords: "переписка сообщения история закладки",
            },
            Setting {
                destination: Destination::Screen(
                    Screen::Memory,
                ),
                icon: "psychology_outlined",
                label: "Память обо мне",
                description: "Инструкции и сохранённые сведения",
                keywords: "запомнить забыть персональные данные",
            },
        ],
    ),
    (
        "Приложение",
        &[
            Setting {
                destination: Destination::Section(4),
                icon: "system_update_outlined",
                label: "Обновления",
                description: "Проверка обновлений и список изменений",
                keywords: "версия релиз changelog",
            },
            Setting {
                destination: Destination::Section(5),
                icon: "info_outline",
                label: "О приложении",
                description: "Версия, описание и разработчик",
                keywords: "диагностика архив лицензия исходный код",
            },
        ],
    ),
];

/// Сохраняет единый размер и возврат между разделами настроек.
#[component]
pub fn build_settings_dialog() -> Element {
    let state = use_context::<Signal<AppState>>();
    let mut query = use_signal(String::new);
    let normalized = normalize_search(&query.read());
    let terms =
        normalized.split_whitespace().collect::<Vec<_>>();
    let groups = GROUPS
        .iter()
        .filter_map(|(heading, settings)| {
            let matches = settings
                .iter()
                .filter(|setting| setting.matches(&terms))
                .collect::<Vec<_>>();
            (!matches.is_empty())
                .then_some((*heading, matches))
        })
        .collect::<Vec<_>>();
    let section = state.read().settings_section;
    let selected = section.and_then(|index| {
        GROUPS
            .iter()
            .flat_map(|(_, settings)| settings.iter())
            .find(|setting| matches!(setting.destination, Destination::Section(id) if id == index))
            .map(|setting| (index, setting.label))
    });
    let title =
        selected.map_or("Настройки", |(_, label)| label);
    let back = selected.map(|_| {
        EventHandler::new(move |_| {
            state::select_settings_section(state, None)
        })
    });
    rsx! {
        dialog::build_dialog {
            title,
            variant: if matches!(selected, Some((0, _))) { "account" } else { "general" },
            settings: true,
            immediate: true,
            back,
            style { {include_str!("overview.css")} }
            if let Some((index, _)) = selected {
                match index {
                    0 => rsx! {
                        crate::settings::account::main::build_account_page {
                        }
                    },
                    1 => rsx! {
                        personalizations::main::build_personalizations {
                        }
                    },
                    2 => rsx! {
                        dialogs::build_model_catalog {
                        }
                    },
                    3 => rsx! {
                        chats::build_chats_dialog {
                        }
                    },
                    4 => rsx! {
                        crate::settings::updates::main::build_updates {
                        }
                    },
                    STORAGE_SETTINGS_SECTION => rsx! {
                        storage_privacy::build_storage {}
                    },
                    PRIVACY_SETTINGS_SECTION => rsx! {
                        storage_privacy::build_privacy {}
                    },
                    INTEGRATIONS_SETTINGS_SECTION => rsx! {
                        integrations::Integrations {}
                    },
                    _ => rsx! {
                        abaut::info::build_info {
                        }
                    },
                }
            } else {
                div {
                    class: "outlined-search settings-search",
                    role: "search",
                    "aria-label": tr("Поиск настроек"),
                    icons::build_icon { name: "search" }
                    input {
                        id: "settings-search-input",
                        "aria-label": tr("Поиск по настройкам"),
                        placeholder: tr("Поиск по настройкам"),
                        value: "{query}",
                        oninput: move |event| query.set(event.value()),
                        onkeydown: move |event| {
                            if event.key() == Key::Escape && !query.peek().is_empty() {
                                event.prevent_default();
                                event.stop_propagation();
                                query.set(String::new());
                            }
                        },
                    }
                    if !query.read().is_empty() {
                        button {
                            class: "plain-icon",
                            title: tr("Очистить поиск настроек"),
                            "aria-label": tr("Очистить поиск настроек"),
                            onclick: move |_| {
                                query.set(String::new());
                                document::eval("document.getElementById('settings-search-input')?.focus();");
                            },
                            icons::build_icon { name: "close" }
                        }
                    }
                }
                if groups.is_empty() {
                    p { class: "notice settings-search-empty", role: "status", {tr("Ничего не найдено. Попробуйте другое слово, например «модели» или «память».")} }
                }
                nav {
                    class: "settings-navigation settings-overview",
                    "aria-label": tr("Параметры приложения"),
                    for (heading, settings) in groups {
                        div {
                            key: "{heading}",
                            class: "settings-overview-group",
                            h2 { class: "section-title", {tr(heading)} }
                            div {
                                class: "settings-overview-card",
                                for setting in settings {
                                    button {
                                        key: "{setting.label}",
                                        r#type: "button",
                                        class: "settings-navigation-row",
                                        onclick: move |_| match setting.destination {
                                            Destination::Section(index) => state::select_settings_section(state, Some(index)),
                                            Destination::Screen(screen) => state::navigate(state, screen),
                                        },
                                        span {
                                            class: "settings-badge",
                                            icons::build_icon { name: setting.icon }
                                        }
                                        span {
                                            class: "settings-row-copy",
                                            strong { {tr(setting.label)} }
                                            small { {tr(setting.description)} }
                                        }
                                        icons::build_icon { name: "chevron_right" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search(text: &str) -> Vec<&'static str> {
        let query = normalize_search(text);
        let terms =
            query.split_whitespace().collect::<Vec<_>>();
        GROUPS
            .iter()
            .flat_map(|(_, settings)| settings.iter())
            .filter(|setting| setting.matches(&terms))
            .map(|setting| setting.label)
            .collect()
    }

    #[test]
    fn settings_search_uses_synonyms_and_normalizes_russian()
     {
        assert_eq!(
            search("  ПРИВАТНОСТЬ  SQLCipher"),
            ["Конфиденциальность"]
        );
        assert_eq!(search("диск"), ["Хранилище"]);
        assert!(search("приватность диск").is_empty());
        assert_eq!(
            search("сохраненные сведения"),
            ["Память обо мне"]
        );
        assert_eq!(search("Gemini"), ["Подключить API"]);
        assert!(search("несуществующий раздел").is_empty());
    }
}
