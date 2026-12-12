use super::*;
use crate::services::api_chat::{self, ApiConfig};
use advanced_xopilot::db::Database;

fn configuration(url: &str) -> CompatibleConfig {
    CompatibleConfig {
        url: url.into(),
        model: "studio/image-v2".into(),
        key: "image-only-test-key".into(),
    }
}

#[test]
fn compatible_mode_persists_separately_and_can_be_removed()
-> Result<()> {
    let tmp = tempfile::tempdir()?;
    let db = tmp.path().join("settings.db");
    let chat = ApiConfig {
        url: "https://chat.example.com/v1".into(),
        model: "chat-model".into(),
        key: "chat-only-test-key".into(),
        http_private: false,
    };
    {
        let store =
            Store::new(Database::open(&db, "db-key")?);
        api_chat::save_configuration(&store, &chat)?;
        assert!(active(&store)?.is_none());
        activate(
            &store,
            configuration(
                "https://images.example.com/gateway/v1/",
            ),
        )?;
        assert_eq!(
            api_chat::selected_configuration(&store)?,
            chat
        );
    }
    let store = Store::new(Database::open(&db, "db-key")?);
    let custom = active(&store)?.unwrap();
    assert_eq!(
        custom.endpoint(),
        "https://images.example.com/gateway/v1/images/generations"
    );
    assert_eq!(custom.model, "studio/image-v2");
    assert_eq!(custom.key, "image-only-test-key");
    disable(&store)?;
    assert!(active(&store)?.is_none());
    assert_eq!(
        api_chat::selected_configuration(&store)?,
        chat
    );
    Ok(())
}

#[test]
fn compatible_endpoint_rejects_non_public_forms_before_resolving_dns()
 {
    for url in [
        "http://images.example.com/v1",
        "https://localhost/v1",
        "https://photo.local/v1",
        "https://127.0.0.1/v1",
        "https://0x7f000001/v1",
        "https://[::1]/v1",
        "https://images.example.com:8443/v1",
        "https://user@images.example.com/v1",
        "https://images.example.com/v1?key=x",
        "https://images.example.com/v1#target",
        "https://images.example.com/v1/images/generations",
    ] {
        assert!(
            configuration(url).checked().is_err(),
            "{url}"
        );
    }
}

#[test]
fn dns_pin_rejects_mixed_private_and_special_addresses() {
    let public = "8.8.8.8:443".parse().unwrap();
    assert_eq!(
        public_addresses([public]).unwrap(),
        vec![public]
    );
    for address in [
        "127.0.0.1:443",
        "169.254.169.254:443",
        "100.100.100.200:443",
        "10.0.0.1:443",
        "192.168.1.1:443",
        "[::ffff:127.0.0.1]:443",
        "[fc00::1]:443",
        "[2002:7f00:1::1]:443",
        "[::1]:443",
        "8.8.8.8:80",
    ] {
        assert!(
            public_addresses([
                public,
                address.parse().unwrap()
            ])
            .is_err(),
            "{address}"
        );
    }
}

#[tokio::test]
async fn compatible_api_does_not_fall_back_after_validation_failure()
 {
    // The local fixture must be rejected before attempting HTTP or falling back to OpenAI.
    let listener =
        tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap();
    let config = configuration(&format!(
        "https://{}/v1",
        listener.local_addr().unwrap()
    ));
    let result = tokio::time::timeout(
        Duration::from_secs(1),
        generate(
            config,
            "A blue square".into(),
            CancellationToken::new(),
        ),
    )
    .await
    .unwrap();
    assert!(
        result
            .err()
            .unwrap()
            .to_string()
            .contains("публичный домен")
    );
    assert!(
        tokio::time::timeout(
            Duration::from_millis(100),
            listener.accept()
        )
        .await
        .is_err()
    );
}
