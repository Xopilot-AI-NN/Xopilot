// Описание: Глобальное предпочтение внешнего редактора Linux.
use crate::app::i18n::tr;
use std::path::{Path, PathBuf};

use crate::{
    app::{
        shared::select::build_select,
        state::{self, AppState},
    },
    services::{
        external_editor::{self, Editor, Preference},
        runtime,
    },
};
use dioxus::prelude::*;

const EDITORS: [(Editor, &str); 4] = [
    (Editor::BuiltIn, "Встроенный редактор"),
    (Editor::VsCode, "VS Code"),
    (Editor::Zed, "Zed"),
    (Editor::Custom, "Свой редактор"),
];
const ARGS_EXAMPLE: &str = r#"["--wait", "{path}"]"#;
const PATH_PLACEHOLDER: &str = "{path}";

fn editor_key(editor: &Editor) -> &'static str {
    match editor {
        Editor::BuiltIn => "built-in",
        Editor::VsCode => "vscode",
        Editor::Zed => "zed",
        Editor::Custom => "custom",
    }
}

#[derive(Clone)]
struct Draft {
    kind: &'static str,
    program: String,
    argv: String,
    reuse_window: bool,
}

impl From<Preference> for Draft {
    fn from(preference: Preference) -> Self {
        Self {
            kind: editor_key(&preference.kind),
            program: preference.program,
            argv: if preference.args.is_empty() {
                String::new()
            } else {
                serde_json::to_string(&preference.args)
                    .expect("Строки сериализуются в JSON")
            },
            reuse_window: preference.reuse_window,
        }
    }
}

impl Draft {
    fn preference(
        &self,
    ) -> Result<Preference, &'static str> {
        let kind = EDITORS
            .into_iter()
            .find(|(kind, _)| editor_key(kind) == self.kind)
            .map(|(kind, _)| kind)
            .ok_or("Выберите редактор")?;
        let (program, args) = if matches!(
            kind,
            Editor::Custom
        ) {
            if !Path::new(&self.program).is_absolute()
                || self.program.contains('\0')
            {
                return Err(
                    "Укажите абсолютный путь к исполняемому файлу.",
                );
            }
            let args = if self.argv.trim().is_empty() {
                Vec::new()
            } else {
                serde_json::from_str::<Vec<String>>(&self.argv)
                    .map_err(|_| "Аргументы должны быть JSON-массивом строк.")?
            };
            if args.iter().any(|arg| arg.contains('\0')) {
                return Err(
                    "Аргументы не могут содержать нулевой символ.",
                );
            }
            (self.program.clone(), args)
        } else {
            (String::new(), Vec::new())
        };
        Ok(Preference {
            kind,
            program,
            args,
            reuse_window: self.reuse_window,
        })
    }
}

pub(super) struct EditorForm {
    saved: Draft,
    draft: Draft,
}

impl EditorForm {
    pub(super) fn is_dirty(&self) -> bool {
        let (draft, saved) = (&self.draft, &self.saved);
        draft.kind != saved.kind
            || (draft.kind != "built-in"
                && draft.reuse_window != saved.reuse_window)
            || (draft.kind == "custom"
                && (draft.program != saved.program
                    || draft.argv != saved.argv))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Check,
    Save,
}

#[component]
pub(super) fn build_external_editor(
    mut form: Signal<Option<EditorForm>>,
) -> Element {
    let state = use_context::<Signal<AppState>>();
    let mut load_error = use_signal(|| None::<String>);
    let mut working = use_signal(|| None::<Action>);
    let mut check = use_signal(|| {
        None::<Result<Option<PathBuf>, String>>
    });
    let mut save_status =
        use_signal(|| None::<Result<(), String>>);

    let mut load = use_future(move || async move {
        let result = async {
            let store = state::store(state)?;
            runtime::blocking(move || {
                external_editor::load(&store)
            })
            .await
        }
        .await;
        match result {
            Ok(preference) => {
                let draft = Draft::from(preference);
                form.set(Some(EditorForm {
                    saved: draft.clone(),
                    draft,
                }));
            }
            Err(error) => {
                load_error.set(Some(format!("{error:#}")))
            }
        }
    });

    let current = form.read();
    let Some(current) = current.as_ref() else {
        return rsx! {
            if let Some(error) = load_error.read().as_ref() {
                p { class: "danger", role: "alert", "Не удалось загрузить настройку редактора: {error}" }
                button { class: "button", r#type: "button", onclick: move |_| {
                    load_error.set(None);
                    load.restart();
                }, {tr("Повторить")} }
            } else {
                p { class: "notice", role: "status", "Загружаем настройку редактора…" }
            }
        };
    };
    let draft = &current.draft;
    let external = draft.kind != "built-in";
    let custom = draft.kind == "custom";
    let dirty = current.is_dirty();
    let validation = draft.preference().err();
    let action = *working.read();

    let mut edit = move |update: &dyn Fn(&mut Draft)| {
        if working.peek().is_some() {
            return;
        }
        if let Some(current) = form.write().as_mut() {
            update(&mut current.draft);
            check.set(None);
            save_status.set(None);
        }
    };
    let mut run = move |action: Action| {
        if working.peek().is_some() {
            return;
        }
        let Some(snapshot) = form
            .peek()
            .as_ref()
            .map(|value| value.draft.clone())
        else {
            return;
        };
        let Ok(preference) = snapshot.preference() else {
            return;
        };
        working.set(Some(action));
        match action {
            Action::Check => {
                check.set(None);
                spawn(async move {
                    let result =
                        runtime::blocking(move || {
                            external_editor::detect(
                                &preference,
                            )
                        })
                        .await;
                    check.set(Some(result.map_err(
                        |error| format!("{error:#}"),
                    )));
                    working.set(None);
                });
            }
            Action::Save => {
                save_status.set(None);
                spawn(async move {
                    let result = async {
                        let store = state::store(state)?;
                        runtime::blocking(move || {
                            external_editor::save(
                                &store,
                                &preference,
                            )
                        })
                        .await
                    }
                    .await;
                    if result.is_ok()
                        && let Some(current) =
                            form.write().as_mut()
                    {
                        current.saved = snapshot;
                    }
                    save_status.set(Some(result.map_err(
                        |error| format!("{error:#}"),
                    )));
                    working.set(None);
                });
            }
        }
    };

    rsx! {
        build_select {
            id: "external-editor-choice", label: tr("Редактор по умолчанию"), value: draft.kind,
            disabled: action.is_some(),
            options: EDITORS.into_iter().map(|(kind, label)| (editor_key(&kind).into(), label.into())).collect::<Vec<_>>(),
            onchange: move |value: String| {
                if let Some(key) = EDITORS.into_iter().map(|(kind, _)| editor_key(&kind)).find(|key| *key == value) {
                    edit(&|draft| draft.kind = key);
                }
            },
        }
        if custom {
            label { class: "field", "Абсолютный путь к программе"
                input {
                    value: draft.program.clone(), placeholder: "/usr/bin/my-editor",
                    spellcheck: false, disabled: action.is_some(),
                    oninput: move |event| edit(&|draft| draft.program = event.value()),
                }
            }
            label { class: "field", "Аргументы (JSON-массив строк)"
                textarea {
                    value: draft.argv.clone(), placeholder: ARGS_EXAMPLE,
                    "aria-describedby": "external-editor-argv-hint",
                    spellcheck: false, disabled: action.is_some(),
                    oninput: move |event| edit(&|draft| draft.argv = event.value()),
                }
            }
            p { class: "notice", id: "external-editor-argv-hint",
                "Необязательно. " code { {PATH_PLACEHOLDER} } " подставляет путь к файлу."
            }
        }
        if draft.kind == editor_key(&Editor::VsCode) {
            label { class: "row",
                input {
                    r#type: "checkbox", checked: draft.reuse_window, disabled: action.is_some(),
                    onchange: move |event| edit(&|draft| draft.reuse_window = event.checked()),
                }
                "Открывать в существующем окне VS Code"
            }
        }
        if let Some(error) = validation {
            p { class: "danger", "{error}" }
        }
        div { class: "row dialog-actions",
            if external {
                button {
                    class: "button", r#type: "button", disabled: action.is_some() || validation.is_some(),
                    onclick: move |_| run(Action::Check),
                    if action == Some(Action::Check) { {tr("Проверяем…")} } else { {tr("Проверить наличие")} }
                }
            }
            button {
                class: "button primary", r#type: "button", disabled: action.is_some() || !dirty || validation.is_some(),
                onclick: move |_| run(Action::Save),
                if action == Some(Action::Save) { {tr("Сохраняем…")} } else { {tr("Сохранить")} }
            }
        }
        match check.read().as_ref() {
            Some(Ok(Some(path))) => rsx! { p { class: "notice", role: "status", "Найден исполняемый файл: " code { {path.display().to_string()} } } },
            Some(Ok(None)) if custom => rsx! { p { class: "danger", role: "status", "По указанному пути не найден исполняемый файл." } },
            Some(Ok(None)) => rsx! { p { class: "notice", role: "status", "Редактор не найден. Можно сохранить настройку и установить редактор позже." } },
            Some(Err(error)) => rsx! { p { class: "danger", role: "alert", "Не удалось проверить наличие редактора: {error}" } },
            None => rsx! {},
        }
        match save_status.read().as_ref() {
            Some(Ok(())) => rsx! { p { class: "notice", role: "status", "Настройка редактора сохранена." } },
            Some(Err(error)) => rsx! { p { class: "danger", role: "alert", "Не удалось сохранить настройку редактора: {error}" } },
            None => rsx! {},
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    const CUSTOM_EDITOR: &str =
        r"C:\Program Files\My Editor\editor.exe";
    #[cfg(not(windows))]
    const CUSTOM_EDITOR: &str = "/opt/my editor/bin/editor";

    fn draft(kind: Editor) -> Draft {
        Draft::from(Preference {
            kind,
            program: CUSTOM_EDITOR.into(),
            args: Vec::new(),
            reuse_window: false,
        })
    }

    #[test]
    fn custom_requires_absolute_path_and_string_array() {
        let mut draft = draft(Editor::Custom);
        assert!(
            draft.preference().unwrap().args.is_empty()
        );

        draft.argv =
            r#"["--reuse", "{path}", "one argument", ""]"#
                .into();
        let preference = draft.preference().unwrap();
        assert_eq!(preference.program, CUSTOM_EDITOR);
        assert_eq!(
            preference.args,
            ["--reuse", "{path}", "one argument", ""]
        );

        for invalid in [
            "--reuse {path}",
            "null",
            "[42]",
            r#"["\u0000"]"#,
        ] {
            draft.argv = invalid.into();
            assert!(draft.preference().is_err());
        }
        draft.argv.clear();
        draft.program = "bin/editor".into();
        assert!(draft.preference().is_err());
    }

    #[test]
    fn preset_ignores_hidden_custom_draft() {
        let saved = draft(Editor::VsCode);
        let mut form = EditorForm {
            draft: saved.clone(),
            saved,
        };
        form.draft.kind = "custom";
        form.draft.argv = "not JSON".into();
        assert!(form.is_dirty());
        form.draft.kind = "vscode";
        assert!(!form.is_dirty());
        let preference = form.draft.preference().unwrap();
        assert!(matches!(preference.kind, Editor::VsCode));
        assert!(preference.program.is_empty());
        assert!(preference.args.is_empty());
        form.draft.reuse_window = true;
        assert!(form.is_dirty());
    }
}
