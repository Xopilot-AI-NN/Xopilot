// One-shot prompts belong to the signed-in window, not to a particular chat view.
use crate::app::{
    shared::icons,
    state::{self, AppState, TimerTarget},
};
use dioxus::prelude::*;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

const LIMIT: usize = 8;
struct Pending {
    id: uuid::Uuid,
    title: String,
    text: String,
    end: Instant,
    cancel: CancellationToken,
}

#[derive(Clone, Copy)]
pub(crate) struct Timers {
    editor: Signal<Option<(i64, String)>>,
    pending: Signal<Vec<Pending>>,
}

impl Timers {
    pub(crate) fn new() -> Self {
        Self {
            editor: Signal::new(None),
            pending: Signal::new(vec![]),
        }
    }

    pub(crate) fn open(
        mut self,
        chat: Option<i64>,
        text: String,
    ) {
        if let Some(id) = chat {
            self.editor.set(Some((id, text)));
        }
    }
}

fn delay(amount: &str, unit: u64) -> Option<Duration> {
    let seconds = amount
        .trim()
        .parse::<u64>()
        .ok()?
        .checked_mul(unit)?;
    (1..=604800)
        .contains(&seconds)
        .then(|| Duration::from_secs(seconds))
}

#[component]
pub(super) fn Badge() -> Element {
    let timers = use_context::<Timers>();
    let state = use_context::<Signal<AppState>>();
    let count = timers.pending.read().len();
    rsx! {
        style { {include_str!("timer.css")} }
        if count > 0 {
            button { class:"timer-badge", title:"Запланированные запросы", "aria-label":"Запланированные запросы",
                onclick: move |_| timers.open(state.peek().active,String::new()),
                icons::build_icon { name:"timer" }
                "{count}"
            }
        }
    }
}

#[component]
fn Remaining(end: Instant) -> Element {
    let mut now = use_signal(Instant::now);
    use_future(move || async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1))
                .await;
            now.set(Instant::now());
        }
    });
    let secs = end
        .saturating_duration_since(now())
        .as_secs_f64()
        .ceil() as u64;
    rsx! { strong { {format!("{:02}:{:02}:{:02}",secs/3600,secs/60%60,secs%60)} } }
}

#[component]
pub(crate) fn Host() -> Element {
    let mut timers = use_context::<Timers>();
    let mut state = use_context::<Signal<AppState>>();
    let mut amount = use_signal(|| "5".to_string());
    let mut unit = use_signal(|| 60u64);
    let mut error = use_signal(String::new);
    let Some((chat, text)) = timers.editor.read().clone()
    else {
        return rsx! {};
    };
    let app = state.read();
    let title = app
        .chats
        .iter()
        .find(|item| item.id == chat)
        .map(|item| item.title.clone())
        .unwrap_or_default();
    let mode = if app.agent.enabled {
        "Агент"
    } else {
        "Чат"
    };
    let permissions =
        app.agent.effective_approval_mode().label();
    let model = if app.model.is_empty() {
        "Модель не выбрана"
    } else {
        &app.model
    };
    let duration = delay(&amount.read(), unit());
    let items = timers.pending.read();
    let invalid = text.trim().is_empty()
        || text.chars().count() > 8000
        || duration.is_none()
        || items.len() >= LIMIT
        || app.active != Some(chat);
    let mut close = move || {
        timers.editor.set(None);
        error.set(String::new());
        document::eval(
            "document.getElementById('chat-tools-toggle')?.focus({preventScroll:true})",
        );
    };
    let chat_title = title.clone();
    let schedule = move |_: MouseEvent| {
        let Some(wait) = duration else { return };
        let Some((id, prompt)) =
            timers.editor.peek().clone()
        else {
            return;
        };
        if invalid
            || id != chat
            || timers.pending.peek().len() >= LIMIT
            || state.peek().active != Some(chat)
        {
            return;
        }
        let target =
            match TimerTarget::capture(&state.peek(), chat)
            {
                Ok(target) => target,
                Err(e) => {
                    error.set(e.to_string());
                    return;
                }
            };
        let id = uuid::Uuid::new_v4();
        let cancel = CancellationToken::new();
        let end = Instant::now() + wait;
        timers.pending.write().push(Pending {
            id,
            title: chat_title.clone(),
            text: prompt.clone(),
            end,
            cancel: cancel.clone(),
        });
        close();
        state.write().notice =
            Some("Запрос запланирован".into());
        spawn(async move {
            tokio::select! {
                biased;
                _ = cancel.cancelled()=>return,
                _ = tokio::time::sleep(end.saturating_duration_since(Instant::now()))=>{}
            }
            timers
                .pending
                .write()
                .retain(|item| item.id != id);
            let result =
                state::send_timed(state, target, prompt)
                    .await;
            state::report(state, result);
        });
    };
    rsx! {
        div { class:"modal-backdrop confirmation-backdrop", onclick:move |_| close(),
            section { class:"confirmation prompt-timer chat-edit-dialog", role:"dialog","aria-modal":"true","aria-label":"Таймер ИИ", tabindex:-1,
                onclick:move |e|e.stop_propagation(),
                onmounted:move |_| {document::eval(include_str!("../shared/dialog_focus.js"));},
                onkeydown:move |e| if e.key()==Key::Escape { e.stop_propagation(); close(); },
                header {
                    icons::build_icon { name:"timer" }
                    h2 { "Таймер ИИ" }
                    button { class:"plain-icon","aria-label":"Закрыть таймер", onclick:move |_| close(), icons::build_icon {name:"close"} }
                }
                if !items.is_empty() {
                    div { class:"timer-list",
                        for item in items.iter() {
                            div { key:"{item.id}", class:"timer-entry",
                                div { small { "{item.title}" } div { "{item.text}" } }
                                Remaining { end:item.end }
                                button { class:"plain-icon",title:"Отменить таймер","aria-label":"Отменить таймер",
                                    onclick:{
                                        let id = item.id;
                                        move |_| {
                                            timers.pending.write().retain(|job| {
                                                if job.id==id {job.cancel.cancel();false} else {true}
                                            });
                                        }
                                    },
                                    icons::build_icon {name:"close"}
                                }
                            }
                        }
                    }
                }
                label { r#for:"timer-prompt", "Запрос в чат «{title}»" }
                textarea { id:"timer-prompt", "data-dialog-focus":"", rows:4, maxlength:8000, value:"{text}", placeholder:"Например, составь сводку по этому чату",
                    oninput:move |e| {timers.editor.set(Some((chat,e.value())));error.set(String::new());}
                }
                div {class:"timer-delay",
                    label {r#for:"timer-amount","Через"}
                    input { id:"timer-amount", r#type:"number", min:1, max:604800/unit(), value:"{amount}",oninput:move |e|amount.set(e.value()) }
                    select { id:"timer-unit","aria-label":"Единица времени",value:"{unit}", onchange: move |e| if let Ok(n @ (1|60|3600|86400))=e.value().parse() {unit.set(n)},
                        for (value,label) in [(1,"секунд"),(60,"минут"),(3600,"часов"),(86400,"дней")]{
                            option {value:"{value}",selected:unit()==value,"{label}"}
                        }
                    }
                }
                small { "{model} · {mode} · {permissions}" }
                small { "Один запуск с историей чата и текущими разрешениями. Оставьте Xopilot открытым. Если чат занят в момент запуска, запрос отменится." }
                if duration.is_none() { small {role:"alert","Укажите целое число от 1 секунды до 7 дней."} }
                if items.len()>=LIMIT {small {role:"alert","Можно запланировать до 8 запросов."}}
                if text.chars().count()>8000 {small {role:"alert","Сократите запрос до 8000 символов."}}
                if !error.read().is_empty() {small {role:"alert","{error}"}}
                button { class:"button primary", disabled:invalid, onclick:schedule, "Запланировать" }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timer_delay_is_bounded() {
        assert_eq!(
            delay("1", 1),
            Some(Duration::from_secs(1))
        );
        assert_eq!(
            delay("7", 86400),
            Some(Duration::from_secs(604800))
        );
        for input in [
            "0",
            "-1",
            "",
            "1.5",
            "8",
            "18446744073709551615",
        ] {
            assert_eq!(delay(input, 86400), None);
        }
    }
}
