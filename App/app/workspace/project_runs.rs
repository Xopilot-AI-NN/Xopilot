#![allow(dead_code)]

use crate::app::i18n::tr;
use std::{path::PathBuf, sync::Arc, time::Duration};

use dioxus::prelude::*;
use uuid::Uuid;

use crate::{
    app::state::AppState,
    services::{
        execution::Stream,
        managed_execution::{
            self as execution, Event as OutputEvent, Scope,
            Session, Start, Status,
        },
        runtime,
    },
};

#[component]
pub(super) fn ProjectRuns(
    #[props(!optional)] chat: Option<i64>,
    workspace: String,
    folder: String,
) -> Element {
    let app = use_context::<Signal<AppState>>();

    let has_store = app.read().store.is_some();
    rsx! {
        section {
            class: "workspaces-panel workspaces-runs",
            "aria-label": "Запуски проекта",
            if let Some(chat) = chat.filter(|_| has_store) {
                RunsPanel { chat, workspace, folder }
            } else {
                div { class: "workbench-empty",
                    crate::app::shared::icons::build_icon { name: "terminal" }
                    p { "Откройте чат, чтобы увидеть его запуски в этом проекте." }
                }
            }
        }
    }
}

#[component]
fn RunsPanel(
    chat: i64,
    workspace: String,
    folder: String,
) -> Element {
    let app = use_context::<Signal<AppState>>();
    let can_launch = !folder.trim().is_empty();
    let scope = use_context_provider(|| {
        Arc::new(Scope {
            store: app
                .peek()
                .store
                .clone()
                .expect("Открытое хранилище"),
            chat,
            workspace,
            root: PathBuf::from(folder.trim()),
        })
    });
    let mut sessions = use_signal(|| None::<Vec<Session>>);
    let mut list_error = use_signal(String::new);
    let mut selected = use_signal(|| None::<Uuid>);
    let mut draft = use_signal(|| None::<LaunchDraft>);
    let creating = use_signal(|| false);

    let mut poll = use_future(move || {
        let scope = scope.clone();
        async move {
            loop {
                let scope = scope.clone();
                match runtime::background(async move { execution::list(&scope).await }).await {
                    Ok(mut items) => {
                        items.sort_unstable_by_key(|run| (std::cmp::Reverse(run.created_ms), run.id));
                        sessions.set(Some(items));
                        list_error.set(String::new());
                    }
                    Err(error) => list_error.set(format!("Не удалось загрузить историю: {error:#}")),
                }
                delay(Duration::from_secs(1)).await;
            }
        }
    });

    let selected_id = *selected.read();
    let history = sessions.read();
    let error = list_error.read();
    let creating_now = *creating.read();
    rsx! {
        div {
            class: "workbench-card workspaces-run-toolbar",
            div { class: "workbench-card-head",
                span { class: "workbench-card-title", "Запуски проекта" }
                span { class: "workbench-card-sub", "Текущий чат" }
            }
            div {
                class: "row workspaces-actions",
                if can_launch {
                    button {
                        class: "button workbench-primary-btn",
                        disabled: creating_now || draft.read().is_some(),
                        onclick: move |_| draft.set(Some(LaunchDraft::default())),
                        "Новый запуск Python"
                    }
                }
                button { class: "button", onclick: move |_| poll.restart(), "Обновить историю" }
            }
        }
        if !can_launch {
            p { class: "workbench-hint", "Подключите папку проекта, чтобы запустить Python." }
        }
        if draft.read().is_some() {
            LaunchForm {
                draft,
                creating,
                on_created: move |id| {
                    selected.set(Some(id));
                    poll.restart();
                },
            }
        }
        if !error.is_empty() {
            p { class: "workbench-alert", role: "status", "{error}" }
        }
        if let Some(items) = history.as_ref() {
            if items.is_empty() {
                div { class: "workbench-empty",
                    crate::app::shared::icons::build_icon { name: "terminal" }
                    p { "В этом чате ещё не было запусков проекта." }
                }
            } else {
                ul {
                    class: "workspaces-chat-list workspaces-run-history",
                    "aria-label": "История запусков",
                    for run in items {
                        li {
                            key: "{run.id}",
                            button {
                                class: "workspaces-link workspaces-chat",
                                "aria-pressed": selected_id == Some(run.id),
                                onclick: {
                                    let id = run.id;
                                    move |_| selected.set(Some(id))
                                },
                                span {
                                    strong { "{run.params.entry}" }
                                    small { "{status_label(&run.status)} · {elapsed(run.elapsed_ms)}" }
                                }
                            }
                        }
                    }
                }
            }
        } else if error.is_empty() {
            p { role: "status", "Загрузка истории…" }
        }
        for &id in selected_id.iter() {
            RunDetails {
                key: "{id}",
                id,
                rerun_disabled: !can_launch || creating_now,
                on_rerun: move |params| draft.set(Some(params)),
            }
        }
    }
}

#[derive(Clone, Default)]
struct LaunchDraft {
    command: String,
    entry: String,
    files: String,
    args: String,
}

impl LaunchDraft {
    fn from_start(start: &Start) -> Self {
        Self {
            command: String::new(),
            entry: start.entry.clone(),
            files: start.files.join("\n"),
            args: serde_json::json!(start.args).to_string(),
        }
    }

    fn params(&self) -> anyhow::Result<Start> {
        let args = if self.args.trim().is_empty() {
            Vec::new()
        } else {
            serde_json::from_str::<Vec<String>>(&self.args)
                .map_err(|error| anyhow::anyhow!("argv: введите JSON-массив строк: {error}"))?
        };
        let mut files = self
            .files
            .lines()
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let (entry, args) = if self
            .command
            .trim()
            .is_empty()
        {
            (self.entry.clone(), args)
        } else {
            let mut words = self.command.split_whitespace();
            anyhow::ensure!(
                matches!(
                    words.next(),
                    Some("python" | "python3")
                ),
                "Изолированный Runtime поддерживает только Python. Команды shell, cargo и npm не выполняются."
            );
            let entry = words.next().ok_or_else(|| anyhow::anyhow!("Укажите путь к скрипту после python"))?.to_owned();
            anyhow::ensure!(
                entry.ends_with(".py"),
                "Выберите скрипт Python, например python main.py"
            );
            if !files.contains(&entry) {
                files.insert(0, entry.clone());
            }
            (
                entry,
                words
                    .map(str::to_owned)
                    .chain(args)
                    .collect(),
            )
        };
        Ok(Start { entry, files, args })
    }
}

#[component]
fn LaunchForm(
    mut draft: Signal<Option<LaunchDraft>>,
    mut creating: Signal<bool>,
    on_created: EventHandler<Uuid>,
) -> Element {
    let app = use_context::<Signal<AppState>>();
    let scope = use_context::<Arc<Scope>>();
    let mut error = use_signal(String::new);
    let busy = *creating.read();
    let value = draft.read();
    let Some(value) = value.as_ref() else {
        return rsx! {};
    };
    rsx! {
        section {
            class: "workspaces-panel workspaces-form",
            h4 { "Параметры запуска Python" }
            label { class: "field", "Команда (Python в изоляции)"
                input { value: "{value.command}", placeholder: "python scripts/main.py", disabled: busy,
                    oninput: move |event| if let Some(value) = draft.write().as_mut() { value.command = event.value(); },
                }
            }
            small { "Аргументы с пробелами задавайте в JSON-поле. Cargo, npm и оболочка не запускаются." }
            p {
                class: "notice",
                "Вы выбираете, какие данные получит процесс. Включайте только нужные файлы и не передавайте секреты в файлах или аргументах."
            }
            label {
                class: "field",
                "Скрипт (относительный путь)"
                input {
                    disabled: busy,
                    placeholder: "scripts/main.py",
                    value: "{value.entry}",
                    onmounted: move |event| async move { let _ = event.data().set_focus(true).await; },
                    oninput: move |event| {
                        if let Some(value) = draft.write().as_mut() { value.entry = event.value(); }
                    },
                }
            }
            label {
                class: "field",
                "Разрешённые файлы (один относительный путь на строку; включите сам скрипт)"
                textarea {
                    disabled: busy,
                    value: "{value.files}",
                    oninput: move |event| {
                        if let Some(value) = draft.write().as_mut() { value.files = event.value(); }
                    },
                }
            }
            label {
                class: "field",
                "Аргументы argv (JSON-массив строк, необязательно)"
                textarea {
                    disabled: busy,
                    placeholder: r#"["--name", "два слова"]"#,
                    value: "{value.args}",
                    oninput: move |event| {
                        if let Some(value) = draft.write().as_mut() { value.args = event.value(); }
                    },
                }
            }
            if !error.read().is_empty() {
                p { role: "alert", "{error}" }
            }
            div {
                class: "row workspaces-actions",
                button {
                    class: "button primary",
                    disabled: busy,
                    onclick: move |_| {
                        if *creating.peek() || app.peek().active != Some(scope.chat) { return; }
                        let params = {
                            let draft = draft.peek();
                            let Some(draft) = draft.as_ref() else { return; };
                            match draft.params().and_then(|params| {
                                execution::validate(&params)?;
                                Ok(params)
                            }) {
                                Ok(params) => params,
                                Err(err) => { error.set(format!("{err:#}")); return; }
                            }
                        };
                        let scope = Scope {
                            store: scope.store.clone(),
                            chat: scope.chat,
                            workspace: scope.workspace.clone(),
                            root: scope.root.clone(),
                        };
                        creating.set(true);
                        error.set(String::new());
                        spawn(async move {
                            let result = runtime::background(execution::create(scope, params)).await;
                            creating.set(false);
                            match result {
                                Ok(run) => {
                                    draft.set(None);
                                    on_created.call(run.id);
                                }
                                Err(err) => error.set(format!("Не удалось создать запуск: {err:#}")),
                            }
                        });
                    },
                    if busy { "Создание запуска…" } else { "Запустить Python" }
                }
                button { class: "button", disabled: busy, onclick: move |_| draft.set(None), {tr("Отмена")} }
            }
        }
    }
}

#[derive(Default)]
struct RunOutput {
    after: u64,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

impl RunOutput {
    fn append(
        &mut self,
        mut events: Vec<OutputEvent>,
    ) -> bool {
        let after = self.after;
        events.sort_unstable_by_key(|event| event.seq);
        for event in events {
            if event.seq <= self.after {
                continue;
            }
            self.after = event.seq;
            match event.stream {
                Stream::Stdout => {
                    self.stdout.extend(event.bytes)
                }
                Stream::Stderr => {
                    self.stderr.extend(event.bytes)
                }
            }
        }
        self.after != after
    }
}

#[component]
fn RunDetails(
    id: Uuid,
    rerun_disabled: bool,
    on_rerun: EventHandler<LaunchDraft>,
) -> Element {
    let scope = use_context::<Arc<Scope>>();
    let stop_scope = scope.clone();
    let input_scope = scope.clone();
    let mut run = use_signal(|| None::<Session>);
    let mut output = use_signal(RunOutput::default);
    let mut error = use_signal(String::new);
    let mut stopping = use_signal(|| false);
    let mut stop_error = use_signal(String::new);
    let mut show_changes = use_signal(|| false);
    let mut stdin = use_signal(String::new);
    let mut stdin_closed = use_signal(|| false);
    let mut stdin_error = use_signal(String::new);
    let send_input = EventHandler::new(move |eof: bool| {
        let data = stdin.peek().as_bytes().to_vec();
        match execution::input(&input_scope, id, data, eof)
        {
            Ok(()) => {
                stdin.set(String::new());
                stdin_error.set(String::new());
                if eof {
                    stdin_closed.set(true);
                }
            }
            Err(error) => {
                stdin_error.set(format!("{error:#}"))
            }
        }
    });

    use_future(move || {
        let scope = scope.clone();
        async move {
            loop {
                let scope = scope.clone();
                let after = output.peek().after;
                let result =
                    runtime::background(async move {
                        let run =
                            execution::get(&scope, id)
                                .await?;
                        let events = execution::output(
                            &scope, id, after,
                        )
                        .await;
                        Ok::<_, anyhow::Error>((
                            run, events,
                        ))
                    })
                    .await;
                match result {
                    Ok((item, events)) => {
                        let active = item.status.active();
                        run.set(Some(item));
                        match events {
                            Ok(events) => {
                                error.set(String::new());
                                let advanced = !events.is_empty() && output.write().append(events);
                                // После завершения дочитываем вывод, в том числе если сервис отдаёт его порциями.
                                if !active && !advanced { break; }
                            }
                            Err(err) => error.set(format!("Не удалось прочитать вывод: {err:#}")),
                        }
                    }
                    Err(err) => error.set(format!("Не удалось прочитать запуск: {err:#}")),
                }
                delay(Duration::from_millis(400)).await;
            }
        }
    });

    let run = run.read();
    let error = error.read();
    let output = output.read();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let changes_open = *show_changes.read();
    rsx! {
        section {
            class: "workspaces-panel workspaces-run-detail",
            "aria-label": "Сведения о запуске",
            if let Some(run) = run.as_ref() {
                h4 { "{run.params.entry}" }
                p { code { "{id}" } }
                p {
                    "{status_label(&run.status)} · {elapsed(run.elapsed_ms)}"
                    if let Some(code) = run.exit_code { " · Код выхода: {code}" }
                }
                if let Some(reason) = run.reason.as_deref() { p { "{reason}" } }
                if let Some(bytes) = run.memory_peak_bytes {
                    small { "Пик памяти группы (срез): {bytes / 1024 / 1024} МиБ" }
                }
                if let Some(cpu) = run.cpu_usage_usec {
                    small { "Время CPU группы (срез): {cpu / 1000} мс" }
                }
                div {
                    class: "row workspaces-actions",
                    if run.status.active() {
                        button {
                            class: "button danger",
                            disabled: *stopping.read() || matches!(run.status, Status::Cancelling),
                            onclick: move |_| {
                                if *stopping.peek() { return; }
                                let scope = stop_scope.clone();
                                stopping.set(true);
                                stop_error.set(String::new());
                                spawn(async move {
                                    if let Err(err) = runtime::background(async move { execution::stop(&scope, id) }).await {
                                        stop_error.set(format!("Не удалось остановить запуск: {err:#}"));
                                        stopping.set(false);
                                    }
                                });
                            },
                            if *stopping.read() || matches!(run.status, Status::Cancelling) { "Остановка…" } else { {tr("Остановить")} }
                        }
                    } else {
                        button {
                            class: "button",
                            disabled: rerun_disabled,
                            onclick: {
                                let draft = LaunchDraft::from_start(&run.params);
                                move |_| on_rerun.call(draft.clone())
                            },
                            "Перезапустить…"
                        }
                        button {
                            class: "button",
                            "aria-expanded": changes_open,
                            onclick: move |_| show_changes.toggle(),
                            "Предложенные изменения"
                        }
                    }
                }
                if !stop_error.read().is_empty() { p { role: "status", "{stop_error}" } }
                if matches!(run.status, Status::Running) && !*stdin_closed.read() {
                    details {
                        summary { "Стандартный ввод" }
                        label {
                            class: "field",
                            "Данные stdin (без автоматического перевода строки)"
                            textarea { value: "{stdin}", oninput: move |event| stdin.set(event.value()) }
                        }
                        div {
                            class: "row workspaces-actions",
                            button { class: "button", disabled: stdin.read().is_empty(), onclick: move |_| send_input.call(false), "Передать stdin" }
                            button { class: "button", onclick: move |_| send_input.call(true), "Закрыть stdin (EOF)" }
                        }
                        if !stdin_error.read().is_empty() { p { role: "status", "{stdin_error}" } }
                    }
                }
                if changes_open { RunChanges { id } }
                div {
                    class: "workspaces-run-columns",
                    div {
                        h4 { "stdout" }
                        pre { class: "workspaces-run-text", tabindex: 0, "aria-label": "stdout",
                            if stdout.is_empty() { "Нет вывода" } else { "{stdout}" }
                        }
                    }
                    div {
                        h4 { "stderr" }
                        pre { class: "workspaces-run-text", tabindex: 0, "aria-label": "stderr",
                            if stderr.is_empty() { "Нет вывода" } else { "{stderr}" }
                        }
                    }
                }
            } else if error.is_empty() {
                p { role: "status", "Загрузка запуска…" }
            }
            if !error.is_empty() { p { role: "status", "{error}" } }
        }
    }
}

#[component]
fn RunChanges(id: Uuid) -> Element {
    let scope = use_context::<Arc<Scope>>();
    let mut changes = use_resource(move || {
        let scope = scope.clone();
        async move {
            runtime::background(async move {
                execution::changes(&scope, id).await
            })
            .await
        }
    });
    rsx! {
        section {
            class: "workspaces-run-changes",
            "aria-label": "Предложенные изменения",
            p { "Только просмотр. Эти предложения не применены к проекту." }
            match changes.read().as_ref() {
                None => rsx! { p { role: "status", "Загрузка предложений…" } },
                Some(Err(error)) => rsx! {
                    p { role: "status", "Не удалось загрузить предложения: {error:#}" }
                    button { class: "button", onclick: move |_| changes.restart(), {tr("Повторить загрузку")} }
                },
                Some(Ok(items)) if items.is_empty() => rsx! { p { "Предложений нет." } },
                Some(Ok(items)) => rsx! {
                    for change in items {
                        details {
                            key: "{change.path}",
                            class: "workspaces-panel",
                            summary {
                                code { "{change.path}" }
                                if change.conflict { " · Конфликт с текущим файлом" }
                            }
                            pre { class: "workspaces-run-text", "aria-label": "Изменённые строки", "{change_hunk(change.before.as_deref(), change.after.as_deref())}" }
                            div {
                                class: "workspaces-run-columns",
                                for (label, text, missing) in [
                                    ("До (снимок)", change.before.as_deref(), "Файла не было"),
                                    ("Предложено", change.after.as_deref(), "Удаление файла"),
                                ] {
                                    div {
                                        key: "{label}",
                                        h4 { "{label}" }
                                        if let Some(text) = text {
                                            pre { class: "workspaces-run-text", tabindex: 0, "aria-label": label,
                                                if text.is_empty() { "Пустой файл" } else { "{text}" }
                                            }
                                        } else {
                                            p { "{missing}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                },
            }
        }
    }
}

// Компактный hunk: общие начало и конец не дублируются в предпросмотре.
fn change_hunk(
    before: Option<&str>,
    after: Option<&str>,
) -> String {
    let before: Vec<_> = before
        .unwrap_or_default()
        .split_inclusive('\n')
        .collect();
    let after: Vec<_> = after
        .unwrap_or_default()
        .split_inclusive('\n')
        .collect();
    let start = before
        .iter()
        .zip(&after)
        .take_while(|(a, b)| a == b)
        .count();
    let end = before[start..]
        .iter()
        .rev()
        .zip(after[start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mut result =
        format!("@@ Строка {} @@\n", start + 1);
    for (prefix, lines) in [
        ('−', &before[start..before.len() - end]),
        ('+', &after[start..after.len() - end]),
    ] {
        for line in lines {
            if result.len() + line.len() + 8 > 8192 {
                result.push_str("… сравнение усечено");
                return result;
            }
            result.push(prefix);
            result.push(' ');
            result.push_str(line);
            if !line.ends_with('\n') {
                result.push('\n');
            }
        }
    }
    result
}

fn status_label(status: &Status) -> &'static str {
    match status {
        Status::Queued => "В очереди",
        Status::Starting => "Подготовка",
        Status::Running => "Выполняется",
        Status::Cancelling => "Остановка",
        Status::Exited => "Завершён",
        Status::Failed => "Ошибка",
        Status::TimedOut => "Превышено время",
        Status::Interrupted => "Прерван",
    }
}

fn elapsed(ms: u64) -> String {
    let seconds = ms / 1_000;
    if seconds < 60 {
        format!("{}.{:03} с", seconds, ms % 1_000)
    } else {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    }
}

async fn delay(duration: Duration) {
    runtime::background(async move {
        tokio::time::sleep(duration).await
    })
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_keeps_streams_and_exclusive_cursor_across_chunks()
     {
        let mut output = RunOutput::default();
        let event =
            |seq, stream, bytes: &[u8]| OutputEvent {
                seq,
                stream,
                bytes: bytes.to_vec(),
            };
        assert!(output.append(vec![
            event(2, Stream::Stderr, b"warning"),
            event(1, Stream::Stdout, &[0xd0]),
        ]));
        assert_eq!(output.after, 2);
        assert!(output.append(vec![
            event(2, Stream::Stderr, b"warning"),
            event(3, Stream::Stdout, &[0xb0]),
        ]));
        assert!(!output.append(vec![event(
            3,
            Stream::Stdout,
            &[0xb0]
        )]));
        assert_eq!(output.after, 3);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "а"
        );
        assert_eq!(output.stderr, b"warning");
    }

    #[test]
    fn rerun_preserves_exact_argv_and_explicit_files() {
        let start = Start {
            entry: "scripts/main.py".into(),
            files: vec![
                "scripts/main.py".into(),
                "test input.txt".into(),
            ],
            args: vec![
                "".into(),
                "two words".into(),
                "new\nline".into(),
            ],
        };
        let draft = LaunchDraft::from_start(&start);
        let params = draft.params().unwrap();
        assert_eq!(params.entry, start.entry);
        assert_eq!(params.files, start.files);
        assert_eq!(params.args, start.args);
        assert!(LaunchDraft::default().files.is_empty());
    }
}
