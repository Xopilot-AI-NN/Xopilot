use super::*;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

fn png() -> GeneratedPng {
    GeneratedPng::from_image(DynamicImage::new_rgba8(2, 3))
        .unwrap()
}

async fn mock(
    reply: String,
) -> (String, tokio::task::JoinHandle<Vec<u8>>) {
    let listener =
        TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let (mut socket, _) =
            listener.accept().await.unwrap();
        let mut bytes = Vec::new();
        let mut buffer = [0; 4096];
        loop {
            let size =
                socket.read(&mut buffer).await.unwrap();
            assert_ne!(size, 0);
            bytes.extend_from_slice(&buffer[..size]);
            if let Some(end) = bytes
                .windows(4)
                .position(|w| w == b"\r\n\r\n")
            {
                let head =
                    std::str::from_utf8(&bytes[..end])
                        .unwrap()
                        .to_ascii_lowercase();
                let length: usize = head
                    .lines()
                    .find_map(|line| {
                        line.strip_prefix(
                            "content-length: ",
                        )
                    })
                    .unwrap()
                    .parse()
                    .unwrap();
                if bytes.len() == end + 4 + length {
                    break;
                }
            }
        }
        socket.write_all(reply.as_bytes()).await.unwrap();
        bytes
    });
    (format!("http://{address}/v1"), task)
}

#[tokio::test]
async fn posts_images_contract_and_decodes_png() {
    let payload = json!({"created": 123, "data": [{"b64_json": BASE64_STANDARD.encode(png().bytes())}]});
    let (base, server) = mock(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}", payload.to_string().len())).await;
    let body = request(
        &base,
        "gpt-image-1",
        "secret-for-this-origin",
        "A blue square",
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    let raw =
        String::from_utf8(server.await.unwrap()).unwrap();
    let (headers, body_sent) =
        raw.split_once("\r\n\r\n").unwrap();
    assert!(headers.starts_with(
        "POST /v1/images/generations HTTP/1.1\r\n"
    ));
    assert!(headers.contains(
        "authorization: Bearer secret-for-this-origin\r\n"
    ));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(
            body_sent
        )
        .unwrap(),
        json!({
            "model": "gpt-image-1", "prompt": "A blue square", "n": 1, "size": "1024x1024", "output_format": "png"
        })
    );
    let png = decode_response(&body).unwrap();
    let image = decode_png(png.bytes()).unwrap();
    assert_eq!((image.width(), image.height()), (2, 3));
}

#[tokio::test]
async fn shared_transport_preserves_compatible_path_model_and_key()
 {
    let config = compatible::CompatibleConfig {
        url: "https://images.example.com/gateway/v1/"
            .into(),
        model: "studio/image-v2".into(),
        key: "compatible-test-key".into(),
    }
    .checked()
    .unwrap();
    let payload = json!({"data": [{"b64_json": BASE64_STANDARD.encode(png().bytes())}]});
    let (base, server) = mock(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{payload}", payload.to_string().len())).await;
    // Only the transport fixture uses loopback; the configured URL cannot use it in production.
    let path =
        reqwest::Url::parse(&config.endpoint()).unwrap();
    let url = reqwest::Url::parse(&base)
        .unwrap()
        .join(path.path())
        .unwrap();
    let token = CancellationToken::new();
    let body = send(
        &client_builder().unwrap().build().unwrap(),
        url,
        &config.model,
        &config.key,
        "test",
        &token,
    )
    .await
    .unwrap();
    assert!(decode_result(body, token).await.is_ok());
    let raw =
        String::from_utf8(server.await.unwrap()).unwrap();
    let (headers, body_sent) =
        raw.split_once("\r\n\r\n").unwrap();
    assert!(headers.starts_with(
        "POST /gateway/v1/images/generations HTTP/1.1\r\n"
    ));
    assert!(headers.contains(
        "authorization: Bearer compatible-test-key\r\n"
    ));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(
            body_sent
        )
        .unwrap(),
        json!({"model": "studio/image-v2", "prompt": "test", "n": 1, "size": "1024x1024", "output_format": "png"})
    );
}

#[tokio::test]
async fn redirects_are_not_followed_and_oversized_bodies_are_rejected()
 {
    let destination =
        TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (base, server) = mock(format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{}/steal\r\nContent-Length: 0\r\n\r\n", destination.local_addr().unwrap())).await;
    let err = request(
        &base,
        "gpt-image-1",
        "key",
        "prompt",
        &CancellationToken::new(),
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("307"));
    server.await.unwrap();
    assert!(
        tokio::time::timeout(
            Duration::from_millis(100),
            destination.accept()
        )
        .await
        .is_err()
    );

    let (base, server) = mock(format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
        MAX_RESPONSE_BYTES + 1
    ))
    .await;
    let err = request(
        &base,
        "gpt-image-1",
        "key",
        "prompt",
        &CancellationToken::new(),
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("слишком большой"));
    server.await.unwrap();
}

#[test]
fn rejects_urls_wrong_formats_and_dimensions() {
    for payload in [
        json!({"data": [{"url": "http://169.254.169.254/latest/meta-data/"}]}),
        json!({"data": [{"b64_json": "not base64"}]}),
        json!({"data": [{"b64_json": BASE64_STANDARD.encode(b"<svg onload='alert(1)'/>")}]}),
        json!({"data": [{}, {}]}),
        json!({"data": []}),
        json!({"data": [{"b64_json": BASE64_STANDARD.encode(GeneratedPng::from_image(DynamicImage::new_rgb8(1537, 1)).unwrap().bytes())}]}),
    ] {
        assert!(
            decode_response(
                &serde_json::to_vec(&payload).unwrap()
            )
            .is_err()
        );
    }
}

#[test]
fn vision_return_and_generation_are_distinct() {
    let vision = capabilities(OPENAI_API, "gpt-4o");
    assert_eq!(vision.input, ImageInput::ChatVision);
    assert_eq!(
        vision.returns,
        ImageReturn::NotSupportedByApp
    );
    assert!(!vision.generation);
    let images = capabilities(OPENAI_API, "gpt-image-1.5");
    assert_eq!(
        images.input,
        ImageInput::NotSupportedByRoute
    );
    assert_eq!(images.returns, ImageReturn::PngBase64);
    assert!(images.generation);
    for url in [
        "https://api.openai.com.evil.test/v1",
        "https://api.openai.com:8443/v1",
        "https://api.openai.com/v1?x=y",
        "http://localhost:3000/v1",
    ] {
        assert!(!is_official_openai(url));
        assert!(
            capabilities(url, "gpt-image-1").generation
        );
    }
    assert!(
        capabilities(
            "https://openrouter.ai/api/v1",
            "black-forest-labs/flux-pro"
        )
        .generation
    );
    assert!(capabilities("https://generativelanguage.googleapis.com/v1beta/openai", "imagen-3.0-generate-002").generation);
    assert!(
        !capabilities(OPENAI_API, "gpt-4o-mini").generation
    );
}

#[test]
fn image_model_cannot_fall_back_to_chat_and_chat_does_not_consume_images()
 {
    let config = ApiConfig {
        url: OPENAI_API.into(),
        model: "gpt-image-1".into(),
        key: "secret".into(),
        http_private: false,
    };
    assert!(super::super::require_chat(&config).is_err());
    for message in [
        json!({"images": [{"image_url": {"url": "http://127.0.0.1/image.png"}}], "content": "text"}),
        json!({"content": [{"type": "image_url", "image_url": {"url": "http://127.0.0.1/image.png"}}]}),
    ] {
        assert!(
            super::super::reject_chat_images(&message)
                .is_err()
        );
    }
    assert!(
        super::super::reject_chat_images(
            &json!({"content": "text"})
        )
        .is_ok()
    );
}

#[tokio::test]
async fn cancellation_interrupts_waiting_for_images_headers()
 {
    let listener =
        TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!(
        "http://{}/v1",
        listener.local_addr().unwrap()
    );
    let token = CancellationToken::new();
    let worker_token = token.clone();
    let task = tokio::spawn(async move {
        request(
            &base,
            "gpt-image-1",
            "secret",
            "prompt",
            &worker_token,
        )
        .await
    });
    let (_socket, _) = tokio::time::timeout(
        Duration::from_secs(2),
        listener.accept(),
    )
    .await
    .unwrap()
    .unwrap();
    token.cancel();
    let result =
        tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap();
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("отменена")
    );
}

#[tokio::test]
async fn public_generation_rejects_other_hosts_without_a_request()
 {
    let listener =
        TcpListener::bind("127.0.0.1:0").await.unwrap();
    let config = ApiConfig {
        url: format!(
            "http://{}/v1",
            listener.local_addr().unwrap()
        ),
        model: "gpt-image-1".into(),
        key: "secret".into(),
        http_private: false,
    };
    let err = generate(
        config,
        "prompt".into(),
        CancellationToken::new(),
    )
    .await
    .err()
    .unwrap();
    assert!(err.to_string().contains("api.openai.com/v1"));
    assert!(
        tokio::time::timeout(
            Duration::from_millis(100),
            listener.accept()
        )
        .await
        .is_err()
    );
}
