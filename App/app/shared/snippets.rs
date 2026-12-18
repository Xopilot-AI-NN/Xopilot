use crate::{
    app::i18n::tr, services::snippet_runner::Language,
};
use dioxus::prelude::*;

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Inputs {
    pub args: String,
    pub stdin: String,
}

impl Inputs {
    pub fn arguments(&self) -> Vec<String> {
        self.args.lines().map(String::from).collect()
    }
}

#[component]
pub(crate) fn Parameters(
    mut inputs: Signal<Inputs>,
    language: Language,
    running: bool,
) -> Element {
    let hint = match language {
        Language::Rhai => "В коде доступны argv и stdin.",
        Language::Rust if cfg!(target_os = "android") => {
            "Subrust: fn main(), println! с i32 и строками. Без Cargo, ввода и библиотек."
        }
        Language::Python if cfg!(target_os = "android") => {
            "Monty: подмножество Python с argv и stdin. Без установки пакетов."
        }
        Language::JavaScript | Language::TypeScript
            if cfg!(target_os = "android") =>
        {
            "Zapcode: подмножество JS и TS с argv и stdin. Без Node.js и браузера."
        }
        _ => "Ввод передаётся при запуске программы.",
    };
    if language == Language::Rust
        && cfg!(target_os = "android")
    {
        return rsx! {p {class: "chat-code-hint", {tr(hint)}}};
    }
    let changed = !inputs.read().args.is_empty()
        || !inputs.read().stdin.is_empty();
    rsx! {
        details { class: "snippet-inputs themed-disclosure",
            summary {
                {tr("Параметры запуска")}
                if changed {span {class: "snippet-set", {tr("Заданы")} }}
            }
            p { class: "chat-code-hint", {tr(hint)} }
            div {class:"snippet-fields",
                label { {tr("Аргументы")}
                    textarea { rows:2, disabled:running, spellcheck:false,
                        placeholder: tr("Один аргумент на строку"),
                        value: "{inputs.read().args}",
                        oninput:move |event| inputs.write().args=event.value(),
                    }
                }
                label { "stdin"
                    textarea { rows:2, disabled:running, spellcheck:false,
                        placeholder: tr("Стандартный ввод"),
                        value: "{inputs.read().stdin}",
                        oninput:move |event| inputs.write().stdin=event.value(),
                    }
                }
            }
        }
    }
}
