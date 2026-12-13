use crate::{
    app::state::{self, AppState, Screen},
    services::{
        attachments, db::Store, project_inspection, runtime,
    },
};
use anyhow::{Context, Result, ensure};
use dioxus::prelude::*;
use std::{
    ops::Range,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Scope {
    chat: i64,
    session: u64,
    root: Option<PathBuf>,
}

pub(super) fn scope(app: &AppState) -> Option<Scope> {
    if app.screen != Screen::Chat
        || app.changing_chat
        || app.live_active
    {
        return None;
    }
    Some(Scope {
        chat: app.active?,
        session: app.session_revision,
        root: app
            .workspace
            .as_ref()
            .filter(|w| !w.folder.is_empty())
            .map(|w| PathBuf::from(&w.folder)),
    })
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Mention {
    pub range: Range<usize>,
    pub query: String,
    text: String,
}

fn at_caret(
    text: &str,
    caret_utf16: usize,
) -> Option<Mention> {
    let mut units = 0;
    let caret = text
        .char_indices()
        .map(|(index, ch)| (index, ch.len_utf16()))
        .chain([(text.len(), 0)])
        .find_map(|(index, len)| {
            let is_caret = units == caret_utf16;
            units += len;
            is_caret.then_some(index)
        })?;
    let before = &text[..caret];
    let token =
        before.rsplit(char::is_whitespace).next()?;
    let query = token.strip_prefix('@')?;
    if query.contains('@') {
        return None;
    }
    let after = &text[caret..];
    let end = caret
        + after
            .find(char::is_whitespace)
            .unwrap_or(after.len());
    Some(Mention {
        range: caret - token.len()..end,
        query: query.to_lowercase(),
        text: text.to_owned(),
    })
}

pub(super) async fn refresh(
    state: Signal<AppState>,
    mut mention: Signal<Option<Mention>>,
) {
    let initial = scope(&state.peek());
    if initial.is_none()
        || !state.peek().draft.text.contains('@')
    {
        mention.set(None);
        return;
    }
    let result = document::eval(r#"
        const field = document.getElementById('chat-prompt');
        return field && document.activeElement === field && field.selectionStart === field.selectionEnd
            ? [field.value, field.selectionStart] : null;
    "#).await;
    if initial != scope(&state.peek()) {
        return;
    }
    match result.ok().and_then(|value| {
        serde_json::from_value::<Option<(String, usize)>>(
            value,
        )
        .ok()
    }) {
        Some(Some((text, caret)))
            if text == state.peek().draft.text =>
        {
            mention.set(at_caret(&text, caret))
        }
        Some(Some(_)) => {} // The WebView and the draft have moved on to different edits.
        _ => mention.set(None),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Candidate {
    Workspace(String),
    Saved(String, String),
}

impl Candidate {
    pub fn name(&self) -> &str {
        match self {
            Self::Workspace(relative)
            | Self::Saved(relative, _) => relative,
        }
    }

    pub fn source(&self) -> &'static str {
        match self {
            Self::Workspace(_) => "Рабочее пространство",
            Self::Saved(..) => "Сохранённый материал",
        }
    }

    fn attachment(
        self,
        scope: &Scope,
    ) -> Result<(String, String)> {
        match self {
            Self::Workspace(relative) => {
                let root = scope.root.as_ref().context("Папка рабочего пространства не выбрана")?;
                let file = project_inspection::resolve(
                    root, &relative,
                )?;
                let name = Path::new(&relative)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .context(
                        "Не удалось определить имя файла",
                    )?;
                attachments::import_material(name, &file)
            }
            Self::Saved(name, path) => {
                let metadata = std::fs::metadata(&path)
                    .context(
                        "Сохранённый материал недоступен",
                    )?;
                ensure!(
                    metadata.is_file()
                        && metadata.len()
                            <= attachments::MAX_FILE_BYTES,
                    "Выберите файл до 32 МиБ"
                );
                Ok((name, path))
            }
        }
    }
}

pub(super) async fn candidates(
    store: Store,
    scope: Scope,
) -> Result<Vec<Candidate>> {
    runtime::blocking(move || {
        let mut items = store.with(|db| Ok(db.list_materials()?))?.into_iter()
            .map(|(name, path)| Candidate::Saved(name, path)).collect::<Vec<_>>();
        if let Some(root) = scope.root {
            match project_inspection::list_files(&root) {
                Ok(files) => items.extend(files.into_iter().map(Candidate::Workspace)),
                Err(error) if !items.is_empty() => tracing::warn!("Не удалось найти файлы рабочего пространства: {error:#}"),
                Err(error) => return Err(error.context("Не удалось найти файлы рабочего пространства")),
            }
        }
        Ok(items)
    }).await
}

pub(super) fn attach(
    mut state: Signal<AppState>,
    mut mention_signal: Signal<Option<Mention>>,
    expected_scope: Scope,
    mention: Mention,
    candidate: Candidate,
) {
    let original = {
        let app = state.peek();
        if app.uploading
            || app.draft.text != mention.text
            || scope(&app).as_ref() != Some(&expected_scope)
            || mention_signal.peek().as_ref()
                != Some(&mention)
        {
            return;
        }
        if app.draft.files.len() >= 10 {
            drop(app);
            state::report(
                state,
                Err(anyhow::anyhow!(
                    "К сообщению можно прикрепить до 10 файлов"
                )),
            );
            return;
        }
        app.draft.text.clone()
    };
    let store = match state::store(state) {
        Ok(store) => store,
        Err(error) => {
            state::report(state, Err(error));
            return;
        }
    };
    state.write().uploading = true;
    mention_signal.set(None);
    dioxus::core::spawn_forever(async move {
        let worker_scope = expected_scope.clone();
        let result = runtime::blocking(move || {
            candidate.attachment(&worker_scope)
        })
        .await;
        let current =
            {
                let mut app = state.write();
                if !app.store.as_ref().is_some_and(|db| {
                    db.same_database(&store)
                }) {
                    return;
                }
                app.uploading = false;
                app.active == Some(expected_scope.chat)
                    && app.session_revision
                        == expected_scope.session
            };
        if !current {
            return;
        }
        let result = async {
            let file = result?;
            let adjusted = {
                let mut app = state.write();
                if !app.draft.files.contains(&file) { app.draft.files.push(file); }
                let text = &mut app.draft.text;
                if *text == original && text.get(mention.range.clone()).is_some_and(|token| token.starts_with('@')) {
                    text.replace_range(mention.range.clone(), "");
                    Some((text.clone(), text[..mention.range.start].encode_utf16().count()))
                } else { None }
            };
            if let Some((text, caret)) = adjusted {
                document::eval(&format!(r#"
                    await new Promise(requestAnimationFrame);
                    const field = document.getElementById('chat-prompt');
                    if (field && document.activeElement === field && field.value === {}) field.setSelectionRange({caret}, {caret});
                "#, serde_json::json!(text)));
            }
            state::persist_draft(state).await
        }.await;
        state::report(state, result);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_a_mention_at_the_utf16_caret_without_matching_emails()
     {
        let text = "😀 ищи @Файл дальше";
        let caret = "😀 ищи @Фа".encode_utf16().count();
        let mention = at_caret(text, caret).unwrap();
        assert_eq!(mention.query, "фа");
        assert_eq!(&text[mention.range], "@Файл");
        assert_eq!(at_caret("@", 1).unwrap().query, "");
        assert!(at_caret("me@example", 10).is_none());
        assert!(at_caret("😀 @", 1).is_none());
    }
}
