use super::*;
use advanced_xopilot::db::Database;

fn test_png() -> GeneratedPng {
    GeneratedPng::from_image(
        image::DynamicImage::new_rgba8(16, 8),
    )
    .unwrap()
}

#[test]
fn generated_attachment_survives_database_reopen_and_stays_out_of_model_input()
-> Result<()> {
    let root = tempfile::tempdir()?;
    let db_path = root.path().join("history.db");
    let key = "generated-image-test-key";
    let store = Store::new(Database::open(&db_path, key)?);
    let (chat, request) = store.with(|db| {
        let chat = db.create_chat("Новый чат")?;
        let request = db.append_chat_message(
            chat,
            "user",
            "Кот на Луне",
            None,
            &[],
            None,
            true,
        )?;
        Ok((chat, request.id))
    })?;
    let message = append_at(
        root.path(),
        &store,
        chat,
        Some(request),
        ("Изображение создано.".into(), test_png()),
        2.0,
        &CancellationToken::new(),
        &[],
    )?;
    let path = message.attachments[0].1.clone();
    drop(store);

    let reopened = Database::open(&db_path, key)?;
    let messages = reopened.get_messages(chat)?;
    let reply = &messages[1];
    assert_eq!(messages.len(), 2);
    assert_eq!(reply.role, "ai");
    assert_eq!(reply.reply_to_id(), Some(request));
    assert_eq!(reply.attachments, message.attachments);
    assert!(is_generated(&path));
    let png = decode_png(&load_at(root.path(), &path)?)?;
    assert_eq!((png.width(), png.height()), (16, 8));
    let model_input =
        super::super::build_messages(&messages, "");
    assert!(model_input[2]["content"].is_string());
    assert!(!model_input[2].to_string().contains(&path));
    assert!(
        !model_input[2].to_string().contains("image_url")
    );
    Ok(())
}

#[test]
fn failed_attachment_append_cleans_up_its_file()
-> Result<()> {
    let root = tempfile::tempdir()?;
    let store =
        Store::new(Database::open(":memory:", "test-key")?);
    let chat =
        store.with(|db| Ok(db.create_chat("Чат")?))?;
    assert!(
        append_at(
            root.path(),
            &store,
            chat,
            Some(-1),
            (String::new(), test_png()),
            0.0,
            &CancellationToken::new(),
            &[],
        )
        .is_err()
    );
    assert_eq!(
        fs::read_dir(root.path().join(DIR))?.count(),
        0
    );
    assert!(
        store
            .with(|db| Ok(db.get_messages(chat)?))?
            .is_empty()
    );
    Ok(())
}

#[test]
fn download_does_not_overwrite_existing_files() -> Result<()>
{
    let root = tempfile::tempdir()?;
    let png = test_png();
    let path =
        save_download(root.path(), "test.png", &png)?;
    assert_eq!(fs::read(&path)?, png.bytes());
    assert!(
        save_download(root.path(), "test.png", &png)
            .is_err()
    );
    assert_eq!(fs::read(path)?, png.bytes());
    Ok(())
}

#[test]
fn only_local_managed_paths_are_read() -> Result<()> {
    let root = tempfile::tempdir()?;
    let other = tempfile::tempdir()?;
    let external =
        other.path().join(DIR).join("a".repeat(32));
    fs::create_dir_all(&external)?;
    let outside = external.join(FILE);
    fs::write(&outside, test_png().bytes())?;
    assert!(
        load_at(root.path(), outside.to_str().unwrap())
            .is_err()
    );
    assert!(
        load_at(
            root.path(),
            "https://example.test/image.png"
        )
        .is_err()
    );
    #[cfg(unix)]
    {
        let inside =
            root.path().join(DIR).join("a".repeat(32));
        fs::create_dir_all(&inside)?;
        let link = inside.join(FILE);
        std::os::unix::fs::symlink(outside, &link)?;
        assert!(
            load_at(root.path(), link.to_str().unwrap())
                .is_err()
        );
    }
    Ok(())
}
