// Описание: Модульные тесты чтения, атомарной записи, конфликтов ревизий и безопасности путей.
use super::super::Document;
use super::read::open;
use super::tree::{
    FileChange, change, list, list_tree, preview_html,
};
use super::write::{
    StagedFile, check_before_exchange, save,
    save_with_before_exchange,
};
use crate::services::{
    project_inspection::MAX_FILE,
    project_snapshot::ProjectRoot,
};
use std::{
    fs::{File, Permissions},
    io,
    os::{
        fd::AsRawFd,
        unix::fs::{FileExt, PermissionsExt},
    },
    path::Path,
};

use std::{
    fs,
    io::Read,
    os::unix::{
        fs::{MetadataExt, symlink},
        net::UnixListener,
    },
};

fn text_revision(root: &Path, path: &str) -> String {
    let Document::Text { revision, .. } =
        open(root, path).unwrap()
    else {
        panic!("expected text")
    };
    revision
}

#[test]
fn workbench_paths_reject_links_traversal_and_special_files()
 {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.rs"), "fn main() {}\n")
        .unwrap();
    fs::write(root.join(".env"), "token=private").unwrap();
    fs::write(dir.path().join("outside.txt"), "private")
        .unwrap();
    symlink(
        dir.path().join("outside.txt"),
        root.join("link.txt"),
    )
    .unwrap();
    symlink(root.join("src"), root.join("alias")).unwrap();
    fs::write(root.join("linked.txt"), "shared").unwrap();
    fs::hard_link(
        root.join("linked.txt"),
        dir.path().join("hard.txt"),
    )
    .unwrap();
    let _socket =
        UnixListener::bind(root.join("socket.txt"))
            .unwrap();
    let cwd = ProjectRoot::open_root(&root).unwrap();
    // SAFETY: cwd is a live directory fd, and the name is NUL-terminated.
    assert_eq!(
        unsafe {
            libc::mkfifoat(
                cwd.as_raw_fd(),
                c"pipe.txt".as_ptr(),
                0o600,
            )
        },
        0
    );
    let root_alias = dir.path().join("root-alias");
    symlink(&root, &root_alias).unwrap();

    assert_eq!(list(&root).unwrap(), ["src/main.rs"]);
    assert!(list(&root_alias).is_err());
    assert!(open(&root_alias, "src/main.rs").is_err());
    for path in [
        "../outside.txt",
        "/etc/passwd",
        "src//main.rs",
        "src/./main.rs",
        "src/../linked.txt",
        "C:/outside.txt",
        "src\\main.rs",
        "src\0.txt",
        ".env",
        "link.txt",
        "alias/main.rs",
        "linked.txt",
        "pipe.txt",
        "socket.txt",
        "src",
    ] {
        assert!(
            open(&root, path).is_err(),
            "opened {path:?}"
        );
        assert!(
            save(&root, path, "new", "").is_err(),
            "wrote {path:?}"
        );
    }
}

#[test]
fn tree_mutations_do_not_overwrite_or_follow_links() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    change(root.path(), "empty", FileChange::CreateFolder)
        .unwrap();
    assert!(
        list_tree(root.path())
            .unwrap()
            .contains(&"empty/".into())
    );
    change(
        root.path(),
        "empty/a.txt",
        FileChange::CreateFile,
    )
    .unwrap();
    assert!(
        change(root.path(), "empty", FileChange::Delete)
            .is_err()
    );
    assert!(
        change(
            root.path(),
            "empty/a.txt",
            FileChange::CreateFile
        )
        .is_err()
    );
    change(
        root.path(),
        "empty/a.txt",
        FileChange::Rename("b.txt".into()),
    )
    .unwrap();
    symlink("/tmp", root.path().join("link")).unwrap();
    assert!(
        change(
            root.path(),
            "link/no-access.txt",
            FileChange::CreateFile
        )
        .is_err()
    );
    assert!(
        change(
            root.path(),
            "../bad",
            FileChange::CreateFolder
        )
        .is_err()
    );
    change(root.path(), "empty/b.txt", FileChange::Delete)
        .unwrap();
    change(root.path(), "empty", FileChange::Delete)
        .unwrap();
    assert!(!root.path().join("empty").exists());
}

#[test]
fn static_preview_reads_html_but_drops_active_content() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("index.html"), "<!doctype html><meta http-equiv=refresh content=0><h1>Preview</h1><script>alert(1)</script>").unwrap();
    let html =
        preview_html(root.path(), "index.html").unwrap();
    assert!(
        html.contains("Preview")
            && !html.contains("script")
            && !html.contains("refresh")
    );
    assert!(
        preview_html(root.path(), "../index.html").is_err()
    );
}

#[test]
fn workbench_documents_only_expose_known_non_executable_utf8()
 {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let markdown = "# Заголовок\n\n**текст**\n";
    fs::write(root.join("README.MD"), markdown).unwrap();
    assert_eq!(
        open(root, "README.MD").unwrap(),
        Document::Text {
            text: markdown.into(),
            revision: text_revision(root, "README.MD"),
            markdown: true,
        }
    );
    fs::write(root.join("main.rs"), "#![no_std]\n")
        .unwrap();
    assert!(matches!(
        open(root, "main.rs").unwrap(),
        Document::Text {
            markdown: false,
            ..
        }
    ));
    for (name, bytes) in [
        ("not-markdown.md", b"\x7fELF\0abc".as_slice()),
        ("invalid.md", b"\xff"),
        ("manual.txt", b"%PDF-1.6"),
        ("manual.pdf", b"%PDF-1.6"),
        ("page.html", b"<b>hi</b>"),
        (
            "renamed.md",
            b"<!-- comment --><SCRIPT>unsafe</SCRIPT>",
        ),
        ("unknown.bin", b"looks like UTF-8"),
        ("script.txt", b"#!/bin/sh\necho hello\n"),
    ] {
        fs::write(root.join(name), bytes).unwrap();
        assert_eq!(
            open(root, name).unwrap(),
            Document::Metadata {
                bytes: bytes.len() as u64
            },
            "{name}"
        );
        assert!(save(root, name, "new", "").is_err());
    }
    fs::write(root.join("executable.md"), "text").unwrap();
    fs::set_permissions(
        root.join("executable.md"),
        fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    assert_eq!(
        open(root, "executable.md").unwrap(),
        Document::Metadata { bytes: 4 }
    );
    File::create(root.join("long.txt"))
        .unwrap()
        .set_len(MAX_FILE + 1)
        .unwrap();
    assert_eq!(
        open(root, "long.txt").unwrap(),
        Document::Metadata {
            bytes: MAX_FILE + 1
        }
    );
    assert!(
        list(root)
            .unwrap()
            .contains(&"long.txt".to_owned())
    );
}

#[test]
fn workbench_save_checks_revision_and_preserves_external_changes()
 {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let file = root.join("note.md");
    fs::write(&file, "old text").unwrap();
    let old = text_revision(root, "note.md");
    assert_eq!(
        save(root, "note.md", "old text", &old).unwrap(),
        old
    );
    let new = save(root, "note.md", "new", &old).unwrap();
    assert_ne!(old, new);
    assert_eq!(fs::read_to_string(&file).unwrap(), "new");
    assert_eq!(text_revision(root, "note.md"), new);
    assert!(
        save(root, "note.md", "unsafe\0", &new).is_err()
    );
    fs::write(&file, "external edit").unwrap();
    assert!(save(root, "note.md", "mine", &new).is_err());
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "external edit"
    );

    let expected = text_revision(root, "note.md");
    fs::rename(&file, root.join("original.md")).unwrap();
    fs::write(&file, "external edit").unwrap();
    assert!(
        save(root, "note.md", "mine", &expected).is_err()
    );
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "external edit"
    );
}

#[test]
fn workbench_save_replaces_inode_and_preserves_permissions()
{
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = "note.txt";
    let file = root.join(path);
    fs::write(&file, "original text").unwrap();
    fs::set_permissions(
        &file,
        Permissions::from_mode(0o640),
    )
    .unwrap();
    let mut original = File::open(&file).unwrap();
    let before = original.metadata().unwrap();
    let expected = text_revision(root, path);

    let saved = save(root, path, "new", &expected).unwrap();
    assert_eq!(saved, text_revision(root, path));
    let after = fs::metadata(&file).unwrap();
    assert_ne!(before.ino(), after.ino());
    assert_eq!(
        (before.uid(), before.gid(), before.mode()),
        (after.uid(), after.gid(), after.mode())
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), "new");
    let mut text = String::new();
    original.read_to_string(&mut text).unwrap();
    assert_eq!(text, "original text");
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
}

#[test]
fn workbench_save_rechecks_after_staging_temp() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = "note.txt";
    let file = root.join(path);
    fs::write(&file, "original").unwrap();
    let project = ProjectRoot::new(root).unwrap();
    let expected = text_revision(root, path);
    let (_, initial) = project.regular_file(path).unwrap();
    let fd =
        project.resolve(".", libc::O_DIRECTORY).unwrap();
    let mut staged =
        StagedFile::new(&project, ".", &fd).unwrap();
    let sealed = staged.seal(&initial, b"mine").unwrap();

    fs::write(&file, "external edit").unwrap();
    assert!(
        check_before_exchange(
            root, &project, path, &staged, &sealed,
            &initial, &expected
        )
        .is_err()
    );
    drop(staged);
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "external edit"
    );
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
}

fn recovery_entry(parent: &Path) -> std::path::PathBuf {
    let mut entries = fs::read_dir(parent)
        .unwrap()
        .map(|entry| entry.unwrap())
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .ends_with(".recovery")
        });
    let recovery = entries.next().unwrap();
    assert!(entries.next().is_none());
    assert_eq!(
        recovery.metadata().unwrap().mode() & 0o777,
        0o700
    );
    recovery.path().join("displaced")
}

#[test]
fn workbench_save_recovers_in_place_edit_after_last_check()
{
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let parent = root.join("src");
    fs::create_dir(&parent).unwrap();
    let path = "src/note.txt";
    let file = root.join(path);
    fs::write(&file, "original").unwrap();
    let external =
        File::options().write(true).open(&file).unwrap();
    let before = external.metadata().unwrap();
    let expected = text_revision(root, path);

    let error = save_with_before_exchange(
        root,
        path,
        "mine",
        &expected,
        || {
            // Не полагаемся на изменение размера, mtime или inode.
            external.write_all_at(b"external", 0).unwrap();
            external
                .set_modified(before.modified().unwrap())
                .unwrap();
        },
    )
    .unwrap_err();
    let recovery = recovery_entry(&parent);
    assert!(
        error
            .to_string()
            .contains(&format!("{recovery:?}"))
    );
    assert!(
        format!("{error:#}")
            .contains("Вытесненная версия отличается")
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), "mine");
    let displaced = fs::metadata(&recovery).unwrap();
    assert_eq!(displaced.ino(), before.ino());
    assert_eq!(
        displaced.modified().unwrap(),
        before.modified().unwrap()
    );
    assert_eq!(
        fs::read_to_string(recovery).unwrap(),
        "external"
    );
}

#[test]
fn workbench_save_preserves_substituted_symlink_without_following_it()
 {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    fs::create_dir(&root).unwrap();
    let path = "note.txt";
    let file = root.join(path);
    let outside = dir.path().join("outside.txt");
    fs::write(&file, "original").unwrap();
    fs::write(&outside, "untouched").unwrap();
    let expected = text_revision(&root, path);

    assert!(
        save_with_before_exchange(
            &root,
            path,
            "mine",
            &expected,
            || {
                fs::rename(
                    &file,
                    root.join("original.txt"),
                )
                .unwrap();
                symlink(&outside, &file).unwrap();
            }
        )
        .is_err()
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), "mine");
    assert_eq!(
        fs::read_link(recovery_entry(&root)).unwrap(),
        outside
    );
    assert_eq!(
        fs::read_to_string(&outside).unwrap(),
        "untouched"
    );
    assert_eq!(
        fs::read_to_string(root.join("original.txt"))
            .unwrap(),
        "original"
    );
}

#[test]
fn workbench_save_retains_recovery_when_parent_moves_after_last_check()
 {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let parent = root.join("src");
    let moved = root.join("moved");
    fs::create_dir(&parent).unwrap();
    let path = "src/note.txt";
    let file = root.join(path);
    fs::write(&file, "original").unwrap();
    let expected = text_revision(root, path);

    let error = save_with_before_exchange(
        root,
        path,
        "mine",
        &expected,
        || {
            fs::rename(&parent, &moved).unwrap();
            fs::create_dir(&parent).unwrap();
            fs::write(&file, "replacement").unwrap();
        },
    )
    .unwrap_err();
    let recovery = recovery_entry(&moved);
    assert!(
        error
            .to_string()
            .contains(&format!("{recovery:?}"))
    );
    assert_eq!(
        fs::read_to_string(recovery).unwrap(),
        "original"
    );
    assert_eq!(
        fs::read_to_string(moved.join("note.txt")).unwrap(),
        "mine"
    );
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "replacement"
    );
}

#[test]
fn workbench_save_does_not_recreate_destination_removed_after_last_check()
 {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = "note.txt";
    let file = root.join(path);
    fs::write(&file, "original").unwrap();
    let expected = text_revision(root, path);
    let error = save_with_before_exchange(
        root,
        path,
        "mine",
        &expected,
        || {
            fs::remove_file(&file).unwrap();
        },
    )
    .unwrap_err();
    assert_eq!(
        error.downcast_ref::<io::Error>().unwrap().kind(),
        io::ErrorKind::NotFound
    );
    assert_eq!(fs::read_dir(root).unwrap().count(), 0);
}

#[test]
fn workbench_save_rejects_replaced_parent_after_staging() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let parent = root.join("nested");
    let moved = root.join("moved");
    let path = "nested/note.txt";
    fs::create_dir(&parent).unwrap();
    fs::write(root.join(path), "original").unwrap();
    let project = ProjectRoot::new(root).unwrap();
    let expected = text_revision(root, path);
    let (_, initial) = project.regular_file(path).unwrap();
    let fd = project
        .resolve("nested", libc::O_DIRECTORY)
        .unwrap();
    let mut staged =
        StagedFile::new(&project, "nested", &fd).unwrap();
    let sealed = staged.seal(&initial, b"mine").unwrap();

    fs::rename(&parent, &moved).unwrap();
    symlink(&moved, &parent).unwrap();
    assert!(
        check_before_exchange(
            root, &project, path, &staged, &sealed,
            &initial, &expected
        )
        .is_err()
    );
    fs::remove_file(&parent).unwrap();
    fs::create_dir(&parent).unwrap();
    fs::write(root.join(path), "replacement").unwrap();
    let error = check_before_exchange(
        root, &project, path, &staged, &sealed, &initial,
        &expected,
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Родительский каталог изменился")
    );
    drop(staged);
    assert_eq!(
        fs::read_to_string(root.join(path)).unwrap(),
        "replacement"
    );
    assert_eq!(
        fs::read_to_string(moved.join("note.txt")).unwrap(),
        "original"
    );
    assert_eq!(fs::read_dir(&moved).unwrap().count(), 1);
}
