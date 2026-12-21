use super::*;
use serde_json::json;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::mpsc,
};

fn test_store() -> Store {
    Store::new(
        Database::open(":memory:", &"1".repeat(64))
            .unwrap(),
    )
}

async fn server(
    responses: Vec<(u16, String)>,
) -> (String, mpsc::UnboundedReceiver<String>) {
    let listener =
        TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "http://{}/v1",
        listener.local_addr().unwrap()
    );
    let (observed, requests) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        for (status, body) in responses {
            let (mut stream, _) =
                listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                if stream
                    .read_buf(&mut request)
                    .await
                    .unwrap()
                    == 0
                {
                    return;
                }
            }
            observed
                .send(String::from_utf8(request).unwrap())
                .unwrap();
            let reply = format!(
                "HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream
                .write_all(reply.as_bytes())
                .await
                .unwrap();
        }
    });
    (url, requests)
}

fn connected_id(outcome: ConnectResult) -> String {
    match outcome {
        ConnectResult::Connected { id, .. } => id,
        ConnectResult::Unsupported(reason) => {
            panic!("Expected catalog: {reason}")
        }
    }
}

#[tokio::test]
async fn provider_catalog_is_cached_once_and_refresh_preserves_visibility()
-> Result<()> {
    let first = json!({"data": (0..540).map(|index| json!({
        "id": format!("fixture-{index}"),
        "name": format!("Readable model {index}")
    })).collect::<Vec<_>>()});
    let next = json!({"data": [
        {"id":"fixture-539","name":"Renamed model"},
        {"id":"new-model"},
        {"id":"new-model","name":"Duplicate"},
    ]});
    let (url, mut requests) = server(vec![
        (200, first.to_string()),
        (200, next.to_string()),
    ])
    .await;
    let store = test_store();
    let mut config = ApiConfig {
        url,
        key: "old-fixture-key".into(),
        ..ApiConfig::default()
    };
    let id = connected_id(
        connect_provider(
            store.clone(),
            None,
            String::new(),
            config.clone(),
        )
        .await?,
    );
    let initial =
        requests.recv().await.unwrap().to_lowercase();
    assert!(initial.starts_with("get /v1/models "));
    assert!(
        initial.contains(
            "authorization: bearer old-fixture-key"
        )
    );
    assert!(!is_api_selected(&store)?);

    let models = catalog_models(&store, false)?;
    assert_eq!(models.len(), 540);
    let chosen = models
        .iter()
        .find(|entry| entry.saved.model == "fixture-539")
        .unwrap();
    assert_eq!(chosen.name, "Readable model 539");
    assert_eq!(chosen.provider_id, id);
    let model_id = chosen.saved.id.clone();
    assert_eq!(saved_models(&store)?.len(), 540);
    assert!(requests.try_recv().is_err());
    let registry = store.with(|db| {
        Ok(db.get_setting(SAVED_MODELS_KEY)?.unwrap())
    })?;
    assert_eq!(
        registry.matches("old-fixture-key").count(),
        1
    );
    select_saved_model(&store, &model_id)?;
    assert_eq!(
        selected_configuration(&store)?.key,
        "old-fixture-key"
    );
    set_model_hidden(&store, &model_id, true)?;
    assert_eq!(saved_models(&store)?.len(), 539);
    assert!(!is_api_selected(&store)?);
    assert!(select_saved_model(&store, &model_id).is_err());

    config.key = "new-fixture-key".into();
    assert_eq!(
        connected_id(
            connect_provider(
                store.clone(),
                Some(id.clone()),
                String::new(),
                config
            )
            .await?
        ),
        id
    );
    assert!(
        requests
            .recv()
            .await
            .unwrap()
            .to_lowercase()
            .contains(
                "authorization: bearer new-fixture-key"
            )
    );
    let available = catalog_models(&store, true)?;
    assert_eq!(available.len(), 2);
    let hidden = available
        .iter()
        .find(|entry| entry.hidden)
        .unwrap();
    assert_eq!(hidden.saved.id, model_id);
    assert_eq!(hidden.name, "Renamed model");
    set_model_hidden(&store, &model_id, false)?;
    select_saved_model(&store, &model_id)?;
    assert_eq!(
        selected_configuration(&store)?.key,
        "new-fixture-key"
    );

    let chat = store.with(|db| {
        let chat = db.create_chat("История подключения")?;
        db.append_chat_message(
            chat,
            "ai",
            "Сохранённый ответ",
            None,
            &[],
            None,
            false,
        )?;
        Ok(chat)
    })?;
    disconnect_provider(&store, &id)?;
    assert_eq!(
        store.with(|db| Ok(db.get_messages(chat)?))?[0]
            .content,
        "Сохранённый ответ"
    );
    assert!(saved_models(&store)?.is_empty());
    assert!(select_saved_model(&store, &model_id).is_err());
    assert!(!is_api_selected(&store)?);
    assert!(provider_key(&store, &id).is_err());
    Ok(())
}

#[test]
fn migration_preserves_model_ids_provider_accounts_and_onefast_catalog()
-> Result<()> {
    let store = test_store();
    store.with(|db| {
        db.set_setting(SAVED_MODELS_KEY, &json!({
            "current": "original-one",
            "models": [
                {"id":"original-one","config":{"url":onefast::ENDPOINT,"key":"sk-first","model":"claude"}},
                {"id":"original-two","config":{"url":onefast::ENDPOINT,"key":"sk-first","model":"gemini"}},
                {"id":"another-account","config":{"url":onefast::ENDPOINT,"key":"sk-second","model":"gpt"}}
            ]
        }).to_string())?;
        db.set_setting(PROVIDER_KEY, "api")?;
        db.set_setting(OLD_ONEFAST_KEY, "sk-first")?;
        db.set_setting(OLD_ONEFAST_CATALOG, r#"["claude","qwen"]"#)?;
        Ok(())
    })?;
    let models = catalog_models(&store, false)?;
    assert_eq!(models.len(), 4);
    assert_eq!(models[0].saved.id, "original-one");
    assert!(models[0].saved.selected);
    assert_eq!(
        models[0].provider_id,
        models[1].provider_id
    );
    assert_ne!(
        models[0].provider_id,
        models[2].provider_id
    );
    assert_eq!(
        selected_configuration(&store)?.key,
        "sk-first"
    );
    select_saved_model(&store, "another-account")?;
    assert_eq!(
        selected_configuration(&store)?.key,
        "sk-second"
    );
    let raw = store.with(|db| {
        assert_eq!(
            db.get_setting(OLD_ONEFAST_KEY)?.as_deref(),
            Some("")
        );
        Ok(db.get_setting(SAVED_MODELS_KEY)?.unwrap())
    })?;
    assert_eq!(raw.matches("sk-first").count(), 1);
    assert_eq!(raw.matches("sk-second").count(), 1);
    Ok(())
}

#[tokio::test]
async fn manual_fallback_requires_an_unsupported_catalog()
-> Result<()> {
    let (url, mut requests) = server(vec![
        (401, "{}".into()),
        (404, "{}".into()),
        (404, "{}".into()),
    ])
    .await;
    let store = test_store();
    let mut config = ApiConfig {
        url,
        ..ApiConfig::default()
    };
    assert!(
        connect_provider(
            store.clone(),
            None,
            String::new(),
            config.clone()
        )
        .await
        .is_err()
    );
    assert!(providers(&store)?.is_empty());
    assert!(matches!(
        connect_provider(
            store.clone(),
            None,
            String::new(),
            config.clone()
        )
        .await?,
        ConnectResult::Unsupported(_)
    ));
    assert!(providers(&store)?.is_empty());
    config.model = "manual-model".into();
    let id = connected_id(
        connect_provider(
            store.clone(),
            None,
            String::new(),
            config.clone(),
        )
        .await?,
    );
    assert_eq!(providers(&store)?[0].catalog, Some(false));
    config.model = "second-model".into();
    assert_eq!(
        connected_id(
            connect_provider(
                store.clone(),
                Some(id),
                String::new(),
                config
            )
            .await?
        ),
        providers(&store)?[0].id
    );
    assert_eq!(saved_models(&store)?.len(), 2);
    for _ in 0..3 {
        assert!(requests.recv().await.is_some());
    }
    assert!(requests.try_recv().is_err());
    Ok(())
}

#[tokio::test]
async fn two_accounts_keep_separate_models_and_credentials()
-> Result<()> {
    let body =
        json!({"data":[{"id":"same-model"}]}).to_string();
    let (url, mut requests) =
        server(vec![(200, body); 5]).await;
    let store = test_store();
    let cfg = |key: &str| ApiConfig {
        url: url.clone(),
        key: key.into(),
        ..Default::default()
    };
    let a = connected_id(
        connect_provider(
            store.clone(),
            None,
            "Home".into(),
            cfg("first-fixture"),
        )
        .await?,
    );
    let b = connected_id(
        connect_provider(
            store.clone(),
            None,
            "Work".into(),
            cfg("second-fixture"),
        )
        .await?,
    );
    assert_ne!(a, b);
    let models = saved_models(&store)?;
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].account, "Home");
    assert_eq!(models[1].account, "Work");
    select_saved_model(&store, &models[0].id)?;
    assert!(
        selected_configuration(&store)?.key
            == "first-fixture"
    );
    assert!(
        saved_configuration(&store, &models[1].id)?.key
            == "second-fixture"
    );
    refresh_provider(store.clone(), b.clone()).await?;
    assert!(
        connect_provider(
            store.clone(),
            Some(b.clone()),
            "Work".into(),
            cfg("first-fixture")
        )
        .await
        .is_err()
    );
    disconnect_provider(&store, &a)?;
    assert!(
        saved_configuration(&store, &models[0].id).is_err()
    );
    assert!(
        saved_configuration(&store, &models[1].id)?.key
            == "second-fixture"
    );
    let c = connected_id(
        connect_provider(
            store.clone(),
            None,
            "New".into(),
            cfg("third-fixture"),
        )
        .await?,
    );
    assert_ne!(a, c);
    assert!(
        saved_configuration(&store, &models[0].id).is_err()
    );
    for key in [
        "first-fixture",
        "second-fixture",
        "second-fixture",
        "first-fixture",
        "third-fixture",
    ] {
        assert!(
            requests
                .recv()
                .await
                .unwrap()
                .to_lowercase()
                .contains(&format!("bearer {key}"))
        );
    }
    Ok(())
}
