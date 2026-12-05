use super::*;

#[test]
fn branch_copies_only_the_selected_prefix_and_remaps_replies()
-> Result<()> {
    let db = Database::open(":memory:", "test-key")?;
    let source = db.create_chat("Исходный чат")?;
    let other = db.create_chat("Другой чат")?;
    let files = [
        ("a.png".into(), "/files/a.png".into()),
        ("b.txt".into(), "/files/b.txt".into()),
    ];
    let first = db.add_message_full(
        source,
        "user",
        "**Markdown**",
        Some("Цитата"),
        Some("Старый текст ответа"),
        &files,
        None,
    )?;
    let foreign = db.add_message_full(
        other,
        "user",
        "Другой чат",
        None,
        None,
        &[],
        None,
    )?;
    let second = db.add_message_full(
        source,
        "ai",
        "Ответ",
        None,
        Some(&StoredMessage::reply_reference(first)),
        &[],
        Some(1.25),
    )?;
    let selected = db.add_message_full(
        source,
        "user",
        "Продолжить отсюда",
        None,
        None,
        &[],
        None,
    )?;
    let later = db.add_message_full(
        source,
        "ai",
        "После развилки",
        None,
        None,
        &[],
        None,
    )?;
    db.conn.execute(
        "UPDATE messages SET created_at=42, reply_to=?1 WHERE id=?2",
        params![StoredMessage::reply_reference(later), selected],
    )?;
    let original = db.get_messages(source)?;
    let chats = db.list_chat_summaries()?;
    for invalid in [foreign, later + 1] {
        assert!(matches!(
            db.branch_chat(source, invalid),
            Err(rusqlite::Error::QueryReturnedNoRows)
        ));
    }
    assert_eq!(db.list_chat_summaries()?, chats);

    let branch = db.branch_chat(source, selected)?;
    assert_ne!(branch, source);
    assert!(db.list_chat_summaries()?.contains(&(
        branch,
        format!("Ветка №{branch} — Исходный чат"),
        3,
    )));
    let copied = db.get_messages(branch)?;
    assert_eq!(copied.len(), 3);
    let mut expected = original[..3].to_vec();
    for (old, new) in expected.iter_mut().zip(&copied) {
        assert!(
            original
                .iter()
                .all(|message| message.id != new.id)
        );
        old.id = new.id;
    }
    expected[1].reply_to =
        Some(StoredMessage::reply_reference(copied[0].id));
    expected[2].reply_to =
        Some(StoredMessage::reply_reference(0));
    assert_eq!(copied, expected);
    assert_eq!(
        copied[1].reply_original(&copied),
        Some(&copied[0])
    );
    assert_eq!(copied[2].reply_original(&copied), None);

    assert!(db.update_message(
        copied[1].id,
        "Изменённая ветка"
    )?);
    assert_eq!(db.get_messages(source)?, original);
    assert_eq!(original[1].id, second);
    assert!(db.list_chat_summaries()?.contains(&(
        source,
        "Исходный чат".into(),
        4
    )));
    Ok(())
}

#[test]
fn branch_rolls_back_chat_and_messages_when_attachment_copy_fails()
-> Result<()> {
    let db = Database::open(":memory:", "test-key")?;
    let source = db.create_chat("Исходный чат")?;
    db.add_message_full(
        source,
        "user",
        "Начало",
        None,
        None,
        &[],
        None,
    )?;
    let selected = db.add_message_full(
        source,
        "user",
        "Со вложением",
        None,
        None,
        &[("a.txt".into(), "/files/a.txt".into())],
        None,
    )?;
    let original = db.get_messages(source)?;
    let chats = db.list_chat_summaries()?;
    db.conn.execute_batch(
        "CREATE TRIGGER reject_attachment BEFORE INSERT ON message_attachments
         BEGIN SELECT RAISE(ABORT, 'attachment copy failed'); END;",
    )?;

    let error =
        db.branch_chat(source, selected).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("attachment copy failed")
    );
    assert_eq!(db.list_chat_summaries()?, chats);
    assert_eq!(db.total_message_count()?, 2);
    assert_eq!(db.get_messages(source)?, original);
    Ok(())
}
