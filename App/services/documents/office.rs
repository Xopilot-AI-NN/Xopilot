// Описание: Создание DOCX и XLSX средствами Rust, без внешнего офисного приложения.
use anyhow::{Result, ensure};
use std::{io::Write, path::PathBuf};

/// Экранирует пользовательский текст для XML. Таблица хранит строки, формулы не исполняются.
fn escaped(text: &str) -> String {
    quick_xml::escape::escape(text).into_owned()
}

/// Создаёт переносимый документ OOXML и атомарно публикует его в `Documents/Xopilot`.
pub fn save(
    title: &str,
    content: &str,
    format: &str,
) -> Result<PathBuf> {
    #[cfg(target_os = "android")]
    if !cfg!(feature = "dev-test") {
        let temp = tempfile::tempdir()?;
        let generated =
            save_at(temp.path(), title, content, format)?;
        let name = generated
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("document.bin")
            .to_owned();
        let bytes = std::fs::read(&generated)?;
        let mime = if format == "docx" {
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        } else {
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        };
        if super::android_exports::publish_document(
            &name, &bytes, mime,
        )? {
            return Ok(PathBuf::from("Documents/Xopilot")
                .join(name));
        }
    }
    let root = super::exports::export_dir()?;
    save_at(&root, title, content, format)
}

/// Принимает выбранный каталог. TSV преобразуется в строки и столбцы XLSX.
pub fn save_at(
    root: &std::path::Path,
    title: &str,
    content: &str,
    format: &str,
) -> Result<PathBuf> {
    ensure!(
        ["docx", "xlsx"].contains(&format),
        "Выберите DOCX или XLSX"
    );
    ensure!(
        content.len() <= 1024 * 1024,
        "Документ превышает 1 МиБ"
    );
    ensure!(
        title.chars().chain(content.chars()).all(
            |character| {
                matches!(character, '\t' | '\n' | '\r')
                    || (character >= ' '
                        && character != '\u{fffe}'
                        && character != '\u{ffff}')
            }
        ),
        "Документ содержит недопустимые символы XML"
    );
    std::fs::create_dir_all(root)?;
    let output = root.join(format!(
        "document-{}.{format}",
        uuid::Uuid::new_v4()
    ));
    let mut temporary =
        tempfile::NamedTempFile::new_in(root)?;
    {
        let mut archive =
            zip::ZipWriter::new(temporary.as_file_mut());
        let mut write = |name: &str,
                         text: &str|
         -> Result<()> {
            archive.start_file(
                name,
                zip::write::SimpleFileOptions::default(),
            )?;
            archive.write_all(text.as_bytes())?;
            Ok(())
        };
        let (part, kind) = if format == "docx" {
            (
                "word/document.xml",
                "wordprocessingml.document",
            )
        } else {
            ("xl/workbook.xml", "spreadsheetml.sheet")
        };
        write(
            "[Content_Types].xml",
            &format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/{part}" ContentType="application/vnd.openxmlformats-officedocument.{kind}.main+xml"/>{}</Types>"#,
                if format == "xlsx" {
                    r#"<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#
                } else {
                    ""
                }
            ),
        )?;
        write(
            "_rels/.rels",
            &format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="{part}"/></Relationships>"#
            ),
        )?;
        if format == "docx" {
            let paragraphs = std::iter::once(title)
                .chain(content.lines())
                .map(|line| {
                    format!(
                        "<w:p><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>",
                        escaped(line)
                    )
                })
                .collect::<String>();
            write(
                part,
                &format!(
                    r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{paragraphs}<w:sectPr/></w:body></w:document>"#
                ),
            )?;
        } else {
            write(
                part,
                r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Лист 1" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
            )?;
            write(
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
            )?;
            let mut rows = String::new();
            for (row, (cells, clipped)) in
                super::spreadsheets::tsv_rows(
                    content, 16384,
                )
                .enumerate()
            {
                ensure!(
                    !clipped && row < 100000,
                    "Превышен размер таблицы"
                );
                rows.push_str(&format!(
                    "<row r=\"{}\">",
                    row + 1
                ));
                for value in cells {
                    rows.push_str(&format!(
                        "<c t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
                        escaped(&value).replace('\r', "&#13;")
                    ));
                }
                rows.push_str("</row>");
            }
            write(
                "xl/worksheets/sheet1.xml",
                &format!(
                    r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{rows}</sheetData></worksheet>"#
                ),
            )?;
        }
        archive.finish()?;
    }
    temporary.as_file().sync_all()?;
    temporary
        .persist(&output)
        .map_err(|error| error.error)?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use quick_xml::events::Event;
    use std::io::Read;

    #[test]
    fn xlsx_exports_logical_rows_and_keeps_empty_cells() {
        let root = tempfile::tempdir().unwrap();
        let content = "\t\"Привет\t&\"\t\t\"a\r\n\"\"b\"\"\"\t\r\n\r\n\"\"\t=1+1";
        let path =
            save_at(root.path(), "Table", content, "xlsx")
                .unwrap();
        let mut archive = zip::ZipArchive::new(
            std::fs::File::open(path).unwrap(),
        )
        .unwrap();
        let mut sheet = String::new();
        archive
            .by_name("xl/worksheets/sheet1.xml")
            .unwrap()
            .read_to_string(&mut sheet)
            .unwrap();
        let mut reader =
            quick_xml::Reader::from_str(&sheet);
        let mut rows = Vec::new();
        loop {
            match reader.read_event().unwrap() {
                Event::Start(tag)
                    if tag.name().as_ref() == "row" =>
                {
                    rows.push(Vec::new())
                }
                Event::Start(tag)
                    if tag.name().as_ref() == "t" =>
                {
                    let raw = reader
                        .read_text(tag.name())
                        .unwrap();
                    let text =
                        quick_xml::escape::unescape(&raw)
                            .unwrap()
                            .into_owned();
                    rows.last_mut().unwrap().push(text);
                }
                Event::Eof => break,
                _ => {}
            }
        }
        assert_eq!(
            rows,
            [
                vec!["", "Привет\t&", "", "a\r\n\"b\"", ""],
                vec![""],
                vec!["", "=1+1"],
            ]
        );
        assert!(!sheet.contains("<f>"));
    }
}
