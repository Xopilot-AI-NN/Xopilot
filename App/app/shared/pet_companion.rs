// Local interactions only. Free text never becomes a shell command or a chat request.
use super::{PetContext, Trick};
use dioxus::prelude::*;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Friend {
    affection: u8,
    fed: Option<Instant>,
    nickname: String,
    favorite: String,
    pub(super) reply: String,
    wins: u32,
    losses: u32,
}

enum Effect {
    None,
    Move(Trick),
    Remind(u64, String),
    Cancel,
}

impl Friend {
    fn mood(&self) -> &'static str {
        match self.affection {
            0..=9 => "Любопытство",
            10..=29 => "Радость",
            _ => "Доверие",
        }
    }

    pub(super) fn pat(&mut self) {
        self.affection =
            self.affection.saturating_add(2).min(100);
        self.reply = match self.affection {
            0..=9 => "Мур! Ещё чуть-чуть за ушком.",
            10..=29 => "Вот теперь день точно удался!",
            _ => "С тобой спокойно. Посижу рядом.",
        }
        .into();
    }

    fn answer(
        &mut self,
        input: &str,
        now: Instant,
    ) -> Effect {
        let text = input.trim();
        if text.chars().count() > 180
            || text.chars().any(char::is_control)
        {
            self.reply =
                "Напиши одну короткую фразу.".into();
            return Effect::None;
        }
        let lower = text.to_lowercase();
        let mut effect = Effect::None;
        self.reply = match lower.as_str() {
            "погладить" => {
                self.pat();
                return Effect::Move(Trick::Wake);
            }
            "печенье" | "покормить" | "дать печенье" => {
                if self.fed.is_some_and(|t| {
                    now.saturating_duration_since(t)
                        < Duration::from_secs(60)
                }) {
                    "Спасибо, я пока сыт!".into()
                } else {
                    self.fed = Some(now);
                    self.affection =
                        (self.affection + 5).min(100);
                    effect = Effect::Move(Trick::Dance);
                    "Хрум! Это было вкусно.".into()
                }
            }
            "танец" | "танцуй" => {
                effect = Effect::Move(Trick::Dance);
                "Лови ритм!".into()
            }
            "спать" => {
                effect = Effect::Move(Trick::Sleep);
                "Свернусь клубочком…".into()
            }
            "проснись" | "разбудить" => {
                effect = Effect::Move(Trick::Wake);
                "Выспался. Куда идём?".into()
            }
            "камень" | "ножницы" | "бумага" =>
            {
                let hands = ["камень", "бумага", "ножницы"];
                let player = hands
                    .iter()
                    .position(|h| *h == lower)
                    .unwrap();
                let mine = usize::from(
                    uuid::Uuid::new_v4().as_bytes()[0],
                ) % 3;
                let outcome = match (player + 3 - mine) % 3
                {
                    0 => "Ничья.",
                    1 => {
                        self.wins += 1;
                        "Твоя победа!"
                    }
                    _ => {
                        self.losses += 1;
                        "Я выиграл!"
                    }
                };
                format!(
                    "У меня {}. {outcome} Ты — {}, я — {}.",
                    hands[mine], self.wins, self.losses
                )
            }
            "отмена" => {
                effect = Effect::Cancel;
                "Таймер выключен.".into()
            }
            "привет" | "привет!" => {
                if self.nickname.is_empty() {
                    "Привет! Как тебя называть?".into()
                } else {
                    format!("Привет, {}!", self.nickname)
                }
            }
            "что я люблю?" if !self.favorite.is_empty() =>
            {
                format!("Ты любишь {}.", self.favorite)
            }
            _ => {
                let (verb, rest) = text
                    .split_once(' ')
                    .unwrap_or((text, ""));
                let rest = rest.trim();
                match verb.to_lowercase().as_str() {
                    "зови" if !rest.is_empty() && rest.chars().count() <= 32 => {
                        self.nickname = rest.into();
                        format!("Договорились, {rest}!")
                    }
                    "люблю" if !rest.is_empty() => {
                        self.favorite = rest.into();
                        "Запомнил до конца сеанса.".into()
                    }
                    "фокус" | "напомни" => {
                        let (minutes, task) = rest.split_once(' ').unwrap_or((rest,""));
                        let task = if verb.to_lowercase() == "фокус" {"Пора сделать перерыв!"} else {task.trim()};
                        if let Ok(n @ 1..=1440) = minutes.parse::<u64>() && !task.is_empty() {
                            effect = Effect::Remind(n, task.into());
                            String::new()
                        } else { "Пример — «напомни 15 размяться» или «фокус 25». От 1 до 1440 минут.".into() }
                    }
                    _ => "Попробуй «зови Саша», «люблю кофе», «что я люблю?», «танцуй» или «напомни 10 отдохнуть».".into(),
                }
            }
        };
        effect
    }
}

#[component]
pub(super) fn Companion(
    active: bool,
    shown: bool,
    id: Option<uuid::Uuid>,
    name: String,
) -> Element {
    let mut context = use_context::<PetContext>();
    let mut timer =
        use_signal(|| None::<(Instant, String, u64)>);
    let mut alarm = use_signal(String::new);
    let _clock = use_resource(move || {
        let current = timer.read().clone();
        async move {
            if let Some((end, message, _)) = current {
                tokio::time::sleep(
                    end.saturating_duration_since(
                        Instant::now(),
                    ),
                )
                .await;
                if timer
                    .peek()
                    .as_ref()
                    .is_some_and(|t| t.0 == end)
                {
                    timer.set(None);
                    alarm.set(message);
                    context.open.set(true);
                }
            }
        }
    });
    if !active || !(context.open)() {
        return rsx! {};
    }
    if !shown
        && alarm.read().is_empty()
        && timer.read().is_none()
    {
        return rsx! {};
    }
    rsx! {
        aside { class: "pet-companion", "aria-label": "Питомец",
            onkeydown: move |e| if e.key() == Key::Escape {
                e.stop_propagation();
                context.open.set(false);
                alarm.set(String::new());
            },
            header {
                strong { if shown { "{name}" } else { "Напоминание" } }
                button { class:"plain-icon", "aria-label":"Закрыть питомца", onclick: move |_| {
                    context.open.set(false);
                    alarm.set(String::new());
                },
                    crate::app::shared::icons::build_icon {name:"close"}
                }
            }
            if !alarm.read().is_empty() {
                p { role:"alert", "{alarm}" }
            }
            if let Some((_, task, minutes)) = timer.read().as_ref() {
                div { class:"pet-choices", small { "Таймер на {minutes} мин · {task} Оставь Xopilot открытым." }
                    button { onclick:move |_| {
                        timer.set(None);
                        alarm.set("Таймер выключен.".into());
                    }, "Отменить" }
                }
            }
            if shown {
                Conversation { key:"friend:{id:?}", id, timer, alarm }
            }
        }
    }
}

#[component]
fn Conversation(
    id: Option<uuid::Uuid>,
    mut timer: Signal<Option<(Instant, String, u64)>>,
    mut alarm: Signal<String>,
) -> Element {
    let mut context = use_context::<PetContext>();
    let mut text = use_signal(String::new);
    let mut submit = move |input: String| {
        if input.trim().is_empty() {
            return;
        }
        let now = Instant::now();
        let effect = context
            .friends
            .write()
            .entry(id)
            .or_default()
            .answer(&input, now);
        match effect {
            Effect::Move(action) => context.perform(action),
            Effect::Cancel => timer.set(None),
            Effect::Remind(minutes, message) => {
                timer.set(Some((
                    now + Duration::from_secs(minutes * 60),
                    message,
                    minutes,
                )));
            }
            Effect::None => {}
        }
        alarm.set(String::new());
    };
    let friends = context.friends.read();
    let default = Friend::default();
    let friend = friends.get(&id).unwrap_or(&default);
    rsx! {
        small { "{friend.mood()} · Привязанность {friend.affection}%" }
        p { role:"status",
            if friend.reply.is_empty() && timer.read().is_none() && alarm.read().is_empty() { "Привет! Можем поиграть или вместе поработать." }
            else { "{friend.reply}" }
        }
        div { class:"pet-choices",
            for label in ["Погладить", "Печенье", "Танец", "Спать", "Фокус 25"] {
                button { onclick:move |_| submit(label.into()), "{label}" }
            }
        }
        details {
            summary { "Камень, ножницы, бумага" }
            div { class:"pet-choices",
                for label in ["Камень", "Ножницы", "Бумага"] {
                    button { onclick:move |_| submit(label.into()), "{label}" }
                }
            }
        }
        form { onsubmit: move |e| {
            e.prevent_default();
            submit(text());
            text.set(String::new());
        },
            input { maxlength:"180", autocomplete:"off", "aria-label":"Сказать питомцу", placeholder:"Напомни 15 размяться",
                value:"{text}", oninput:move |e| text.set(e.value()) }
            button { r#type:"submit", class:"plain-icon", "aria-label":"Сказать",
                crate::app::shared::icons::build_icon { name:"send" }
            }
        }
        small { "Локальные команды · память до закрытия приложения" }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snacks_memory_and_timer_limits() {
        let mut f = Friend::default();
        let now = Instant::now();
        f.answer("Зови Алиса", now);
        f.answer("Привет!", now);
        assert!(f.reply.contains("Алиса"));
        f.answer("Печенье", now);
        f.answer("Печенье", now);
        assert_eq!(f.affection, 5);
        for _ in 0..100 {
            f.pat();
        }
        assert_eq!(f.affection, 100);
        for input in [
            "фокус 0",
            "фокус 1441",
            "напомни 1",
            "напомни 5 a\nb",
        ] {
            assert!(matches!(
                f.answer(input, now),
                Effect::None
            ));
        }
        assert!(
            matches!(f.answer("напомни 5 чай",now),Effect::Remind(5,s) if s=="чай")
        );
    }
}
