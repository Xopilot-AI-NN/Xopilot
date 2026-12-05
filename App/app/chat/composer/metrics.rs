use crate::{
    app::state::AppState,
    services::generation::{
        LOCAL_CONTEXT_LIMIT,
        metrics::{ContextTokens, Rate, estimate_text},
    },
};
use dioxus::prelude::*;

#[component]
pub(super) fn ComposerMetrics() -> Element {
    let state = use_context::<Signal<AppState>>();
    let app = state.read();
    if app.model.is_empty() {
        return rsx! {};
    }
    let last = app
        .last_generation
        .as_ref()
        .filter(|last| {
            Some(last.chat) == app.active
                && last.model == app.model
                && last.local == app.model_local
        })
        .map(|last| last.metrics);
    let use_preview = last.is_none()
        || !app.draft.text.trim().is_empty()
        || !app.draft.files.is_empty()
        || app.draft.reply_to.is_some();
    let (context, description) = if use_preview {
        let count = app
            .messages
            .iter()
            .map(|message| estimate_text(&message.content))
            .sum::<u64>()
            + estimate_text(&app.draft.text);
        (
            ContextTokens::EstimatedText(count),
            "Оценка только текста чата и черновика: без вложений, цитат, инструкций и сжатия истории",
        )
    } else {
        let context = last.unwrap().context;
        let description = match context {
            ContextTokens::Input(_) => {
                "Входные токены последнего вызова модели, по данным провайдера; без ответа"
            }
            ContextTokens::Resident(_) => {
                "Токены в контексте LiteRT после последнего вызова модели, вместе с ответом"
            }
            ContextTokens::EstimatedText(_) => {
                "Оценка текста, переданного модели в последнем вызове: без медиатокенов и особенностей токенизатора"
            }
        };
        (context, description)
    };
    let used = match context {
        ContextTokens::Input(count) => {
            format!("Вход: {count}")
        }
        ContextTokens::Resident(count) => {
            format!("Контекст: {count}")
        }
        ContextTokens::EstimatedText(count) => {
            format!("Текст: ≈{count}")
        }
    };
    let limit = last
        .and_then(|m| m.limit)
        .or(app.model_local.then_some(LOCAL_CONTEXT_LIMIT));
    let (context_label, limit_description) =
        if let Some(limit) = limit {
            let label = if matches!(
                context,
                ContextTokens::EstimatedText(_)
            ) {
                format!("{used} ток. · лимит {limit}")
            } else {
                format!("{used} / {limit} ток.")
            };
            let source = if app.model_local {
                "Настроенный лимит LiteRT"
            } else {
                "Лимит по данным последнего ответа API"
            };
            (label, format!("{source}: {limit} токенов"))
        } else {
            (
                format!("{used} ток."),
                "Лимит контекстного окна неизвестен".into(),
            )
        };
    let context_title =
        format!("{description}. {limit_description}");
    let speed = last.and_then(|m| m.rate).map(|rate| {
        let (prefix, value, title) = match rate {
            Rate::Provider(value) => ("", value, "Скорость генерации последнего вызова, по данным провайдера"),
            Rate::Observed {per_second, counted: true} => ("≈", per_second, "Средняя скорость последнего вызова: токены ответа по данным провайдера за время запроса, включая ожидание"),
            Rate::Observed {per_second, counted: false} => ("≈", per_second, "Оценка средней скорости последнего вызова по видимому тексту ответа, включая ожидание генерации"),
        };
        let value = format!("{value:.1}").replace('.', ",");
        (format!("{prefix}{value} ток/с"), title)
    });
    let occupancy = limit
        .filter(|limit| *limit != 0)
        .and_then(|limit| match context {
            ContextTokens::Input(used)
            | ContextTokens::Resident(used) => {
                Some((used.min(limit), limit))
            }
            ContextTokens::EstimatedText(_) => None,
        });
    rsx! {
        style { {include_str!("metrics.css")} }
        details { class: "composer-generation-metrics themed-disclosure",
            summary {
                span { "{context_label}" }
                if let Some((label, _)) = speed.as_ref() {
                    span { class: "composer-metric-speed", "{label}" }
                }
            }
            div { class: "composer-metric-detail",
                strong { "Контекстное окно" }
                if let Some((used, max)) = occupancy {
                    crate::app::shared::progress::build_progress_bar {
                        value: Some(used as f64 / max as f64),
                        label: "Заполнение контекстного окна",
                    }
                }
                p { "{context_title}." }
                if let Some((_, explanation)) = speed {
                    p { "{explanation}." }
                }
            }
        }
    }
}
