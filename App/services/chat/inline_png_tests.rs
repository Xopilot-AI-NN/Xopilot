use super::*;
use advanced_xopilot::db::Database;
use tokio::{
    io::{
        AsyncBufReadExt, AsyncReadExt, AsyncWriteExt,
        BufReader,
    },
    net::TcpListener,
};

fn png_part() -> Value {
    let png = image_generation::GeneratedPng::from_image(
        image::DynamicImage::new_rgba8(4, 3),
    )
    .unwrap();
    let encoded = BASE64_STANDARD.encode(png.bytes());
    json!({"type":"image_url", "image_url":{"url":format!("data:image/png;base64,{encoded}")}})
}

async fn mock(
    kind: &'static str,
    body: String,
) -> Result<(ApiConfig, tokio::task::JoinHandle<()>)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url =
        format!("http://{}/v1", listener.local_addr()?);
    let task = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(socket);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        assert_eq!(
            line,
            "POST /v1/chat/completions HTTP/1.1\r\n"
        );
        let mut length: usize = 0;
        loop {
            line.clear();
            assert_ne!(
                reader.read_line(&mut line).await.unwrap(),
                0
            );
            if line == "\r\n" {
                break;
            }
            if let Some(value) = line
                .to_ascii_lowercase()
                .strip_prefix("content-length:")
            {
                length = value.trim().parse().unwrap();
            }
        }
        let mut request = vec![0; length];
        reader.read_exact(&mut request).await.unwrap();
        let request: Value =
            serde_json::from_slice(&request).unwrap();
        assert_eq!(request["model"], "inline-image-test");
        assert_eq!(request["stream"], true);
        reader.get_mut().write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
    });
    Ok((
        ApiConfig {
            url,
            model: "inline-image-test".into(),
            key: String::new(),
            http_private: false,
        },
        task,
    ))
}

#[tokio::test]
async fn inline_png_image_only_json_response_survives_reopen_without_being_resent()
-> Result<()> {
    let body = json!({"choices":[{"message":{"role":"assistant", "content":null, "images":[png_part()]}}]}).to_string();
    let (config, server) =
        mock("application/json", body).await?;
    let (tx, _) = tokio::sync::mpsc::unbounded_channel();
    let token = CancellationToken::new();
    let result = generate_chat_reply(
        config,
        vec![],
        token.clone(),
        tx,
        true,
        None,
    )
    .await?;
    server.await?;
    assert!(result.text.is_empty());
    let root = tempfile::tempdir()?;
    let db_path = root.path().join("chat.db");
    let store =
        Store::new(Database::open(&db_path, "test-key")?);
    let chat = store
        .with(|db| Ok(db.create_chat("inline image")?))?;
    generated_images::append_at(
        root.path(),
        &store,
        chat,
        None,
        (result.text, result.image.unwrap()),
        1.0,
        &token,
        &[],
    )?;
    drop(store);
    let history = Database::open(&db_path, "test-key")?
        .get_messages(chat)?;
    assert_eq!(history.len(), 1);
    let message = &history[0];
    assert!(message.content.is_empty());
    assert_eq!(message.attachments.len(), 1);
    let path = &message.attachments[0].1;
    assert!(generated_images::is_generated(path));
    let png = image_generation::decode_png(
        &std::fs::read(path)?,
    )?;
    assert_eq!((png.width(), png.height()), (4, 3));
    let outbound = build_messages(&history, "");
    assert_eq!(outbound[1]["role"], "assistant");
    assert!(outbound[1]["content"].is_string());
    assert!(!outbound[1].to_string().contains("base64"));
    assert!(!outbound[1].to_string().contains(path));
    Ok(())
}

#[tokio::test]
async fn inline_png_only_accompanies_final_chat_replies()
-> Result<()> {
    use crate::services::{agent, agent_modes, generation};
    let root = tempfile::tempdir()?;
    let store = Store::new(Database::open(
        &root.path().join("chat.db"),
        "test-key",
    )?);
    for (content, enabled, expected) in [
        (Value::Null, false, Some("")),
        (
            json!(r#"{"final":"Готово"}"#),
            false,
            Some("Готово"),
        ),
        (
            json!(
                r#"{"tool":"list_canvases","arguments":{}}"#
            ),
            false,
            None,
        ),
        (json!("Готово"), true, None),
    ] {
        let body = json!({"choices":[{"message":{"content":content, "images":[png_part()]}}]});
        let (config, server) =
            mock("application/json", body.to_string())
                .await?;
        let chat =
            store.with(|db| Ok(db.create_chat("PNG")?))?;
        let (events, mut received) =
            tokio::sync::mpsc::unbounded_channel();
        let result = agent_modes::run_reply(
            generation::Configuration::Api(config),
            vec![json!({"role":"user","content":"Покажи PNG"})],
            CancellationToken::new(),
            tokio::sync::mpsc::unbounded_channel().0,
            agent::ContextData {
                store: store.clone(),
                chat,
                workspace: Default::default(),
                settings: agent::Settings { enabled, ..Default::default() },
                control: Default::default(),
                events,
            },
            true,
        ).await;
        server.await?;
        if let Some(text) = expected {
            let reply = result?;
            assert_eq!(reply.text, text);
            assert!(reply.image.is_some());
        } else {
            assert!(result.is_err());
        }
        while let Ok(event) = received.try_recv() {
            assert!(!matches!(
                event,
                agent::Event::ToolStarted { .. }
            ));
        }
    }
    Ok(())
}

#[tokio::test]
async fn inline_png_sse_keeps_text_and_is_rejected_by_text_only_caller()
-> Result<()> {
    let text =
        json!({"choices":[{"delta":{"content":"Готово"}}]});
    let image = json!({"choices":[{"delta":{"images":[png_part()]}}]});
    let body = format!(
        "data: {text}\n\ndata: {image}\n\ndata: [DONE]\n\n"
    );
    let (config, server) =
        mock("text/event-stream", body.clone()).await?;
    let (tx, mut rx) =
        tokio::sync::mpsc::unbounded_channel();
    let result = generate_chat_reply(
        config,
        vec![],
        CancellationToken::new(),
        tx,
        true,
        None,
    )
    .await?;
    server.await?;
    assert_eq!(result.text, "Готово");
    assert!(result.image.is_some());
    assert_eq!(rx.recv().await.as_deref(), Some("Готово"));
    assert!(rx.recv().await.is_none());

    let (config, server) =
        mock("text/event-stream", body).await?;
    let (tx, _) = tokio::sync::mpsc::unbounded_channel();
    let error = generate_reply(
        config,
        vec![],
        CancellationToken::new(),
        tx,
    )
    .await
    .unwrap_err();
    server.await?;
    assert!(
        error.to_string().contains("не поддерживаются")
    );
    Ok(())
}

#[tokio::test]
async fn inline_png_rejects_urls_malformed_images_and_limits()
-> Result<()> {
    for message in [
        json!({"images":[{"type":"image_url", "image_url":{"url":"http://127.0.0.1/image.png"}}]}),
        json!({"images":[{"image_url":png_part()["image_url"].clone()}]}),
        json!({"content":[png_part()]}),
        json!({"images":[png_part(), png_part()]}),
        json!({"images":[{"type":"image_url", "image_url":{"url":format!("data:image/png;base64,{}", "A".repeat(MAX_INLINE_PNG_BYTES.div_ceil(3) * 4 + 1))}}]}),
    ] {
        assert!(
            InlineImage {
                allow: true,
                encoded: None
            }
            .capture(&message)
            .is_err()
        );
    }
    let mut inline = InlineImage {
        allow: true,
        encoded: None,
    };
    let message = json!({"images":[png_part()]});
    inline.capture(&message)?;
    assert!(inline.capture(&message).is_err());
    let mut inline = InlineImage {
        allow: true,
        encoded: None,
    };
    inline.capture(&json!({"images":[{"type":"image_url", "image_url":{"url":"data:image/png;base64,PHN2Zy8+"}}]}))?;
    assert!(
        inline
            .finish(&CancellationToken::new())
            .await
            .is_err()
    );
    Ok(())
}
