// Общий выбор аудиомодели в настройках и в панели звонка.
use crate::{
    app::{
        i18n::tr,
        state::{self, AppState},
    },
    services::{generation, runtime},
};
use dioxus::prelude::*;

#[component]
pub fn LiveModelChoice(id: String) -> Element {
    let mut state = use_context::<Signal<AppState>>();
    let revision = use_memo(move || {
        let app = state.read();
        (
            app.model_metadata_revision,
            app.live_model_revision,
        )
    });
    let catalog = use_resource(move || {
        let _revision = revision();
        let db = state.peek().store.clone();
        async move {
            runtime::blocking(move || {
                let db = db.ok_or_else(|| {
                    anyhow::anyhow!(
                        "Хранилище ещё не открыто"
                    )
                })?;
                Ok((
                    generation::live_choice(&db)?,
                    generation::live_models(&db)?,
                ))
            })
            .await
        }
    });
    let options = catalog.read();
    let (value, models) = match options.as_ref() {
        None => return rsx! {span { "…" }},
        Some(Err(err)) => {
            return rsx! {span { role:"alert", "{err}" }};
        }
        Some(Ok(pair)) => pair,
    };
    let mut choices = models.clone();
    let app = state.read();
    let chat = if app.model.is_empty() {
        tr("Модель не выбрана").to_owned()
    } else {
        format!(
            "{} · {}",
            if app.model_local { "LiteRT" } else { "API" },
            app.model
        )
    };
    choices.insert(
        0,
        (
            "chat".into(),
            format!("{} · {chat}", tr("Как в чате")),
        ),
    );
    if !choices.iter().any(|(key, _)| key == value) {
        choices.push((
            value.clone(),
            tr("Модель недоступна").into(),
        ));
    }
    rsx! {
        super::select::build_select {
            id,
            label:tr("Модель Live"),
            value:value.clone(),
            options:choices,
            disabled:app.saving_live_model,
            onchange:move |choice:String|{
                if state.peek().saving_live_model {return;}
                state.write().saving_live_model=true;
                // The panel can close while SQLCipher is writing.
                dioxus::core::spawn_forever(async move {
                    let result=async {
                        let store=state::store(state)?;
                        runtime::blocking(move ||store.with(|db|{
                            db.set_setting("live_model",&choice)?;
                            Ok(())
                        })).await
                    }.await;
                    {
                        let mut app=state.write();
                        app.saving_live_model=false;
                        if result.is_ok(){app.live_model_revision=app.live_model_revision.wrapping_add(1);}
                    }
                    state::report(state,result);
                });
            }
        }
    }
}
