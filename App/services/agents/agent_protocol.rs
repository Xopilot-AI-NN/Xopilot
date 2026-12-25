// Описание: Отделяем разговорный ответ от протокола, даже если модель добавила пояснение.
use super::agent::{Call, Reply};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;

/// Замечает заявления об изменениях: без успешного инструмента их нельзя выдавать за результат.
pub fn claims_change(text: &str) -> bool {
    let text = text.to_lowercase();
    let first = text
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_matches(['.', ',', ':', '!']);
    if [
        "создан",
        "создана",
        "создано",
        "созданы",
        "сохранён",
        "сохранен",
        "сохранена",
        "сохранено",
        "сохранены",
        "обновлён",
        "удалён",
        "запущен",
        "запущена",
        "запущено",
        "запущены",
        "открыт",
        "открыта",
        "открыто",
        "открыты",
        "выполнен",
        "выполнена",
        "выполнено",
        "выполнены",
    ]
    .contains(&first)
    {
        return true;
    }
    [
        "создаю",
        "создал",
        "успешно создан",
        "был создан",
        "была создана",
        "сохранил",
        "успешно сохран",
        "записал",
        "обновил",
        "удалил",
        "i created",
        "i have created",
        "i saved",
        "successfully created",
        "has been created",
        "i updated",
        "i deleted",
        "запускаю",
        "запустил",
        "запустила",
        "успешно запущ",
        "был запущ",
        "была запущ",
        "было запущ",
        "запущен",
        "запущена",
        "открываю",
        "открыл",
        "открыла",
        "успешно откры",
        "был открыт",
        "была открыта",
        "успешно выполн",
        "выполнил",
        "выполнила",
        "successfully launched",
        "i launched",
        "i opened",
        "successfully opened",
    ]
    .iter()
    .any(|phrase| {
        text.match_indices(phrase).any(|(offset, _)| {
            let before = &text[..offset];
            !before.ends_with("не ")
                && !before.ends_with("not ")
        })
    })
}

/// Находит только полные объекты управляющего протокола и не исполняет обрывки JSON.
fn embedded(text: &str) -> Result<Vec<Value>> {
    let mut values = Vec::new();
    let mut offset = 0;
    while let Some(relative) = text[offset..].find('{') {
        let start = offset + relative;
        let mut stream =
            serde_json::Deserializer::from_str(
                &text[start..],
            )
            .into_iter::<Value>();
        match stream.next() {
            Some(Ok(value)) => {
                offset = start + stream.byte_offset();
                if is_protocol(&value) {
                    values.push(value);
                    ensure!(
                        values.len() <= 4,
                        "Слишком много действий в ответе"
                    );
                }
            }
            _ => {
                let fragment = &text[start..];
                if [
                    "\"tool\"",
                    "\"tool_name\"",
                    "\"actions\"",
                    "\"final\"",
                ]
                .iter()
                .any(|key| fragment.contains(key))
                {
                    bail!(
                        "Незавершённое действие: нужен целый JSON"
                    );
                }
                offset = start + 1;
            }
        }
    }
    Ok(values)
}
/// Узнаёт формат управления, не принимая произвольные JSON-данные пользователя за команду.
fn is_protocol(value: &Value) -> bool {
    ["tool", "tool_name", "actions", "final"]
        .iter()
        .any(|key| value.get(key).is_some())
}
/// Убирает внешний маркер final, но не скрывает ошибочно вложенную команду.
fn clean_final(
    text: &str,
    bare_marker: bool,
) -> Result<String> {
    let text = text.trim();
    let prefixed = text.get(..6).is_some_and(|prefix| {
        prefix.eq_ignore_ascii_case("final:")
            || (bare_marker
                && prefix.eq_ignore_ascii_case("final "))
    });
    let mut text =
        if prefixed { text[6..].trim() } else { text };
    if prefixed && text.starts_with("[]") {
        text = text[2..].trim();
    }
    ensure!(
        !text.is_empty()
            && !text.eq_ignore_ascii_case("final"),
        "Финальный ответ пуст"
    );
    ensure!(
        embedded(text)?.is_empty(),
        "В final попало действие: верни его отдельным tool/arguments, затем дай обычный ответ"
    );
    Ok(text.into())
}

/// Ограниченный разбор Gemma function-call синтаксиса.
struct FunctionCallParser<'a> {
    input: &'a str,
    offset: usize,
}

impl<'a> FunctionCallParser<'a> {
    fn new(input: &'a str) -> Self {
        Self { input, offset: 0 }
    }
    fn rest(&self) -> &'a str {
        &self.input[self.offset..]
    }

    fn whitespace(&mut self) {
        while let Some(ch) = self.rest().chars().next() {
            if !ch.is_whitespace() {
                break;
            }
            self.offset += ch.len_utf8();
        }
    }

    fn consume(&mut self, expected: char) -> Result<()> {
        self.whitespace();
        ensure!(
            self.rest().starts_with(expected),
            "Ожидался символ {expected}"
        );
        self.offset += expected.len_utf8();
        Ok(())
    }

    fn consume_word(
        &mut self,
        expected: &str,
    ) -> Result<()> {
        self.whitespace();
        ensure!(
            self.rest().starts_with(expected),
            "Ожидался маркер {expected}"
        );
        self.offset += expected.len();
        Ok(())
    }

    fn identifier(&mut self) -> Result<String> {
        self.whitespace();
        let start = self.offset;
        while let Some(ch) = self.rest().chars().next() {
            if !(ch.is_ascii_alphanumeric() || ch == '_') {
                break;
            }
            self.offset += ch.len_utf8();
        }
        ensure!(
            self.offset > start,
            "Ожидалось имя поля или инструмента"
        );
        Ok(self.input[start..self.offset].to_owned())
    }

    fn string(&mut self) -> Result<String> {
        self.whitespace();
        const GEMMA_STRING: &str = r#"<|"|>"#;
        if self.rest().starts_with(GEMMA_STRING) {
            self.offset += GEMMA_STRING.len();
            let end = self.rest().find(GEMMA_STRING)
                .context("Оборванная строка Gemma в вызове инструмента")?;
            let value = self.rest()[..end].to_owned();
            self.offset += end + GEMMA_STRING.len();
            return Ok(value);
        }
        ensure!(
            self.rest().starts_with('"'),
            "Ожидалась строка"
        );
        let mut stream =
            serde_json::Deserializer::from_str(self.rest())
                .into_iter::<String>();
        let value = stream.next().context(
            "Оборванная строка в вызове инструмента",
        )??;
        self.offset += stream.byte_offset();
        Ok(value)
    }

    fn value(&mut self, depth: usize) -> Result<Value> {
        ensure!(
            depth <= 16,
            "Слишком глубокие аргументы инструмента"
        );
        self.whitespace();
        if self.rest().starts_with('"')
            || self.rest().starts_with(r#"<|"|>"#)
        {
            return Ok(Value::String(self.string()?));
        }
        if self.rest().starts_with('{') {
            self.offset += 1;
            let mut object = serde_json::Map::new();
            self.whitespace();
            if self.rest().starts_with('}') {
                self.offset += 1;
                return Ok(Value::Object(object));
            }
            loop {
                self.whitespace();
                let key = if self.rest().starts_with('"') {
                    self.string()?
                } else {
                    self.identifier()?
                };
                ensure!(
                    !object.contains_key(&key),
                    "Повторяющийся ключ {key}"
                );
                self.consume(':')?;
                object.insert(key, self.value(depth + 1)?);
                self.whitespace();
                if self.rest().starts_with('}') {
                    self.offset += 1;
                    break;
                }
                self.consume(',')?;
            }
            return Ok(Value::Object(object));
        }
        if self.rest().starts_with('[') {
            self.offset += 1;
            let mut values = Vec::new();
            self.whitespace();
            if self.rest().starts_with(']') {
                self.offset += 1;
                return Ok(Value::Array(values));
            }
            loop {
                ensure!(
                    values.len() < 50,
                    "Слишком много элементов массива"
                );
                values.push(self.value(depth + 1)?);
                self.whitespace();
                if self.rest().starts_with(']') {
                    self.offset += 1;
                    break;
                }
                self.consume(',')?;
            }
            return Ok(Value::Array(values));
        }
        for (literal, value) in [
            ("true", Value::Bool(true)),
            ("false", Value::Bool(false)),
            ("null", Value::Null),
        ] {
            if self.rest().starts_with(literal) {
                self.offset += literal.len();
                return Ok(value);
            }
        }
        let start = self.offset;
        while let Some(ch) = self.rest().chars().next() {
            if !(ch.is_ascii_digit()
                || matches!(
                    ch,
                    '-' | '+' | '.' | 'e' | 'E'
                ))
            {
                break;
            }
            self.offset += ch.len_utf8();
        }
        ensure!(
            self.offset > start,
            "Недопустимое значение аргумента"
        );
        let number: serde_json::Number = self.input
            [start..self.offset]
            .parse()
            .context("Некорректное числовое значение")?;
        Ok(Value::Number(number))
    }

    fn call(mut self) -> Result<Call> {
        self.consume_word("call:")?;
        let tool = self.identifier()?;
        let arguments = self.value(0)?;
        ensure!(
            arguments.is_object(),
            "Аргументы Gemma должны быть объектом"
        );
        self.whitespace();
        ensure!(
            self.rest().is_empty(),
            "Лишний текст после вызова инструмента"
        );
        Ok(Call { tool, arguments })
    }
}

fn parse_gemma_function_call(text: &str) -> Result<Reply> {
    ensure!(
        text.len() <= 64 * 1024,
        "Вызов инструмента превышает лимит 64 КБ"
    );
    let mut rest = text.trim();
    let mut calls = Vec::new();
    let open = "<|tool_call>";
    let closers = [
        "<tool_call|>",
        "</|tool_call>",
        "<|tool_call_end|>",
        "<|tool_response>",
        "<|im_end|>",
        "<|end_of_task|>",
    ];
    while let Some(pos) = rest.find(open) {
        ensure!(
            pos == 0
                || rest[..pos].trim().is_empty()
                || calls.is_empty(),
            "Лишний текст между вызовами инструментов"
        );
        let after_open =
            rest[pos + open.len()..].trim_start();
        let next_open = after_open.find(open);
        let close_match = closers
            .iter()
            .filter_map(|marker| {
                after_open
                    .find(marker)
                    .map(|idx| (idx, marker.len()))
            })
            .filter(|(idx, _)| {
                next_open.is_none_or(|no| *idx < no)
            })
            .min_by_key(|(idx, _)| *idx);
        let (body, trailing) =
            if let Some((idx, len)) = close_match {
                (
                    &after_open[..idx],
                    after_open[idx + len..].trim(),
                )
            } else if let Some(no) = next_open {
                (&after_open[..no], after_open[no..].trim())
            } else {
                (after_open, "")
            };
        calls.push(
            FunctionCallParser::new(body.trim()).call()?,
        );
        ensure!(
            calls.len() <= 4,
            "В пакете должно быть от 1 до 4 действий"
        );
        if trailing.is_empty() {
            break;
        }
        let mut cleaned = trailing;
        for marker in [
            "<|tool_response>",
            "<|im_end|>",
            "<|end_of_task|>",
        ] {
            if let Some(after) =
                cleaned.strip_prefix(marker)
            {
                cleaned = after.trim();
            }
        }
        if cleaned.is_empty() {
            break;
        }
        ensure!(
            cleaned.starts_with(open),
            "Лишний текст после вызова инструмента"
        );
        rest = cleaned;
    }
    ensure!(
        !calls.is_empty(),
        "Нет маркера Gemma tool call"
    );
    Ok(Reply::Calls(calls))
}

/// Нормализует OpenAI-совместимые форматы вызова ({name, arguments}, {function:{name,arguments}}).
fn parse_call_value(mut value: Value) -> Result<Call> {
    let selectors =
        ["function", "name", "tool", "tool_name"];
    ensure!(
        selectors
            .iter()
            .filter(|key| value.get(**key).is_some())
            .count()
            == 1
            && value.get("final").is_none()
            && value.get("actions").is_none(),
        "Укажите одно действие"
    );
    if let Some(function) = value.get("function") {
        ensure!(
            value.get("arguments").is_none()
                && function["name"].is_string(),
            "Некорректный вызов function"
        );
        value = function.clone();
    }
    let obj = value
        .as_object_mut()
        .context("Ожидается объект вызова")?;
    if let Some(name) = obj.remove("name") {
        ensure!(
            !obj.contains_key("tool"),
            "Неоднозначное имя инструмента"
        );
        obj.insert("tool".into(), name);
    }
    if obj.get("type").and_then(Value::as_str)
        == Some("tool_use")
    {
        ensure!(
            !obj.contains_key("arguments"),
            "Укажите только input для tool_use"
        );
        let input =
            obj.remove("input").context("Нужен input")?;
        obj.insert("arguments".into(), input);
    }
    let args = obj
        .entry("arguments")
        .or_insert_with(|| serde_json::json!({}));
    if let Value::String(raw) = args {
        *args = serde_json::from_str(raw)
            .context("Нужен корректный JSON в arguments")?;
    }
    ensure!(
        args.is_object(),
        "arguments должен быть объектом"
    );
    Ok(serde_json::from_value::<Call>(value)?)
}

/// Разбирает ответы с пояснением перед JSON; смешанный или оборванный пакет отклоняется целиком.
pub fn parse(text: &str) -> Result<Reply> {
    let text = text.trim();
    if text.contains("<|tool_call>") {
        return parse_gemma_function_call(text);
    }
    let text = text
        .strip_prefix("```json")
        .or_else(|| text.strip_prefix("```xopilot"))
        .or_else(|| text.strip_prefix("```"))
        .and_then(|s| s.trim().strip_suffix("```"))
        .or_else(|| {
            let start = text
                .find("```json\n")
                .or_else(|| text.find("```json\r\n"))
                .or_else(|| text.find("```xopilot\n"))
                .or_else(|| text.find("```xopilot\r\n"))?;
            let after_open = text[start..].find('\n')?;
            let inner = &text[start + after_open + 1..];
            let end = inner.find("```")?;
            Some(inner[..end].trim())
        })
        .unwrap_or(text)
        .trim();
    let values = if text.starts_with('{') {
        serde_json::Deserializer::from_str(text)
            .into_iter::<Value>()
            .take(5)
            .collect::<std::result::Result<Vec<_>, _>>()
            .context(
                "Модель вернула незавершённое действие",
            )?
    } else {
        embedded(text)?
    };
    if values.is_empty() {
        return Ok(Reply::Final(clean_final(text, true)?));
    }
    ensure!(
        values.len() <= 4,
        "В ответе слишком много объектов"
    );
    if values.len() == 1 && values[0].get("final").is_some()
    {
        ensure!(
            values[0].get("tool").is_none()
                && values[0].get("tool_name").is_none()
                && values[0].get("name").is_none()
                && values[0].get("function").is_none()
                && values[0].get("actions").is_none(),
            "Нельзя смешивать ответ с действием"
        );
        return Ok(Reply::Final(clean_final(
            values[0]["final"].as_str().context(
                "final должен быть обычным текстом",
            )?,
            false,
        )?));
    }
    let mut calls = Vec::new();
    for value in values {
        ensure!(
            value.get("final").is_none(),
            "Нельзя смешивать final с действиями"
        );
        if let Some(actions) = value.get("actions") {
            let valid_keys =
                value.as_object().is_some_and(|o| {
                    o.keys().all(|k| {
                        k == "actions"
                            || (k == "message"
                                && o.get("message")
                                    .is_some_and(
                                        Value::is_string,
                                    ))
                    })
                });
            ensure!(
                valid_keys,
                "Не смешивайте actions с другими полями"
            );
            let packet: Vec<Value> =
                serde_json::from_value(actions.clone())?;
            ensure!(
                !packet.is_empty(),
                "Пакет действий пуст"
            );
            for item in packet {
                calls.push(parse_call_value(item)?);
            }
        } else {
            calls.push(parse_call_value(value)?);
        }
    }
    ensure!(
        !calls.is_empty() && calls.len() <= 4,
        "В пакете должно быть от 1 до 4 действий"
    );
    Ok(Reply::Calls(calls))
}

/// Извлекает необязательный промежуточный комментарий модели (`"message"`) из пакета вызова инструмента.
pub fn extract_note(text: &str) -> Option<String> {
    let text = text.trim();
    let unwrapped = text
        .strip_prefix("```json")
        .or_else(|| text.strip_prefix("```xopilot"))
        .or_else(|| text.strip_prefix("```"))
        .and_then(|s| s.trim().strip_suffix("```"))
        .or_else(|| {
            let start = text
                .find("```json\n")
                .or_else(|| text.find("```json\r\n"))
                .or_else(|| text.find("```xopilot\n"))
                .or_else(|| text.find("```xopilot\r\n"))?;
            let after_open = text[start..].find('\n')?;
            let inner = &text[start + after_open + 1..];
            let end = inner.find("```")?;
            Some(inner[..end].trim())
        })
        .unwrap_or(text)
        .trim();
    let values = if unwrapped.starts_with('{') {
        serde_json::Deserializer::from_str(unwrapped)
            .into_iter::<Value>()
            .take(5)
            .collect::<std::result::Result<Vec<_>, _>>()
            .ok()?
    } else {
        embedded(unwrapped).ok()?
    };
    for value in values {
        if let Some(note) = value
            .get("message")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(note.to_owned());
        }
    }
    None
}
#[cfg(test)]
mod tests {
    #[test]
    fn canvas_tool_use_and_invalid_arguments() {
        assert!(
            matches!(super::parse(r#"{"type":"tool_use","name":"create_canvas","input":{"content":"Статья"}}"#).unwrap(),super::Reply::Calls(c) if c[0].arguments["content"]=="Статья")
        );
        for raw in [
            r#"{"function":{"name":"create_canvas","arguments":"{"}}"#,
            r#"{"tool":"create_canvas","arguments":[]}"#,
            r#"{"actions":[{"tool":"read_canvas"}],"tool":"create_canvas"}"#,
        ] {
            assert!(super::parse(raw).is_err());
        }
    }

    /// Gemma использует tool_name: вызов остаётся тем же Call и проходит обычные разрешения.
    #[test]
    fn native_tool_name_is_normalized_without_ambiguous_commands()
     {
        let parsed=super::parse("Использую инструмент. {\"tool_name\":\"list_canvases\",\"arguments\":{}}").unwrap();
        assert!(
            matches!(parsed,super::Reply::Calls(calls) if calls.len()==1 && calls[0].tool=="list_canvases")
        );
        assert!(super::parse("{\"tool\":\"read_canvas\",\"tool_name\":\"write_project_file\",\"arguments\":{}}").is_err());
        assert!(super::parse("{\"final\":\"Готово\",\"tool_name\":\"list_canvases\"}").is_err());
        assert!(
            super::parse("Ответ. {\"tool_name\":").is_err()
        );
    }

    #[test]
    fn parses_gemma_native_function_call_with_nested_memory_items()
     {
        let reply = super::parse(
            r#"<|tool_call>call:save_memory_batch{items:[{category:<|"|>preferences<|"|>,text:<|"|>Предпочитает русский язык общения, краткие ответы.<|"|>},{category:<|"|>work<|"|>,text:<|"|>Разрабатывает Xopilot на Rust.<|"|>}] }<tool_call|>"#,
        ).unwrap();
        assert!(matches!(
            reply,
            super::Reply::Calls(calls)
                if calls.len() == 1
                    && calls[0].tool == "save_memory_batch"
                    && calls[0].arguments["items"][0]["category"] == "preferences"
                    && calls[0].arguments["items"][1]["text"] == "Разрабатывает Xopilot на Rust."
        ));
    }

    #[test]
    fn parses_gemma_documented_tool_call_with_response_stop_token()
     {
        let reply = super::parse(
            r#"<|tool_call>call:get_current_temperature{location:<|"|>Tokyo, JP<|"|>}<tool_call|><|tool_response>"#,
        ).unwrap();
        assert!(matches!(
            reply,
            super::Reply::Calls(calls)
                if calls.len() == 1
                    && calls[0].tool == "get_current_temperature"
                    && calls[0].arguments["location"] == "Tokyo, JP"
        ));
    }

    #[test]
    fn gemma_function_call_rejects_malformed_or_ambiguous_arguments()
     {
        assert!(super::parse(
            r#"<|tool_call>call:save_memory_batch{items:[{text:<|"|>missing category<|"|>}] }<tool_call|>"#
        ).is_ok());
        assert!(super::parse(
            r#"<|tool_call>call:save_memory_batch{items:[{text:<|"|>x<|"|>,text:<|"|>y<|"|>}] }<tool_call|>"#
        ).is_err());
        assert!(super::parse(
            r#"<|tool_call>call:save_memory_batch{items:[{text:<|"|>unterminated}] }<tool_call|>"#
        ).is_err());
        assert!(super::parse(
            r#"<|tool_call>call:save_memory_batch{items:[{text:<|"|>x<|"|>}] }<tool_call|> extra"#
        ).is_err());
    }

    /// Отличает обещание выполнить действие от описания отсутствующих документов.
    #[test]
    fn change_claim_requires_receipt() {
        assert!(super::claims_change(
            "Создаю Canvas с названием «Привет!»"
        ));
        assert!(super::claims_change("Я создал документ."));
        assert!(super::claims_change(
            "Создан новый канвас."
        ));
        assert!(!super::claims_change(
            "У вас пока нет созданных канвасов."
        ));
        assert!(!super::claims_change(
            "Какое содержимое добавить?"
        ));
        assert!(!super::claims_change(
            "Я не создал документ."
        ));
        assert!(!super::claims_change(
            "Создание документа доступно через Canvas."
        ));
        assert!(super::claims_change(
            "OBS успешно запущен."
        ));
        assert!(super::claims_change("Telegram запущен."));
        assert!(!super::claims_change(
            "Сервер не запущен."
        ));
        assert!(!super::claims_change(
            "Я не запускал OBS."
        ));
    }
    /// Пояснение перед командой не превращает команду в показанный пользователю текст.
    #[test]
    fn prose_and_final_markers_do_not_leak_protocol() {
        assert!(matches!(
            super::parse(
                "Для проверки использую инструмент.\n{\"tool\":\"list_canvases\",\"arguments\":{}}"
            )
            .unwrap(),
            super::Reply::Calls(_)
        ));
        assert!(
            matches!(super::parse("final: [] Канвасов пока нет.").unwrap(),super::Reply::Final(text) if text=="Канвасов пока нет.")
        );
        assert!(matches!(
            super::parse(
                "final: {\"tool\":\"read_canvas\",\"arguments\":{\"id\":\"abc\"}} Я проверил"
            )
            .unwrap(),
            super::Reply::Calls(_)
        ));
        assert!(
            super::parse(
                "{\"final\":\"{\\\"tool\\\":\\\"read_canvas\\\",\\\"arguments\\\":{}} Готово\"}"
            )
            .is_err()
        );
        assert!(
            super::parse("Сделаю. {\"tool\":\"list_canvases\",\"arguments\":{}} {\"tool\":")
                .is_err()
        );
    }
}
