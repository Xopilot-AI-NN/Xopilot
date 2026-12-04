// Описание: Чтение XLSX без запуска формул, макросов и внешних связей.
use anyhow::{Result, ensure};
use std::{
    borrow::Cow,
    io::{Cursor, Read},
};

fn tsv_field(input: &str) -> (Cow<'_, str>, &str) {
    let mut tail = input;
    let mut quoted = None;
    if let Some(mut rest) = tail.strip_prefix('"') {
        let mut value = String::new();
        loop {
            let Some((text, after_quote)) =
                rest.split_once('"')
            else {
                // The editor previews drafts with an unfinished quoted field.
                value.push_str(rest);
                tail = "";
                break;
            };
            value.push_str(text);
            if let Some(after_escape) =
                after_quote.strip_prefix('"')
            {
                value.push('"');
                rest = after_escape;
            } else {
                tail = after_quote;
                break;
            }
        }
        quoted = Some(value);
    }
    let end =
        tail.find(['\t', '\r', '\n']).unwrap_or(tail.len());
    let (text, rest) = tail.split_at(end);
    let value = match quoted {
        Some(mut value) => {
            value.push_str(text);
            Cow::Owned(value)
        }
        None => Cow::Borrowed(text),
    };
    (value, rest)
}

/// Returns logical TSV rows and flags rows with more than `column_limit` cells.
/// Tabs and line breaks inside a quoted field are text, and doubled quotes decode to one quote.
pub(crate) fn tsv_rows(
    mut input: &str,
    column_limit: usize,
) -> impl Iterator<Item = (Vec<Cow<'_, str>>, bool)> {
    std::iter::from_fn(move || {
        if input.is_empty() {
            return None;
        }
        let mut cells = Vec::new();
        let mut clipped = false;
        loop {
            let (cell, rest) = tsv_field(input);
            if cells.len() < column_limit {
                cells.push(cell);
            } else {
                clipped = true;
            }
            if let Some(next) = rest.strip_prefix('\t') {
                input = next;
            } else {
                input = rest
                    .strip_prefix("\r\n")
                    .or_else(|| {
                        rest.strip_prefix(['\r', '\n'])
                    })
                    .unwrap_or(rest);
                return Some((cells, clipped));
            }
        }
    })
}

/// Ограничивает распаковку каждого XML независимо от размера сжатого архива.
fn xml(
    archive: &mut zip::ZipArchive<Cursor<&[u8]>>,
    name: &str,
) -> Result<String> {
    let mut file = archive.by_name(name)?;
    ensure!(
        file.size() <= 4 * 1024 * 1024,
        "Лист XLSX слишком большой"
    );
    let mut text = String::new();
    file.by_ref()
        .take(4 * 1024 * 1024 + 1)
        .read_to_string(&mut text)?;
    ensure!(
        text.len() <= 4 * 1024 * 1024,
        "Превышен лимит XML"
    );
    Ok(text)
}

/// Извлекает текстовые узлы, включая экранированные символы OOXML.
fn texts(
    source: &str,
    element: &str,
) -> Result<Vec<String>> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(source);
    let mut values = Vec::new();
    loop {
        match reader.read_event()? {
            Event::Start(tag)
                if tag.name().as_ref() == element =>
            {
                let raw = reader.read_text(tag.name())?;
                values.push(
                    quick_xml::escape::unescape(&raw)?
                        .into_owned(),
                );
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(values)
}

/// Читает до десяти листов, сохраняя адреса ячеек и готовые значения формул.
/// Формулы не вычисляются. Отсутствующий кеш не заменяется выдуманным результатом.
pub fn read(raw: &[u8]) -> Result<String> {
    use quick_xml::events::Event;
    let mut archive =
        zip::ZipArchive::new(Cursor::new(raw))?;
    ensure!(
        archive.len() <= 4096,
        "Слишком много частей XLSX"
    );
    // zip 9 декодирует имена с возможной ошибкой. Получаем принадлежащие нам строки
    // до чтения частей архива и сохраняем ошибку декодирования для пользователя.
    let files = archive
        .file_names()
        .map(|name| name.map(|name| name.into_owned()))
        .collect::<zip::result::ZipResult<Vec<_>>>()?;
    let shared = if files
        .iter()
        .any(|name| name == "xl/sharedStrings.xml")
    {
        let source =
            xml(&mut archive, "xl/sharedStrings.xml")?;
        let mut strings = Vec::new();
        let mut reader =
            quick_xml::Reader::from_str(&source);
        loop {
            match reader.read_event()? {
                Event::Start(tag)
                    if tag.name().as_ref() == "si" =>
                {
                    let content =
                        reader.read_text(tag.name())?;
                    strings.push(
                        texts(&content, "t")?.join(""),
                    );
                }
                Event::Eof => break,
                _ => {}
            }
        }
        strings
    } else {
        Vec::new()
    };
    let mut names: Vec<_> = files
        .into_iter()
        .filter(|name| {
            name.starts_with("xl/worksheets/")
                && name.ends_with(".xml")
        })
        .collect();
    names.sort();
    let mut output = String::new();
    for name in names.into_iter().take(10) {
        output.push_str(&format!("\n[{name}]\n"));
        let source = xml(&mut archive, &name)?;
        let mut reader =
            quick_xml::Reader::from_str(&source);
        loop {
            match reader.read_event()? {
                Event::Start(tag)
                    if tag.name().as_ref() == "c" =>
                {
                    let mut address = String::new();
                    let mut kind = String::new();
                    for attribute in tag.attributes() {
                        let attribute = attribute?;
                        let value = attribute
                            .normalized_value(quick_xml::XmlVersion::Implicit1_0)?
                            .into_owned();
                        match attribute.key.as_ref() {
                            "r" => address = value,
                            "t" => kind = value,
                            _ => {}
                        }
                    }
                    let inner =
                        reader.read_text(tag.name())?;
                    let value = if kind == "inlineStr" {
                        texts(&inner, "t")?.join("")
                    } else {
                        let value =
                            texts(&inner, "v")?.join("");
                        if kind == "s" {
                            let index: usize =
                                value.parse()?;
                            shared
                                .get(index)
                                .cloned()
                                .ok_or_else(|| anyhow::anyhow!("Повреждён индекс строки XLSX"))?
                        } else {
                            value
                        }
                    };
                    output.push_str(&format!(
                        "{address}\t{value}\n"
                    ));
                    if output.chars().count()
                        > super::attachments::MAX_TEXT_CHARS
                    {
                        return Ok(super::attachments::truncate(
                            &output,
                            super::attachments::MAX_TEXT_CHARS,
                        ));
                    }
                }
                Event::Eof => break,
                _ => {}
            }
        }
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsv_preserves_empty_cells_and_quoted_whitespace() {
        let mut rows = tsv_rows(
            "\t\"a\tb\n\"\"c\"\"\"\t\r\n\r\nplain\"quote\t\t\"\"\n\t",
            4,
        );
        assert_eq!(
            rows.next(),
            Some((
                vec![
                    "".into(),
                    "a\tb\n\"c\"".into(),
                    "".into()
                ],
                false
            ))
        );
        assert_eq!(
            rows.next(),
            Some((vec!["".into()], false))
        );
        assert_eq!(
            rows.next(),
            Some((
                vec![
                    "plain\"quote".into(),
                    "".into(),
                    "".into()
                ],
                false
            ))
        );
        assert_eq!(
            rows.next(),
            Some((vec!["".into(), "".into()], false))
        );
        assert!(rows.next().is_none());
        assert!(tsv_rows("", 4).next().is_none());
    }

    #[test]
    fn tsv_column_limit_does_not_split_logical_rows() {
        let mut rows = tsv_rows("a\t\"b\nc\"\nd\n", 1);
        assert_eq!(
            rows.next(),
            Some((vec!["a".into()], true))
        );
        assert_eq!(
            rows.next(),
            Some((vec!["d".into()], false))
        );
        assert!(rows.next().is_none());
    }
}
