use crate::app::i18n::tr;
use crate::{
    app::{
        shared::progress,
        state::{AppState, SessionUsage},
    },
    services::generation::{
        LOCAL_CONTEXT_LIMIT, LOCAL_REPLY_LIMIT,
        metrics::{
            ContextTokens, Metrics, Rate, Totals,
            estimate_text,
        },
    },
    services::{self, api_chat, model_context},
};
use dioxus::prelude::*;

fn compact_limit(tokens: u64) -> String {
    let (unit, suffix) = match tokens {
        999_950_000.. => (1_000_000_000, "млрд"),
        999_950.. => (1_000_000, "млн"),
        1_000.. => (1_000, "тыс."),
        _ => return tokens.to_string(),
    };
    let tenths = (tokens as u128 * 10 + unit / 2) / unit;
    let prefix = if tenths * unit == tokens as u128 * 10 {
        ""
    } else {
        "≈"
    };
    if tenths.is_multiple_of(10) {
        format!("{prefix}{} {suffix}", tenths / 10)
    } else {
        format!(
            "{prefix}{},{} {suffix}",
            tenths / 10,
            tenths % 10
        )
    }
}

fn tokens_value(count: u64, exact: bool) -> String {
    if exact {
        count.to_string()
    } else {
        format!("≈{count}")
    }
}

fn grouped_tokens(count: u64) -> String {
    let digits = count.to_string();
    let mut grouped = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i != 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push('\u{202f}');
        }
        grouped.push(digit);
    }
    grouped
}

fn room_count(tokens: u64, exact: bool) -> String {
    let prefix = if exact { "" } else { "≈" };
    format!("{prefix}{}", grouped_tokens(tokens))
}

fn occupancy_label(ratio: f64) -> String {
    if ratio > 0.0 && ratio < 0.01 {
        "<1%".into()
    } else if ratio >= 1.0 {
        "100%".into()
    } else {
        format!(
            "{}%",
            ((ratio * 100.0).round() as u64).min(99)
        )
    }
}

fn seconds_value(seconds: f64) -> String {
    let unit = tr("с");
    let text = if seconds >= 10.0 {
        format!("{seconds:.0} {unit}")
    } else {
        format!("{seconds:.1} {unit}")
    };
    if unit == "s" {
        text
    } else {
        text.replace('.', ",")
    }
}

fn rate_value(per_second: f64, exact: bool) -> String {
    let unit = tr("ток/с");
    let mut value = format!("{per_second:.1}");
    if unit == "ток/с" {
        value = value.replace('.', ",");
    }
    if exact {
        format!("{value} {unit}")
    } else {
        format!("≈{value} {unit}")
    }
}

/// Строки раздела «Последний запрос»: суммы по всем вызовам модели внутри запроса.
fn request_row_texts(
    metrics: Metrics,
    totals: Totals,
) -> Vec<String> {
    let unit = tr("ток.");
    let mut rows = Vec::new();
    rows.push(format!(
        "{}: {} {unit}",
        tr("Вход"),
        tokens_value(totals.input, totals.exact_input)
    ));
    if totals.cached_input > 0
        || metrics.cached_input.is_some()
    {
        let pct = (u128::from(totals.cached_input) * 100)
            .checked_div(u128::from(totals.input))
            .map_or_else(String::new, |p| {
                format!(" ({p}%)")
            });
        rows.push(format!(
            "{}: {} {unit}{pct}",
            tr("Из кэша"),
            tokens_value(totals.cached_input, true)
        ));
    }
    let output_known =
        totals.output > 0 || metrics.output.is_some();
    if output_known {
        rows.push(format!(
            "{}: {} {unit}",
            tr("Ответ"),
            tokens_value(
                totals.output,
                totals.exact_output
            )
        ));
    } else {
        rows.push(tr("Ответ: нет данных о токенах").into());
    }
    rows.push(format!(
        "{}: {} {unit}",
        if output_known {
            tr("Всего")
        } else {
            tr("Учтено")
        },
        tokens_value(totals.total(), totals.exact())
    ));

    if totals.calls > 1 {
        rows.push(format!(
            "{}: {}",
            tr("Вызовов модели"),
            totals.calls
        ));
    }
    if let Some(rate) = metrics.rate {
        let (per_second, counted) = match rate {
            Rate::Provider(value) => (value, true),
            Rate::Observed {
                per_second,
                counted,
            } => (per_second, counted),
        };
        rows.push(format!(
            "{}: {}",
            if matches!(rate, Rate::Provider(_)) {
                tr("Скорость генерации")
            } else {
                tr("Скорость с учётом ожидания")
            },
            rate_value(per_second, counted)
        ));
    }
    if let Some(input_rate) = metrics.input_rate {
        rows.push(format!(
            "{}: {}",
            tr("Скорость обработки входа"),
            rate_value(input_rate, true)
        ));
    }
    let precision = match (
        totals.exact_input,
        totals.exact_output,
    ) {
        (true, true) => "точный подсчёт",
        (false, true) => {
            "вход — оценка по объёму текста (не токенизатор)"
        }
        (true, false) => {
            "ответ — оценка по объёму текста (не токенизатор)"
        }
        (false, false) => {
            "оценки по объёму текста, не токенизатор"
        }
    };
    if output_known {
        rows.push(format!(
            "{}: {}",
            tr("Точность"),
            tr(precision)
        ));
    }
    rows
}

fn paragraph_rows(rows: Vec<String>) -> Element {
    rsx! {
        for row in rows {
            p { "{row}" }
        }
    }
}

/// Строки раздела «Сессия чата»: накопленный расход по завершённым запросам.
fn session_row_texts(
    session: &SessionUsage,
    models: Option<String>,
) -> Vec<String> {
    let unit = tr("ток.");
    let mut rows = Vec::new();
    rows.push(format!(
        "{}: {} · {}: {}",
        tr("Запросов"),
        session.requests,
        tr("Вызовов модели"),
        session.calls
    ));
    rows.push(format!(
        "{}: {} · {}: {} · {}: {} {unit}",
        tr("Вход"),
        tokens_value(session.input, session.exact),
        tr("Ответ"),
        tokens_value(session.output, session.exact),
        tr("Всего"),
        tokens_value(session.total(), session.exact)
    ));
    if session.cached_input > 0 {
        let pct = (u128::from(session.cached_input) * 100)
            .checked_div(u128::from(session.input))
            .map_or_else(String::new, |p| {
                format!(" ({p}%)")
            });
        rows.push(format!(
            "{}: {} {unit}{pct}",
            tr("Из кэша за сессию"),
            tokens_value(session.cached_input, true)
        ));
    }
    if session.seconds > 0.0 {
        rows.push(format!(
            "{}: {}",
            tr("Время вызовов модели"),
            seconds_value(session.seconds)
        ));
    }
    if let Some(average) = session.average_rate() {
        rows.push(format!(
            "{}: {}",
            tr("В среднем за время вызовов"),
            rate_value(average, session.exact)
        ));
    }
    if let Some(models) = models {
        rows.push(format!(
            "{}: {models}",
            tr("По моделям")
        ));
    }
    if !session.exact {
        rows.push(
            tr("Точность: часть значений — оценка по объёму текста, не токенизатор")
                .into(),
        );
    }
    rows
}

fn session_model_line(
    session: &SessionUsage,
) -> Option<String> {
    let mut models: Vec<(&String, &u64)> =
        session.models.iter().collect();
    models.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let shown: Vec<String> = models
        .iter()
        .take(4)
        .map(|(model, tokens)| {
            format!("{model} — {tokens} {}", tr("ток."))
        })
        .collect();
    let rest = models.len().saturating_sub(4);
    (!shown.is_empty()).then(|| {
        if rest > 0 {
            format!(
                "{} {} {rest}",
                shown.join(", "),
                tr("и ещё")
            )
        } else {
            shown.join(", ")
        }
    })
}

struct ContextRoom {
    label: &'static str,
    tokens: u64,
}

fn context_room(
    max: u64,
    used: u64,
    input_only: bool,
    resident: bool,
    reserve: Option<u64>,
) -> ContextRoom {
    let free = max.saturating_sub(used);
    let (label, tokens) =
        match (input_only, resident, reserve) {
            (true, _, _) => ("Остаток входа", free),
            (_, true, _) => ("Свободно после ответа", free),
            (_, _, Some(reserve)) => (
                "Остаток входа после резерва",
                free.saturating_sub(reserve),
            ),
            _ => ("Свободно до ответа", free),
        };
    ContextRoom { label, tokens }
}

#[component]
pub(in crate::app::chat) fn ChatMetrics() -> Element {
    let state = use_context::<Signal<AppState>>();
    let model_key = use_memo(move || {
        let app = state.read();
        (
            app.session_revision,
            app.model_metadata_revision,
            app.model.clone(),
            app.model_local,
        )
    });
    let advertised = use_resource(move || {
        let key = model_key();
        let store = state.peek().store.clone();
        async move {
            let limit = if key.2.is_empty() || key.3 {
                None
            } else if let Some(store) = store {
                let cached = services::runtime::blocking(
                    move || {
                        api_chat::selected_context_cache(
                            &store,
                        )
                    },
                )
                .await;
                match cached {
                    Ok(Some(entry))
                        if entry.config.model == key.2 =>
                    {
                        let limit =
                            model_context::from_cache(
                                entry.input_token_limit,
                                entry.context_length,
                            );
                        services::runtime::background(
                            model_context::fetch(
                                entry.config,
                                limit,
                                entry.has_catalog,
                            ),
                        )
                        .await
                    }
                    _ => None,
                }
            } else {
                None
            };
            (key, limit)
        }
    });
    let advertised = advertised
        .read()
        .as_ref()
        .filter(|(key, _)| *key == model_key())
        .and_then(|(_, limit)| *limit);
    let app = state.read();
    if app.model.is_empty()
        || super::image_prompt::model(&app).is_some()
    {
        return rsx! {};
    }
    let last =
        app.last_generation.as_ref().filter(|last| {
            Some(last.chat) == app.active
                && last.model == app.model
                && last.local == app.model_local
        });
    let live = app
        .active_request
        .and_then(|id| app.live_tokens.get(&id).copied());
    let last_context = live
        .map(|(input, output)| {
            ContextTokens::EstimatedText(
                input.saturating_add(output),
            )
        })
        .or_else(|| {
            last.filter(|item| item.local)
                .map(|item| item.metrics.context)
        });
    let draft_tokens = estimate_text(&app.draft.text);
    let has_draft_extras =
        !app.draft.text.trim().is_empty()
            || !app.draft.files.is_empty()
            || app.draft.reply_to.is_some();
    let (session_used, exact, resident, label, description) =
        match last_context {
            Some(ContextTokens::Input(count)) => (
                count,
                !has_draft_extras && !app.busy,
                false,
                if has_draft_extras || app.busy {
                    "Сессия и черновик"
                } else {
                    "Вход для основного ответа"
                },
                if has_draft_extras || app.busy {
                    "Последний измеренный объём контекста от провайдера плюс оценка черновика."
                } else {
                    "Провайдер сообщил объём отправленного контекста, без ответа."
                },
            ),
            Some(ContextTokens::Resident {
                used, ..
            }) => (
                used,
                !has_draft_extras && !app.busy,
                true,
                if has_draft_extras || app.busy {
                    "Сессия и черновик"
                } else {
                    "Занято после ответа"
                },
                "Снимок LiteRT после последнего вызова; ответ уже входит в это число.",
            ),
            Some(ContextTokens::EstimatedText(count))
                if live.is_some() =>
            {
                (
                    count,
                    false,
                    false,
                    "Текущий вызов модели",
                    "Оценка входа и поступившего текста без медиатокенов.",
                )
            }
            Some(ContextTokens::EstimatedText(count)) => (
                count,
                false,
                false,
                if has_draft_extras || app.busy {
                    "Сессия и черновик"
                } else {
                    "Вход для основного ответа"
                },
                "Оценка текста на входе модели, без медиатокенов.",
            ),
            None => {
                let message_tokens = app
                    .messages
                    .iter()
                    .map(|message| {
                        estimate_text(&message.content)
                    })
                    .sum::<u64>();
                let has_content = !app.messages.is_empty()
                    || has_draft_extras;
                let system_tokens = if has_content {
                    let workspace_instructions = app
                        .workspace
                        .as_ref()
                        .map(|w| w.instructions.as_str())
                        .unwrap_or_default();
                    crate::services::api_chat::build_messages(
                        &[],
                        workspace_instructions,
                    )
                    .first()
                    .and_then(|message| message["content"].as_str())
                    .map(estimate_text)
                    .unwrap_or(0)
                } else {
                    0
                };
                (
                    system_tokens
                        .saturating_add(message_tokens),
                    false,
                    false,
                    "Чат и черновик",
                    "Оценка с учётом базового системного промпта (без вложений, памяти и сжатия истории).",
                )
            }
        };
    let used = session_used.saturating_add(draft_tokens);
    let input_only = matches!(
        advertised,
        Some(model_context::ContextLimit::Input(_))
    ) && !app.model_local;
    let (limit, limit_source) = if app.model_local {
        (Some(LOCAL_CONTEXT_LIMIT), "Настройка LiteRT")
    } else if let Some(metadata) = advertised {
        (Some(metadata.tokens()), metadata.label())
    } else {
        (
            last.and_then(|m| m.metrics.limit),
            "Данные последнего ответа API",
        )
    };
    let reserve =
        app.model_local.then_some(LOCAL_REPLY_LIMIT);
    let limit_title = if input_only {
        "Лимит входа (полное окно неизвестно)"
    } else {
        "Лимит контекста"
    };
    let compact_limit = |count| {
        let compact = compact_limit(count);
        if let Some((number, suffix)) =
            compact.split_once(' ')
            && crate::app::i18n::code() == "en"
        {
            format!(
                "{}{}",
                number.replace(',', "."),
                tr(suffix)
            )
        } else {
            compact
        }
    };
    let compact_used = compact_limit(used);
    let compact_used =
        if exact || compact_used.starts_with('≈') {
            compact_used
        } else {
            format!("≈{compact_used}")
        };
    let total_label = if let Some(max) = limit {
        format!("{compact_used} / {}", compact_limit(max))
    } else {
        format!("{compact_used} {}", tr("ток."))
    };
    let context_label = if let Some((input, output)) = live
    {
        let limit_text = limit
            .map(|max| format!(" / {}", compact_limit(max)))
            .unwrap_or_default();
        format!(
            "≈{} + {output}{limit_text} {}",
            grouped_tokens(
                input.saturating_add(draft_tokens)
            ),
            tr("ток.")
        )
    } else if draft_tokens > 0 {
        let draft_part = compact_limit(draft_tokens);
        let session_part = compact_limit(session_used);
        if let Some(max) = limit {
            format!(
                "{draft_part} + {session_part} / {}",
                compact_limit(max)
            )
        } else {
            format!(
                "{draft_part} + {session_part} {}",
                tr("ток.")
            )
        }
    } else {
        total_label.clone()
    };
    let occupancy = limit
        .filter(|max| *max > 0)
        .map(|max| used.min(max) as f64 / max as f64);
    let occupied = occupancy.map(occupancy_label);

    let room = limit.map(|max| {
        context_room(
            max, used, input_only, resident, reserve,
        )
    });
    let session = app
        .active
        .and_then(|chat| app.session_usage.get(&chat))
        .cloned()
        .filter(|session| {
            session.requests > 0
                || !session.models.is_empty()
        });
    let session_models =
        session.as_ref().and_then(session_model_line);
    let chat = app.active;
    let monitor = tr("Мониторинг токенов");
    let unit = tr("ток.");
    let label = tr(label);
    let limit_title = tr(limit_title);
    rsx! {
        details { key: "{chat:?}", class: "chat-generation-metrics themed-disclosure",
            summary {
                title: "{monitor} · {label}",
                "aria-label": "{monitor}: {label} · {context_label}",
                span { class: "chat-metric-caption", {tr("Токены")} }
                span { class: "chat-metric-count",
                    if context_label == total_label {
                        "{context_label}"
                    } else {
                        span { class: "chat-metric-breakdown", "{context_label}" }
                        span { class: "chat-metric-total", "{total_label}" }
                    }
                }
                if let Some(occupied) = occupied.as_ref() {
                    span { class: "chat-metric-percent", "{occupied}" }
                }
            }
            div { class: "chat-metric-detail",
                section { class: "chat-metric-section", "aria-label": tr("Контекст модели"),
                    strong { {tr("Контекст модели")} }
                    p { "{label}: {room_count(used, exact)} {unit}" }
                    if let Some(max) = limit {
                        p { class: "chat-metric-limit",
                            span { "{limit_title}: {grouped_tokens(max)} {unit}" }
                            if let Some(occupied) = occupied.as_ref() { span { "{occupied}" } }
                        }
                        if let Some(ratio) = occupancy {
                            progress::build_progress_bar { value: Some(ratio), label: tr("Использование лимита") }
                            if used > max { p { {tr("Сверх лимита")} ": {room_count(used - max, exact)} {unit}" } }
                        }
                    } else {
                        p { {tr("Лимит контекста неизвестен.")} }
                    }
                    if let Some(reserve) = reserve {
                        p { {tr("До")} " {grouped_tokens(reserve)} " {tr("ток. под ответ (лимит клиента).")} }
                        if let Some(max) = limit {
                            p { {tr("На вход при максимальном ответе: до")} " {grouped_tokens(max.saturating_sub(reserve))} {unit}" }
                        }
                    } else {
                        p { {tr("Клиент не задаёт резерв под ответ; его ограничивает сервер.")} }
                    }
                    if let Some(room) = room {
                        p { {tr(room.label)} ": {room_count(room.tokens, exact)} {unit}" }
                    }
                    p { class: "chat-metric-note", {tr(description)} }
                    if limit.is_some() { p { class: "chat-metric-note", {tr("Источник лимита")} ": " {tr(limit_source)} "." } }
                }
                section { class: "chat-metric-section", "aria-label": tr("Последний запрос"),
                    strong { {tr("Последний запрос")} }
                    if let Some(last) = last {
                        p { {tr("Время запроса")} ": {seconds_value(last.elapsed.as_secs_f64())}" }
                        if !last.local {
                            if let ContextTokens::Input(input) = last.metrics.context {
                                p { {tr("Вход для основного ответа")} ": {grouped_tokens(input)} {unit}" }
                            }
                            p { class: "chat-metric-note", {tr("Вход включает служебные инструкции и результаты инструментов. В заголовке после ответа показана оценка чата и черновика.")} }
                        }
                        {paragraph_rows(request_row_texts(last.metrics, last.totals))}
                        if last.totals.calls > 1 { p { class: "chat-metric-note", {tr("Токены суммируются по всем вызовам, включая подготовку дополнительных реплик.")} } }
                    } else {
                        p { {tr("Пока нет данных о завершённом запросе.")} }
                    }
                }
                section { class: "chat-metric-section", "aria-label": tr("Сессия чата"),
                    strong { {tr("Сессия чата")} }
                    if let Some(session) = session.as_ref() {
                        {paragraph_rows(session_row_texts(
                            session, session_models,
                        ))}
                    } else {
                        p { {tr("Пока нет завершённых запросов в этом чате.")} }
                    }
                }
            }
        }
        style { {include_str!("metrics.css")} }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        compact_limit, occupancy_label, rate_value,
        request_row_texts, seconds_value,
        session_row_texts, tokens_value,
    };
    use crate::app::state::SessionUsage;
    use crate::services::generation::metrics::{
        ContextTokens, Metrics, OutputTokens, Totals,
    };
    use std::time::Duration;

    #[test]
    fn occupancy_distinguishes_empty_almost_empty_and_full()
    {
        assert_eq!(occupancy_label(0.0), "0%");
        assert_eq!(occupancy_label(0.00012), "<1%");
        assert_eq!(occupancy_label(0.29), "29%");
        assert_eq!(occupancy_label(0.999), "99%");
        assert_eq!(occupancy_label(1.0), "100%");
    }

    #[test]
    fn context_limit_uses_compact_display_without_hiding_rounding()
     {
        for (tokens, label) in [
            (512, "512"),
            (1_000, "1 тыс."),
            (4_096, "≈4,1 тыс."),
            (100_000, "100 тыс."),
            (128_000, "128 тыс."),
            (999_950, "≈1 млн"),
            (1_000_000, "1 млн"),
            (1_048_576, "≈1 млн"),
            (1_500_000, "1,5 млн"),
        ] {
            assert_eq!(compact_limit(tokens), label);
        }
    }

    #[test]
    fn context_room_subtracts_only_the_applicable_reserve()
    {
        use super::{context_room, grouped_tokens};
        assert_eq!(
            grouped_tokens(1_000_000),
            "1\u{202f}000\u{202f}000"
        );
        assert_eq!(
            context_room(
                1_000_000, 120, false, false, None
            )
            .tokens,
            999_880
        );
        assert_eq!(
            context_room(
                1_000_000,
                120,
                false,
                false,
                Some(4_000)
            )
            .tokens,
            995_880
        );
        assert_eq!(
            context_room(
                1_000_000,
                120,
                true,
                false,
                Some(4_000)
            )
            .tokens,
            999_880
        );
        assert_eq!(
            context_room(
                4096,
                2400,
                false,
                true,
                Some(1024)
            )
            .tokens,
            1696
        );
        assert_eq!(
            context_room(
                4096,
                4000,
                false,
                false,
                Some(1024)
            )
            .tokens,
            0
        );
    }

    #[test]
    fn estimates_are_marked_and_exact_values_are_not() {
        assert_eq!(tokens_value(125, true), "125");
        assert_eq!(tokens_value(125, false), "≈125");
        assert_eq!(tokens_value(0, true), "0");
        assert_eq!(tokens_value(0, false), "≈0");
    }

    #[test]
    fn seconds_use_comma_decimal() {
        assert_eq!(seconds_value(0.0), "0,0 с");
        assert_eq!(seconds_value(4.26), "4,3 с");
        assert_eq!(seconds_value(9.96), "10,0 с");
        assert_eq!(seconds_value(10.0), "10 с");
        assert_eq!(seconds_value(42.4), "42 с");
    }

    #[test]
    fn rates_are_marked_like_tokens() {
        assert_eq!(rate_value(50.0, true), "50,0 ток/с");
        assert_eq!(rate_value(50.26, false), "≈50,3 ток/с");
    }

    fn metrics_for(
        context: ContextTokens,
        output: Option<OutputTokens>,
        elapsed: Option<Duration>,
    ) -> Metrics {
        Metrics {
            cached_input: None,
            context,
            limit: None,
            rate: None,
            output,
            elapsed,
            input_rate: None,
        }
    }

    fn accumulate(
        totals: &mut Totals,
        context: ContextTokens,
        output: Option<OutputTokens>,
        elapsed: Option<Duration>,
    ) {
        totals.accumulate(&metrics_for(
            context, output, elapsed,
        ));
    }

    #[test]
    fn request_rows_sum_all_model_calls_with_precision() {
        let mut totals = Totals::default();
        accumulate(
            &mut totals,
            ContextTokens::Input(100),
            Some(OutputTokens {
                tokens: 20,
                exact: true,
            }),
            Some(Duration::from_millis(500)),
        );
        accumulate(
            &mut totals,
            ContextTokens::Input(50),
            Some(OutputTokens {
                tokens: 10,
                exact: true,
            }),
            Some(Duration::from_millis(500)),
        );
        let rows = request_row_texts(
            metrics_for(
                ContextTokens::Input(50),
                Some(OutputTokens {
                    tokens: 10,
                    exact: true,
                }),
                None,
            ),
            totals,
        );
        assert!(rows.contains(&"Вход: 150 ток.".into()));
        assert!(rows.contains(&"Ответ: 30 ток.".into()));
        assert!(rows.contains(&"Всего: 180 ток.".into()));
        assert!(rows.contains(&"Вызовов модели: 2".into()));
        assert!(
            rows.contains(
                &"Точность: точный подсчёт".into()
            )
        );
    }

    #[test]
    fn request_rows_mark_estimates() {
        let mut totals = Totals::default();
        accumulate(
            &mut totals,
            ContextTokens::EstimatedText(80),
            Some(OutputTokens {
                tokens: 12,
                exact: false,
            }),
            Some(Duration::from_secs(2)),
        );
        let rows = request_row_texts(
            metrics_for(
                ContextTokens::EstimatedText(80),
                Some(OutputTokens {
                    tokens: 12,
                    exact: false,
                }),
                None,
            ),
            totals,
        );
        assert!(rows.contains(&"Вход: ≈80 ток.".into()));
        assert!(rows.contains(&"Ответ: ≈12 ток.".into()));
        assert!(rows.contains(
            &"Точность: оценки по объёму текста, не токенизатор".into()
        ));
    }

    #[test]
    fn session_rows_accumulate_and_mark_models() {
        let mut session = SessionUsage::default();
        for (input, output, calls) in
            [(100, 25, 2), (50, 15, 1)]
        {
            session.add(
                "models/gemma.gguf",
                Totals {
                    cached_input: 0,
                    input,
                    output,
                    calls,
                    seconds: 1.0,
                    exact_input: true,
                    exact_output: true,
                    present: true,
                },
            );
        }
        let models = super::session_model_line(&session);
        assert_eq!(
            models.as_deref(),
            Some("models/gemma.gguf — 190 ток.")
        );
        let rows = session_row_texts(&session, models);
        assert!(rows.contains(
            &"Запросов: 2 · Вызовов модели: 3".into()
        ));
        assert!(
            rows.contains(
                &"Вход: 150 · Ответ: 40 · Всего: 190 ток."
                    .into()
            )
        );
        assert!(rows.contains(
            &"Время вызовов модели: 2,0 с".into()
        ));
        assert!(
            rows.contains(
                &"В среднем за время вызовов: 20,0 ток/с"
                    .into()
            )
        );
        assert!(
            rows.contains(
                &"По моделям: models/gemma.gguf — 190 ток."
                    .into()
            )
        );
        assert!(
            !rows
                .iter()
                .any(|row| row.starts_with("Точность"))
        );
    }

    #[test]
    fn session_rows_mark_inexact_mix() {
        let session = SessionUsage {
            requests: 1,
            exact: false,
            ..Default::default()
        };
        let rows = session_row_texts(&session, None);
        assert!(
            rows.iter()
                .any(|row| row.starts_with("Точность"))
        );
    }
}
