use crate::app::i18n::tr;
use crate::services::{
    code_blocks, runtime,
    snippet_runner::{self, Language, Request, Status},
};
use dioxus::prelude::*;
use tokio_util::sync::CancellationToken;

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

struct Execution {
    source: String,
    language: Language,
    inputs: Inputs,
    status: Status,
    text: String,
}

#[component]
pub(crate) fn Runner(
    code: String,
    label: String,
    onlanguage: Option<EventHandler<String>>,
) -> Element {
    let inputs = use_signal(Inputs::default);
    let mut token =
        use_signal(|| None::<CancellationToken>);
    let mut last = use_signal(|| None::<Execution>);
    use_drop(move || {
        if let Ok(value) = token.try_peek()
            && let Some(stop) = value.as_ref()
        {
            stop.cancel();
        }
    });
    let running = token.read().is_some();
    let language =
        Language::from_label(&label.to_ascii_lowercase());
    let oversized =
        code.len() > code_blocks::MAX_CODE_BYTES;
    let result = last.read();
    let stale = result.as_ref().is_some_and(|run| {
        Some(run.language) != language
            || run.source != code
            || run.inputs != *inputs.read()
    });
    rsx! {
        section {class:"snippet-runner", "aria-label":tr("Локальный запуск"),
            if let Some(select) = onlanguage {
                div { class:"snippet-history", role:"group", "aria-label":tr("Язык кода"),
                    for name in ["Rhai","Rust","Python","JavaScript","TypeScript"] {
                        button {r#type:"button",class:"button",disabled:running,
                            "aria-pressed": language==Language::from_label(&name.to_ascii_lowercase()),
                            onclick:move |_|select.call(name.to_ascii_lowercase()), "{name}"}
                    }
                }
            }
            if oversized {
                p {role:"alert",{tr("Код превышает 128 КиБ")}}
            } else if let Some(lang) = language {
                Parameters { inputs, language:lang, running }
                if running {
                    button {class:"button",onclick:move |_|if let Some(stop)=token.peek().as_ref(){stop.cancel();}, {tr("Остановить")}}
                    span {role:"status",{tr("Выполняется…")}}
                } else {
                    button {class:"button primary", disabled:code.trim().is_empty(),
                        onclick:move |_|{
                            if token.peek().is_some(){return;}
                            let cancellation=CancellationToken::new();
                            token.set(Some(cancellation.clone()));
                            let source=code.clone();
                            let params=inputs.peek().clone();
                            let request=Request {language:lang,code:source.clone(),args:params.arguments(),stdin:params.stdin.as_bytes().into()};
                            spawn(async move {
                                let (status,text)=match runtime::background(snippet_runner::run_streaming(request,cancellation,None)).await {
                                    Ok(output)=>(output.status,output.text),
                                    Err(error)=>(Status::Error,format!("{error:#}")),
                                };
                                last.set(Some(Execution {source,language:lang,inputs:params,status,text}));
                                token.set(None);
                            });
                        }, {tr("▶ Запустить")}
                    }
                    if let Some(run) = result.as_ref() {
                        div {class:"chat-code-result",role:"status",
                            strong {class:"chat-code-result-status",{tr(match run.status {
                                Status::Done=>"Завершено", Status::Stopped=>"Остановлено",
                                Status::Limit=>"Превышен лимит",Status::Error=>"Ошибка"
                            })}}
                            if stale {small {" · " {tr("результат предыдущей версии")}}}
                            if !run.text.is_empty() {pre {"{run.text}"}}
                        }
                    }
                }
            } else {
                p { {tr("Выберите язык для запуска")} }
            }
        }
    }
}
