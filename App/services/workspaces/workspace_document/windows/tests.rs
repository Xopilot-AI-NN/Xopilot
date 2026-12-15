// Описание: Тесты безопасного доступа к документам Workbench на Windows.
use super::super::Document;
use super::{
    FileChange, change, list, list_tree, open,
    preview_html, save,
};
use std::fs;

#[test]
fn windows_workbench_crud_unicode_and_conflict_detection() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    // Создание папки и файла с Unicode-именем
    change(root, "Проект", FileChange::CreateFolder)
        .unwrap();
    change(
        root,
        "Проект/привет.md",
        FileChange::CreateFile,
    )
    .unwrap();
    assert!(
        list(root)
            .unwrap()
            .contains(&"Проект/привет.md".to_owned())
    );
    assert!(
        list_tree(root)
            .unwrap()
            .contains(&"Проект/".to_owned())
    );

    // Открытие и сохранение
    let Document::Text {
        text,
        revision,
        markdown,
    } = open(root, "Проект/привет.md").unwrap()
    else {
        panic!("ожидался текстовый документ");
    };
    assert_eq!(text, "");
    assert!(markdown);

    let rev2 = save(
        root,
        "Проект/привет.md",
        "# Привет, Windows\n",
        &revision,
    )
    .unwrap();
    assert_ne!(rev2, revision);

    // Конфликт при устаревшей ревизии
    assert!(
        save(root, "Проект/привет.md", "stale", &revision)
            .is_err()
    );

    // Переименование без перезаписи
    change(
        root,
        "Проект/привет.md",
        FileChange::Rename("заметка.md".into()),
    )
    .unwrap();
    let Document::Text {
        text: renamed_text, ..
    } = open(root, "Проект/заметка.md").unwrap()
    else {
        panic!("ожидался переименованный документ");
    };
    assert_eq!(renamed_text, "# Привет, Windows\n");

    // Удаление файла и пустой папки
    change(root, "Проект/заметка.md", FileChange::Delete)
        .unwrap();
    change(root, "Проект", FileChange::Delete).unwrap();
    assert!(list(root).unwrap().is_empty());
}

#[test]
fn windows_workbench_rejects_reserved_and_unsafe_paths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("page.html"),
        "<script>alert(1)</script><p>ok</p>",
    )
    .unwrap();

    for bad in [
        "CON",
        "NUL.txt",
        "com1",
        "../outside.txt",
        "a\\b.txt",
        "C:/test.txt",
        "bad.",
        "bad ",
        ".env",
    ] {
        assert!(open(root, bad).is_err(), "{bad:?}");
        assert!(
            change(root, bad, FileChange::CreateFile)
                .is_err(),
            "{bad:?}"
        );
    }

    let safe_html =
        preview_html(root, "page.html").unwrap();
    assert!(!safe_html.contains("<script"));
    assert!(safe_html.contains("<p>ok</p>"));
}
