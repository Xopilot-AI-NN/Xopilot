// Описание: Общие правила форматов текста и лимитов обхода для Workbench.

pub(super) const MAX_PATH: usize = 1024;
pub(super) const MAX_DEPTH: usize = 16;
pub(super) const MAX_FILES: usize = 10_000;
pub(super) const MAX_ENTRIES: usize = 50_000;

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
