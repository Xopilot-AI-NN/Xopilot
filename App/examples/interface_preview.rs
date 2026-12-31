// Описание: Изолированный визуальный стенд. Не открывает пользовательскую базу и сеть.
// dx build --desktop -p xopilot --example interface_preview
// Бинарник принимает: empty, messages, history, drawer, settings, personalization, api, mobile, work-log-dark.
use advanced_xopilot::db::Database;
use dioxus::prelude::*;
use xopilot::{
    app::{
        main::build_window,
        shared::static_assets::build_static_assets,
        state::{AppState, Screen},
    },
    services::{
        chat_store, db::Store, task_history::Action,
    },
};

/// Запускает отдельный проверочный стенд без обращения к личной истории.
fn main() {
    let mobile =
        std::env::args().any(|s| s.starts_with("mobile"));
    dioxus::LaunchBuilder::desktop()
        .with_cfg(
            dioxus::desktop::Config::new()
                .with_menu(None)
                .with_window(
                dioxus::desktop::WindowBuilder::new()
                    .with_title("Xopilot · UI preview")
                    .with_inner_size(
                        dioxus::desktop::LogicalSize::new(
                            if mobile {
                                390.0
                            } else {
                                1000.0
                            },
                            720.0,
                        ),
                    )
                    .with_min_inner_size(
                        dioxus::desktop::LogicalSize::new(
                            320.0, 260.0,
                        ),
                    ),
            ),
        )
        .launch(preview);
}

/// Собирает изолированное состояние интерфейса для проверки.
#[component]
fn preview() -> Element {
    let scenario = use_hook(|| {
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "empty".into())
    });
    let scenario_for_state = scenario.clone();
    let _state = use_context_provider(move || {
        let store = Store::new(
            Database::open(":memory:", &"a".repeat(64))
                .unwrap(),
        );
        let work_log =
            scenario_for_state == "work-log-dark";
        let snapshot = store.with(|db| {
            let id = db.create_chat(if scenario_for_state == "messages" { "Знакомство с Xopilot" } else { "Новый чат" })?;
            if scenario_for_state == "history" {
                for n in 1..500 {
                    db.create_chat(&format!("History {n}"))?;
                }
                for n in 0..100 {
                    db.add_message_full(id, "user", &format!("Запрос {n}"), None, None, &[], None)?;
                    db.add_message_full(id, "ai", "**Результат**\n\n- Строка 1\n- Строка 2\n\n`README.md`", None, None, &[], None)?;
                }
            }
            if scenario_for_state == "messages" {
                db.add_message_full(id, "user", "Привет! Что ты умеешь?", None, None, &[], None)?;
                db.add_message_full(id, "ai", "**Zephyr**\n\nПриветствую! Я ваш ассистент в Xopilot.\n\nЧем я могу быть полезен сегодня? У вас есть конкретный вопрос, задача или тема, которую вы хотели бы обсудить?", None, None, &[], Some(1.4))?;
            }
            if work_log {
                db.add_message_full(id, "user", "Проверь структуру проекта и подготовь план улучшений.", None, None, &[], None)?;
                db.add_message_full(id, "ai", "Проверка завершена. План и результаты специалистов доступны в журнале работы.", None, None, &[], Some(5.4))?;
            }
            chat_store::load(db, Some(id))
        }).unwrap();
        let mut state = AppState {
            store: Some(store),
            ready: true,
            ..Default::default()
        };
        state.apply(snapshot);
        state.screen = match scenario_for_state.as_str() {
            "settings" | "personalization"
            | "mobile-settings" => Screen::Settings,
            "api" => Screen::Api,
            "models" => Screen::Model,
            "projects" => Screen::Workspaces,
            "canvas" => Screen::Canvas,
            "templates" => Screen::Templates,
            "chats" => Screen::Chats,
            _ => Screen::Chat,
        };
        state.sidebar = Some(Signal::new(
            scenario_for_state.ends_with("drawer"),
        ));
        if scenario_for_state == "dark" || work_log {
            state.theme = "dark".into();
        }
        if work_log {
            let request = state
                .messages
                .iter()
                .find(|message| message.role == "user")
                .unwrap()
                .id;
            state
                .action_history
                .insert(request, sample_actions());
        }
        Signal::new(state)
    });
    use_future(move || {
        let scenario = scenario.clone();
        async move {
            xopilot::services::runtime::background(async {
                tokio::time::sleep(
                    std::time::Duration::from_millis(1000),
                )
                .await
            })
            .await;
            if scenario == "history" {
                let result = document::eval(r#"
                    const until = async test => {
                        for (let frame = 0; frame < 180; frame++) {
                            await new Promise(requestAnimationFrame);
                            if (test()) return;
                        }
                        throw Error("Drawer update timed out");
                    };
                    const rows = () => document.querySelectorAll('.drawer .recent-chat').length;
                    // Sample the whole transition before scrolling or searching.
                    const layer = document.querySelector('.drawer-layer');
                    const sample = async open => {
                        const trigger = open ? '.navigation-rail [data-menu-trigger]' : '.drawer-scrim';
                        await new Promise(requestAnimationFrame);
                        const start = performance.now();
                        let last = start, firstFrame;
                        const gaps = [];
                        document.querySelector(trigger).click();
                        await until(() => {
                            const now = performance.now();
                            gaps.push(Math.round(now - last));
                            last = now;
                            if (layer.classList.contains('open') !== open) return false;
                            firstFrame ??= Math.round(now - start);
                            return now - start >= firstFrame + 260;
                        });
                        if (layer.inert === open) throw Error('Unexpected drawer inert state');
                        return {firstFrame, gaps};
                    };
                    const opening = await sample(true);
                    const closing = await sample(false);
                    const reopening = await sample(true);
                    // Interrupt a closing slide and verify that stale focus work cannot steal input.
                    document.querySelector('.drawer-scrim').click();
                    await until(() => layer.inert);
                    document.querySelector('.navigation-rail [data-menu-trigger]').click();
                    await until(() => !layer.inert && layer.contains(document.activeElement));
                    const initial = rows();
                    const list = document.querySelector('.drawer .recent-chats');
                    list.scrollTop = list.scrollHeight;
                    await until(() => rows() > initial);
                    const afterScroll = rows();
                    const field = document.querySelector('#drawer-chat-search');
                    field.value = 'History 1';
                    field.dispatchEvent(new Event('input', {bubbles:true}));
                    await until(() => rows() === initial);
                    field.value = 'History 100';
                    field.dispatchEvent(new Event('input', {bubbles:true}));
                    await until(() => rows() === 1 && list.textContent.includes('History 100'));
                    return {opening, closing, reopening, initial, afterScroll, matches: rows()};
                "#).await;
                println!("DRAWER_QA {result:?}");
            }
            if scenario == "personalization" {
                document::eval(
                    "document.querySelectorAll('.settings-navigation-row')[1]?.click();",
                );
                xopilot::services::runtime::background(async {
                    tokio::time::sleep(std::time::Duration::from_millis(350)).await
                })
                .await;
            }
            if scenario == "work-log-dark" {
                let result = document::eval(r#"
                    const log = document.querySelector('.chat-work-log');
                    if (!log) throw new Error('Ход работы не найден');
                    log.open = true;
                    log.querySelector('.team-card button[aria-expanded="false"]')?.click();
                    await new Promise(requestAnimationFrame);
                "#).await;
                if let Err(error) = result {
                    eprintln!("UI_QA_ERROR {error}");
                }
            }
            let metrics = document::eval(r#"
            await document.fonts.ready;
            const rect = selector => {
                const el = document.querySelector(selector);
                if (!el) return null;
                const r=el.getBoundingClientRect(), s=getComputedStyle(el);
                return {x:r.x,y:r.y,width:r.width,height:r.height,font:s.fontSize,background:s.backgroundColor,radius:s.borderRadius,display:s.display};
            };
            return {viewport:[innerWidth,innerHeight],rail:rect('.navigation-rail'),header:rect('.chat-header'),main:rect('.main'),composer:rect('.composer'),title:rect('.empty h1'),drawer:rect('.drawer'),dialog:rect('.dialog'),workLog:rect('.chat-work-log[open]'),teamDetails:rect('.team-card-details'),materialIcons:document.fonts.check('20px MaterialIcons'),horizontalOverflow:document.documentElement.scrollWidth>innerWidth};
        "#).await;
            match metrics {
                Ok(value) => println!("UI_QA {value}"),
                Err(error) => {
                    eprintln!("UI_QA_ERROR {error}")
                }
            };
        }
    });
    rsx! {
        build_window {}
        build_static_assets {}
    }
}

fn sample_actions() -> Vec<Action> {
    use serde_json::json;
    vec![
        Action {
            id: 1,
            tool: "adaptive_team_v1".into(),
            state: "completed".into(),
            output: json!({
                "summary": "Координатор · результаты проверены",
                "members": [
                    {"role": "Обзор структуры", "task": "Найти модули, которые отвечают за интерфейс и ввод.", "state": "completed", "detail": "Найдены компоненты чата и композера"},
                    {"role": "Проверка интерфейса", "task": "Проверить отступы карточек и перенос длинных строк.", "state": "completed", "detail": "Подготовлены рекомендации по вёрстке"}
                ]
            }),
            ..Default::default()
        },
        Action {
            id: 2,
            tool: "model_step_v1".into(),
            state: "completed".into(),
            output: json!({"result": "Разделяю проверку структуры проекта и визуальную проверку интерфейса."}),
            seconds: 2.2,
            ..Default::default()
        },
        Action {
            id: 3,
            tool: "list_project_files".into(),
            state: "completed".into(),
            arguments: json!({"_agent": "Специалист 1"}),
            output: json!({"ok": true, "files": ["App/app/chat/chat.rs", "App/app/tasks/action_card.rs"]}),
            seconds: 0.4,
            ..Default::default()
        },
    ]
}
