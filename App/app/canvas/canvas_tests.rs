use super::*;

#[test]
fn save_completion_keeps_newer_edits_and_assigns_first_save_id()
 {
    let started = SaveVersion::default();
    let saved = Document {
        id: "assigned".into(),
        title: "Snapshot".into(),
        kind: "text".into(),
        content: "Old text".into(),
        updated_at: 1.0,
        ..Default::default()
    };
    let mut current = Document {
        title: "New title".into(),
        kind: "drawing".into(),
        content: "New text".into(),
        ..Default::default()
    };
    current.extra.insert(
        "strokes".into(),
        serde_json::json!([[1, 2]]),
    );
    let mut expected = current.clone();
    expected.id = saved.id.clone();
    expected.updated_at = saved.updated_at;
    let active = SaveVersion {
        edits: 1,
        ..started
    };
    assert_eq!(
        started.apply_saved(active, &mut current, saved),
        Some(false)
    );
    assert_eq!(current, expected);
    assert_eq!(
        active.apply_saved(
            active,
            &mut current,
            expected.clone()
        ),
        Some(true)
    );
}

#[test]
fn stale_save_completion_leaves_new_document_session_untouched()
 {
    let started = SaveVersion::default();
    let active = SaveVersion {
        document: 1,
        ..started
    };
    let saved = Document {
        id: "assigned".into(),
        updated_at: 1.0,
        ..Default::default()
    };
    let mut current = Document::default();
    assert_eq!(
        started.apply_saved(active, &mut current, saved),
        None
    );
    assert_eq!(current, Document::default());
}

#[test]
fn table_preview_renders_quoted_fields_and_empty_cells() {
    fn fixture() -> Element {
        rsx! { CanvasTable { content: "\t\"a\tb\n\"\"c\"\"\"\t".to_owned() } }
    }
    let mut dom = VirtualDom::new(fixture);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    assert_eq!(html.matches("<tr>").count(), 2);
    assert_eq!(html.matches("<td>").count(), 3);
    assert_eq!(html.matches("<td></td>").count(), 2);
    assert!(html.contains("a\tb\n"));
}

#[test]
fn table_preview_clips_large_tables_and_indicates_that_export_is_not_clipped()
 {
    fn fixture() -> Element {
        let mut content = format!(
            "{}EXTRA_COLUMN\n",
            "cell\t".repeat(32)
        );
        content.push_str(&"row\n".repeat(99));
        content.push_str("EXTRA_ROW");
        rsx! { CanvasTable { content } }
    }
    let mut dom = VirtualDom::new(fixture);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    assert_eq!(html.matches("<tr>").count(), 101);
    assert_eq!(html.matches("scope=\"col\"").count(), 32);
    assert!(!html.contains("EXTRA_COLUMN"));
    assert!(!html.contains("EXTRA_ROW"));
    assert!(
        html.contains(
            "Экспорт не ограничен предпросмотром"
        )
    );
}

#[test]
fn table_view_round_trips_as_text_without_mutating_content_or_other_metadata()
 {
    let database = advanced_xopilot::db::Database::open(
        ":memory:",
        &"a".repeat(64),
    )
    .unwrap();
    let store = services::db::Store::new(database);
    let mut doc = Document {
        title: "Таблица".into(),
        kind: "text".into(),
        content: "А\tБ\n1\t2".into(),
        ..Default::default()
    };
    doc.extra.insert("other".into(), 42.into());
    set_canvas_kind(&mut doc, "table".into());
    canvases::save_document(&store, doc).unwrap();
    let mut saved =
        canvases::list_documents(&store).unwrap().remove(0);
    assert_eq!(saved.kind, "text");
    assert_eq!(canvas_kind(&saved), "table");
    set_canvas_kind(&mut saved, "web".into());
    assert_eq!(canvas_kind(&saved), "web");
    assert!(!saved.extra.contains_key(TABLE_VIEW));
    assert_eq!(saved.extra["other"], 42);
    assert_eq!(saved.content, "А\tБ\n1\t2");
}

#[test]
fn canvas_history_is_private_bounded_and_rejects_stale_saves()
 {
    let db = advanced_xopilot::db::Database::open(
        ":memory:",
        &"a".repeat(64),
    )
    .unwrap();
    let store = services::db::Store::new(db);
    let mut doc = canvases::save_document(
        &store,
        Document {
            title: "Code".into(),
            kind: "code".into(),
            content: "original".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let stale = doc.clone();
    for index in 1..=12 {
        doc.content = index.to_string();
        doc = canvases::save_document(&store, doc).unwrap();
    }
    assert!(
        canvases::save_document(&store, stale).is_err()
    );
    let history =
        canvases::text_versions(&store, &doc.id).unwrap();
    assert_eq!(history.len(), 10);
    assert_eq!(history[0], "11");
    assert_eq!(history[9], "2");
    let loaded =
        canvases::list_documents(&store).unwrap().remove(0);
    assert!(loaded.extra.is_empty());
    assert_eq!(loaded.content, "12");
    canvases::delete_document(&store, &doc.id).unwrap();
    assert!(
        canvases::text_versions(&store, &doc.id)
            .unwrap()
            .is_empty()
    );
    assert!(
        canvases::save_document(&store, loaded).is_err()
    );
}
