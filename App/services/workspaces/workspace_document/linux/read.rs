// Описание: Чтение документов Workbench, определение текстовых форматов и вычисление ревизий.
use super::super::Document;
use super::tree::valid_path;
use crate::services::{
    project_inspection::MAX_FILE,
    project_snapshot::{ProjectRoot, fstat, same_version},
    project_tools::fingerprint,
};
use anyhow::{Result, ensure};
use sha2::{Digest, Sha256};
use std::{fs::File, path::Path};

pub fn open(root: &Path, path: &str) -> Result<Document> {
    ensure!(
        valid_path(path),
        "Некорректный путь Workbench"
    );
    let project = ProjectRoot::new(root)?;
    let (document, _, _) = read_document(&project, path)?;
    project.verify_root(root)?;
    Ok(document)
}

pub(super) fn read_document(
    project: &ProjectRoot,
    path: &str,
) -> Result<(Document, File, libc::stat)> {
    let (target, stat) = project.regular_file(path)?;
    let size = u64::try_from(stat.st_size)?;
    let mut document = Document::Metadata { bytes: size };
    if let Some(markdown) = text_kind(path)
        && size <= MAX_FILE
        && stat.st_mode
            & (0o111 | libc::S_ISUID | libc::S_ISGID)
            == 0
    {
        let bytes = project.read_bytes(
            path,
            &target,
            &stat,
            MAX_FILE as usize,
        )?;
        if let Ok(text) = String::from_utf8(bytes)
            && editable_text(&text)
        {
            document = Document::Text {
                revision: revision(&text, &stat),
                text,
                markdown,
            };
        }
    }
    if matches!(document, Document::Metadata { .. }) {
        ensure!(
            same_version(
                &stat,
                &fstat(&project.resolve(path, 0)?)?
            ),
            "Файл изменился при открытии"
        );
    }
    Ok((document, target, stat))
}

/// `Some(true)` — Markdown; остальные разрешённые форматы только как исходный текст.
pub(super) fn text_kind(path: &str) -> Option<bool> {
    let name =
        path.rsplit('/').next()?.to_ascii_lowercase();
    if matches!(
        name.as_str(),
        "makefile"
            | "gnumakefile"
            | "dockerfile"
            | "license"
            | "copying"
            | "readme"
            | "changelog"
            | ".gitignore"
            | ".env.example"
            | "cargo.lock"
    ) {
        return Some(false);
    }
    match name.rsplit_once('.')?.1 {
        "md" | "markdown" | "mdown" => Some(true),
        "txt" | "text" | "log" | "rst" | "adoc" | "csv"
        | "tsv" | "rs" | "c" | "h" | "cc" | "cpp"
        | "hpp" | "cs" | "java" | "kt" | "swift" | "go"
        | "py" | "rb" | "lua" | "sh" | "bash" | "zsh"
        | "fish" | "ps1" | "js" | "mjs" | "cjs" | "jsx"
        | "ts" | "tsx" | "css" | "scss" | "toml"
        | "yaml" | "yml" | "json" | "jsonc" | "ini"
        | "cfg" | "conf" | "properties" | "sql"
        | "diff" | "patch" => Some(false),
        _ => None,
    }
}

pub(super) fn editable_text(text: &str) -> bool {
    if text.chars().any(|c| {
        c.is_control() && !matches!(c, '\t' | '\r' | '\n')
    }) {
        return false;
    }
    let mut prefix = text.trim_start_matches(|c: char| {
        c == '\u{feff}' || c.is_whitespace()
    });
    if (prefix.starts_with("#!")
        && !prefix.starts_with("#!["))
        || ["%PDF-", "%!PS", "{\\rtf", "GIF87a", "GIF89a"]
            .iter()
            .any(|magic| prefix.starts_with(magic))
    {
        return false;
    }
    // Проверяем также распространённые сигнатуры документов с неверным расширением.
    while let Some(comment) = prefix.strip_prefix("<!--") {
        let Some((_, rest)) = comment.split_once("-->")
        else {
            break;
        };
        prefix = rest.trim_start();
    }
    let head = prefix[..prefix.floor_char_boundary(16)]
        .to_ascii_lowercase();
    ![
        "<!doctype",
        "<?xml",
        "<html",
        "<head",
        "<body",
        "<script",
        "<iframe",
        "<svg",
        "<object",
        "<embed",
    ]
    .iter()
    .any(|magic| head.starts_with(magic))
}

pub(super) fn revision(
    text: &str,
    stat: &libc::stat,
) -> String {
    let mut hash = Sha256::new();
    hash.update(fingerprint(text));
    hash.update(stat.st_dev.to_le_bytes());
    hash.update(stat.st_ino.to_le_bytes());
    hash.update(stat.st_mode.to_le_bytes());
    hash.update(stat.st_mtime.to_le_bytes());
    hash.update(stat.st_mtime_nsec.to_le_bytes());
    hash.update(stat.st_ctime.to_le_bytes());
    hash.update(stat.st_ctime_nsec.to_le_bytes());
    hex::encode(hash.finalize())
}
