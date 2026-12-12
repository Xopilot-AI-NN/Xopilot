use anyhow::{Result, ensure};
use dioxus::prelude::*;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::app::shared::static_assets::CODE_EDITOR_BUNDLE;

// Keep these limits in sync with code_editor_bridge.js and the bundled editor.
const MAX_BYTES: usize = 1024 * 1024;
const MAX_CHANGES: usize = 4096;
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct EditorEdit {
    pub path: String,
    #[serde(deserialize_with = "parse_epoch")]
    pub epoch: u64,
    before_bytes: usize,
    changes: Vec<Change>,
}

#[derive(Debug, Deserialize)]
struct Change {
    from: usize,
    to: usize,
    insert: String,
}

fn parse_epoch<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<u64, D::Error> {
    String::deserialize(deserializer)?
        .parse()
        .map_err(serde::de::Error::custom)
}

impl EditorEdit {
    /// All ranges are in UTF-16 code units in `before`, not in the partially edited draft.
    /// Check `path` and `epoch` against the target buffer and apply events in receive order.
    pub(super) fn apply(
        &self,
        before: &str,
    ) -> Result<String> {
        ensure!(
            before.len() == self.before_bytes
                && before.len() <= MAX_BYTES,
            "Дельта редактора не соответствует размеру черновика"
        );
        ensure!(
            !self.changes.is_empty()
                && self.changes.len() <= MAX_CHANGES,
            "Недопустимое число изменений редактора"
        );

        let mut chars = before.char_indices().peekable();
        let mut utf16 = 0;
        let mut byte_offset = |target| {
            while utf16 < target {
                let Some((_, ch)) = chars.next() else {
                    anyhow::bail!(
                        "Координата редактора вне текста"
                    );
                };
                utf16 += ch.len_utf16();
            }
            ensure!(
                utf16 == target,
                "Координата внутри суррогатной пары UTF-16"
            );
            Ok(chars
                .peek()
                .map_or(before.len(), |&(index, _)| index))
        };

        let mut spans =
            Vec::with_capacity(self.changes.len());
        let (mut last_to, mut removed, mut inserted) =
            (0, 0, 0);
        for change in &self.changes {
            ensure!(
                change.from >= last_to
                    && change.to >= change.from,
                "Диапазоны редактора пересекаются или не упорядочены"
            );
            let start = byte_offset(change.from)?;
            let end = byte_offset(change.to)?;
            last_to = change.to;
            removed += end - start;
            ensure!(
                change.insert.len() <= MAX_BYTES - inserted,
                "Вставка редактора больше 1 МиБ"
            );
            inserted += change.insert.len();
            spans.push((start, end, &change.insert));
        }
        let size = before.len() - removed + inserted;
        ensure!(
            size <= MAX_BYTES,
            "Результат правки больше 1 МиБ"
        );
        let mut after = String::with_capacity(size);
        let mut copied = 0;
        for (start, end, insert) in spans {
            after.push_str(&before[copied..start]);
            after.push_str(insert);
            copied = end;
        }
        after.push_str(&before[copied..]);
        Ok(after)
    }
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Command<'a> {
    Start {
        id: &'a str,
        bundle: &'static str,
    },
    Open {
        path: &'a str,
        text: &'a str,
        epoch: String,
        readonly: bool,
    },
    Readonly {
        readonly: bool,
    },
    Stop,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum BridgeEvent {
    Started,
    Edit(EditorEdit),
}

/// The epoch identifies the lifetime of a draft, including reopening a closed file.
/// Ordinary input is acknowledged by the parent updating its draft, without echoing text to JS.
#[component]
pub(super) fn CodeEditor(
    path: String,
    text: String,
    epoch: u64,
    readonly: bool,
    on_edit: EventHandler<EditorEdit>,
) -> Element {
    let id = use_hook(|| {
        format!(
            "workspace-code-editor-{}",
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        )
    });
    let mut bridge = use_signal(|| None::<document::Eval>);
    let mut failed = use_signal(|| false);
    let mut sent =
        use_signal(|| None::<(String, u64, bool)>);
    let emergency_text =
        if failed() { Some(text.clone()) } else { None };
    let send_open = use_callback(
        move |(eval, path, epoch, readonly): (
            document::Eval,
            String,
            u64,
            bool,
        )| {
            eval.send(Command::Open {
                path: &path,
                text: &text,
                epoch: epoch.to_string(),
                readonly,
            })
        },
    );

    use_effect(use_reactive(
        (&path, &epoch, &readonly),
        move |(path, epoch, readonly)| {
            let Some(eval) = *bridge.read() else { return };
            let previous = sent.peek().clone();
            let result = match previous {
                Some((p, e, r))
                    if p == path && e == epoch =>
                {
                    if r == readonly {
                        return;
                    }
                    eval.send(Command::Readonly {
                        readonly,
                    })
                }
                _ => send_open.call((
                    eval,
                    path.clone(),
                    epoch,
                    readonly,
                )),
            };
            if result.is_err() {
                let _ = eval.send(Command::Stop);
                bridge.set(None);
                failed.set(true);
            } else {
                sent.set(Some((path, epoch, readonly)));
            }
        },
    ));

    use_drop(move || {
        if let Ok(value) = bridge.try_peek()
            && let Some(eval) = *value
        {
            let _ = eval.send(Command::Stop);
        }
    });

    rsx! {
        style { {include_str!("../../assets/workspace-editor/editor.css")} }
        if let Some(text) = emergency_text {
            div { class: "workspace-code-editor", "data-ready": "false", "data-editor-mode": "unavailable",
                p { class: "workspace-code-editor-status", role: "alert",
                    "Связь с редактором WebView недоступна. Текст можно скопировать; для правки заново откройте панель."
                }
                textarea { class: "workbench-input", "aria-label": "Текст файла {path}", value: text,
                    readonly: true, spellcheck: "false", wrap: "off" }
            }
        } else {
            div { id: id.clone(), class: "workspace-code-editor", "data-ready": "false", "data-editor-mode": "loading",
                onmounted: move |_| {
                    let mut eval = document::eval(include_str!("code_editor_bridge.js"));
                    if eval.send(Command::Start { id: &id, bundle: CODE_EDITOR_BUNDLE }).is_err() {
                        failed.set(true);
                        return;
                    }
                    spawn(async move {
                        let deadline = {
                            let _entered = crate::services::runtime::runtime().enter();
                            tokio::time::sleep(std::time::Duration::from_secs(5))
                        };
                        let started = tokio::select! {
                            reply = eval.recv::<BridgeEvent>() => matches!(reply, Ok(BridgeEvent::Started)),
                            _ = deadline => false,
                        };
                        if started {
                            bridge.set(Some(eval));
                            let finished = eval.join::<()>();
                            tokio::pin!(finished);
                            loop {
                                tokio::select! {
                                    // A WebView may finish eval without closing the receive stream.
                                    _ = &mut finished => break,
                                    result = eval.recv::<BridgeEvent>() => match result {
                                        Ok(BridgeEvent::Edit(edit)) => on_edit.call(edit),
                                        _ => break,
                                    },
                                }
                            }
                        }
                        let _ = eval.send(Command::Stop);
                        bridge.set(None);
                        failed.set(true);
                    });
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn delta(
        before: &str,
        changes: serde_json::Value,
    ) -> EditorEdit {
        let BridgeEvent::Edit(edit) = serde_json::from_value(json!({
            "kind": "edit", "path": "test.rs", "epoch": "18446744073709551615",
            "beforeBytes": before.len(), "changes": changes,
        })).unwrap() else { unreachable!() };
        edit
    }

    #[test]
    fn edits_original_utf16_ranges_and_preserves_untouched_crlf()
     {
        let before = "A😀B\r\nЖ";
        let edit = delta(
            before,
            json!([
                {"from": 1, "to": 3, "insert": "и"},
                {"from": 6, "to": 7, "insert": "!"},
            ]),
        );
        assert_eq!(edit.epoch, u64::MAX);
        assert_eq!(edit.path, "test.rs");
        assert_eq!(edit.apply(before).unwrap(), "AиB\r\n!");
    }

    #[test]
    fn rejects_invalid_boundaries_order_length_and_size() {
        for changes in [
            json!([{"from": 1, "to": 2, "insert": ""}]),
            json!([{"from": 2, "to": 3, "insert": ""}]),
            json!([{"from": 2, "to": 0, "insert": ""}]),
            json!([{"from": 0, "to": 2, "insert": ""}, {"from": 0, "to": 0, "insert": "x"}]),
            json!(vec![
                json!({"from": 0, "to": 0, "insert": "x"});
                MAX_CHANGES + 1
            ]),
        ] {
            assert!(
                delta("😀", changes).apply("😀").is_err()
            );
        }
        let before = "x".repeat(MAX_BYTES);
        let edit = delta(
            &before,
            json!([{"from": 0, "to": 0, "insert": "é"}]),
        );
        assert!(edit.apply(&before).is_err());
        assert!(edit.apply("x").is_err());
        assert!(delta("", json!([{"from": 0, "to": 0, "insert": "x".repeat(MAX_BYTES + 1)}])).apply("").is_err());
    }
}
