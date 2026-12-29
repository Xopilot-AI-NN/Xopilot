//! Управляемые Linux-запуски: история привязана к SQLCipher, чату и проекту.
use super::{
    db::{Store, read_json, write_json},
    execution::{
        Chunk, InputFrame, Stream, Termination,
        execute_managed,
    },
    project_snapshot::{Change, Proposal, Snapshot},
    runtime,
    workspace_runtime_linux::Prepared,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Component, Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{Semaphore, mpsc};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const KEY: &str = "workspace_executions_v1";
const HISTORY: usize = 24;
const ACTIVE: usize = 4;
const REVIEWS: usize = 4;
pub(crate) const INPUT_CHUNK: usize = 4096;
const PAGE: usize = 8192;
static SLOTS: Semaphore = Semaphore::const_new(2);
static REGISTRY: LazyLock<Mutex<Registry>> =
    LazyLock::new(Default::default);

#[derive(Clone)]
pub(crate) struct Scope {
    pub store: Store,
    pub chat: i64,
    pub workspace: String,
    pub root: PathBuf,
}

#[derive(
    Clone, Debug, Serialize, Deserialize, PartialEq, Eq,
)]
#[serde(deny_unknown_fields)]
pub(crate) struct Start {
    pub entry: String,
    pub files: Vec<String>,
    #[serde(default)]
    pub args: Vec<String>,
}

pub(crate) fn validate(params: &Start) -> Result<()> {
    ensure!(
        (1..=256).contains(&params.files.len()),
        "Выберите от 1 до 256 файлов"
    );
    ensure!(
        params.entry.ends_with(".py")
            && params.files.contains(&params.entry),
        "В список файлов нужно включить запускаемый скрипт .py"
    );
    let mut seen = HashSet::new();
    for path in &params.files {
        ensure!(
            path.len() <= 256
                && !path.chars().any(char::is_control)
                && !path.contains('\\')
                && path.split('/').all(|part| !matches!(
                    part,
                    "" | "." | ".."
                ))
                && Path::new(path).components().all(
                    |part| matches!(
                        part,
                        Component::Normal(_)
                    )
                )
                && seen.insert(path),
            "Ожидаются уникальные относительные пути проекта"
        );
    }
    ensure!(
        params.args.len() <= 32
            && params
                .args
                .iter()
                .all(|arg| arg.len() <= 1024
                    && !arg.contains('\0')),
        "Допускаются до 32 аргументов по 1 КиБ без нулевых байтов"
    );
    Ok(())
}

#[derive(
    Clone,
    Copy,
    Debug,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Status {
    Queued,
    Starting,
    Running,
    Cancelling,
    Exited,
    Failed,
    TimedOut,
    Interrupted,
}

impl Status {
    pub(crate) fn active(self) -> bool {
        matches!(
            self,
            Self::Queued
                | Self::Starting
                | Self::Running
                | Self::Cancelling
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Session {
    pub id: Uuid,
    pub chat: i64,
    pub workspace: String,
    pub cwd: String,
    pub executable: String,
    pub params: Start,
    pub status: Status,
    pub exit_code: Option<i32>,
    pub reason: Option<String>,
    pub elapsed_ms: u64,
    pub created_ms: u64,
    #[serde(default)]
    pub memory_peak_bytes: Option<u64>,
    #[serde(default)]
    pub cpu_usage_usec: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Event {
    pub seq: u64,
    pub stream: Stream,
    pub bytes: Vec<u8>,
}

#[derive(
    Clone, Debug, PartialEq, Eq, Serialize, Deserialize,
)]
struct Owner {
    pid: u32,
    boot: String,
    start: String,
}

impl Owner {
    fn current() -> Option<Self> {
        Self::of(std::process::id())
    }

    fn of(pid: u32) -> Option<Self> {
        let boot = std::fs::read_to_string(
            "/proc/sys/kernel/random/boot_id",
        )
        .ok()?;
        let stat = std::fs::read_to_string(format!(
            "/proc/{pid}/stat"
        ))
        .ok()?;
        let mut fields =
            stat.rsplit_once(')')?.1.split_whitespace();
        if matches!(fields.next()?, "Z" | "X") {
            return None;
        }
        // Поле 22 /proc/[pid]/stat: время старта процесса в тиках от загрузки.
        let start = fields.nth(18)?.to_owned();
        Some(Self { pid, boot, start })
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Record {
    session: Session,
    events: Vec<Event>,
    owner: Owner,
}

struct Live {
    scope: Scope,
    record: Mutex<Record>,
    started: Mutex<Option<Instant>>,
    input: Mutex<Option<mpsc::Sender<InputFrame>>>,
    cancel: CancellationToken,
}

impl Live {
    fn record(&self) -> Record {
        let mut record =
            self.record.lock().unwrap().clone();
        if record.session.status.active() {
            record.session.elapsed_ms = self.elapsed();
        }
        record
    }

    fn elapsed(&self) -> u64 {
        self.started.lock().unwrap().map_or(0, |time| {
            time.elapsed().as_millis() as u64
        })
    }

    fn set_active(&self, status: Status) {
        let mut record = self.record.lock().unwrap();
        if record.session.status.active()
            && record.session.status != Status::Cancelling
        {
            record.session.status = status;
        }
    }

    fn emit(&self, chunk: Chunk) {
        let mut record = self.record.lock().unwrap();
        let seq = record
            .events
            .last()
            .map_or(1, |event| event.seq + 1);
        // Наблюдатель получает только принятые supervisor байты (не более 32 КиБ).
        record.events.push(Event {
            seq,
            stream: chunk.stream,
            bytes: chunk.bytes,
        });
    }
}

struct Review {
    id: Uuid,
    scope: Scope,
    snapshot: Snapshot,
    proposals: Vec<Proposal>,
}

#[derive(Default)]
struct Registry {
    active: HashMap<Uuid, Arc<Live>>,
    reviews: VecDeque<Arc<Review>>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn permitted(a: &Scope, b: &Scope) -> bool {
    a.chat == b.chat
        && a.workspace == b.workspace
        && a.root == b.root
        && a.store.same_database(&b.store)
}

fn live(scope: &Scope, id: Uuid) -> Option<Arc<Live>> {
    REGISTRY
        .lock()
        .unwrap()
        .active
        .get(&id)
        .filter(|live| permitted(&live.scope, scope))
        .cloned()
}

fn owns_history(scope: &Scope, record: &Record) -> bool {
    record.session.chat == scope.chat
        && record.session.workspace == scope.workspace
}

fn persist(store: &Store, record: Record) -> Result<()> {
    store.with(|db| {
        let mut history: Vec<Record> = read_json(db, KEY)?;
        if let Some(old) = history
            .iter_mut()
            .find(|row| row.session.id == record.session.id)
        {
            *old = record;
        } else {
            history.push(record);
        }
        history.sort_by_key(|row| row.session.created_ms);
        while history.len() > HISTORY {
            let index = history
                .iter()
                .position(|row| {
                    !row.session.status.active()
                })
                .context(
                    "История заполнена активными запусками",
                )?;
            history.remove(index);
        }
        write_json(db, KEY, &history)
    })
}

pub(crate) fn recover(store: &Store) -> Result<()> {
    store.with(|db| {
        let mut history: Vec<Record> = read_json(db, KEY)?;
        let mut changed = false;
        for row in &mut history {
            if row.session.status.active() && Owner::of(row.owner.pid).as_ref() != Some(&row.owner) {
                row.session.status = Status::Interrupted;
                row.session.reason = Some("Приложение было закрыто; выполнение не возобновлялось".into());
                changed = true;
            }
        }
        if changed { write_json(db, KEY, &history)?; }
        Ok(())
    })
}

async fn save(run: &Live) -> Result<()> {
    let store = run.scope.store.clone();
    let record = run.record();
    runtime::blocking(move || persist(&store, record)).await
}

pub(crate) async fn create(
    scope: Scope,
    params: Start,
) -> Result<Session> {
    validate(&params)?;
    ensure!(
        scope.chat > 0
            && !scope.workspace.is_empty()
            && scope.root.is_absolute(),
        "Нужны чат и выбранный проект"
    );
    runtime::background(async move {
        let owner = Owner::current().context(
            "Не удалось определить владельца сессии Linux",
        )?;
        let id = Uuid::new_v4();
        let session = Session {
            id,
            chat: scope.chat,
            workspace: scope.workspace.clone(),
            cwd: "/workspace".into(),
            executable: "/usr/bin/python3".into(),
            params,
            status: Status::Queued,
            exit_code: None,
            reason: None,
            elapsed_ms: 0,
            created_ms: now_ms(),
            memory_peak_bytes: None,
            cpu_usage_usec: None,
        };
        let (sender, receiver) = mpsc::channel(8);
        let run = Arc::new(Live {
            scope,
            started: Mutex::new(None),
            cancel: CancellationToken::new(),
            record: Mutex::new(Record {
                session: session.clone(),
                events: Vec::new(),
                owner,
            }),
            input: Mutex::new(Some(sender)),
        });
        {
            let mut registry = REGISTRY.lock().unwrap();
            ensure!(
                registry.active.len() < ACTIVE,
                "Очередь запусков заполнена"
            );
            registry.active.insert(id, run.clone());
        }
        if let Err(error) = save(&run).await {
            REGISTRY.lock().unwrap().active.remove(&id);
            return Err(error);
        }
        tokio::spawn(worker(
            run,
            receiver,
            session.clone(),
        ));
        Ok(session)
    })
    .await
}

async fn worker(
    run: Arc<Live>,
    rx: mpsc::Receiver<InputFrame>,
    session: Session,
) {
    let result = launch(&run, rx, &session).await;
    let (status, exit_code, reason) =
        if run.cancel.is_cancelled() {
            (
                Status::Interrupted,
                None,
                Some("Остановлено по запросу".into()),
            )
        } else {
            match result {
            Ok(Termination::Exited(0)) => {
                (Status::Exited, Some(0), None)
            }
            Ok(Termination::Exited(code)) => (
                Status::Failed,
                Some(code),
                Some("Ненулевой код завершения".into()),
            ),
            Ok(Termination::TimedOut) => (
                Status::TimedOut,
                None,
                Some("Истекло время выполнения".into()),
            ),
            Ok(Termination::OutputLimit) => (
                Status::Failed,
                None,
                Some(
                    "Достигнут лимит stdout/stderr".into(),
                ),
            ),
            Ok(Termination::Signaled(signal)) => (
                Status::Failed,
                None,
                Some(format!(
                    "Процесс завершён сигналом {signal}"
                )),
            ),
            Ok(Termination::Cancelled) => (
                Status::Interrupted,
                None,
                Some("Выполнение прервано".into()),
            ),
            Err(error) => (
                Status::Failed,
                None,
                Some(
                    crate::services::attachments::truncate(
                        &format!("{error:#}"),
                        1024,
                    ),
                ),
            ),
        }
        };
    run.input.lock().unwrap().take();
    {
        let mut record = run.record.lock().unwrap();
        record.session.status = status;
        record.session.exit_code = exit_code;
        record.session.reason = reason;
        record.session.elapsed_ms = run.elapsed();
    }
    if let Err(error) = save(&run).await {
        tracing::error!(id = %session.id, %error, "Не удалось записать завершённый запуск");
    }
    REGISTRY.lock().unwrap().active.remove(&session.id);
}

async fn launch(
    run: &Arc<Live>,
    rx: mpsc::Receiver<InputFrame>,
    session: &Session,
) -> Result<Termination> {
    let _slot = tokio::select! {
        biased;
        _ = run.cancel.cancelled() => return Ok(Termination::Cancelled),
        slot = SLOTS.acquire() => slot?,
    };
    run.set_active(Status::Starting);
    let scope = run.scope.clone();
    let params = session.params.clone();
    let id = session.id;
    let (snapshot, prepared) =
        runtime::blocking(move || {
            let snapshot =
                Snapshot::new(&scope.root, &params.files)?;
            let prepared = Prepared::new(
                &snapshot,
                id,
                &params.entry,
                &params.args,
            )?;
            Ok((snapshot, prepared))
        })
        .await?;
    if run.cancel.is_cancelled() {
        return Ok(Termination::Cancelled);
    }
    let prepared = Arc::new(prepared);
    let command = prepared.command()?;
    *run.started.lock().unwrap() = Some(Instant::now());
    let cancel = run.cancel.clone();
    let process_run = run.clone();
    let pid = Arc::new(AtomicU32::new(0));
    let launch_pid = pid.clone();
    // Supervisor считывает вывод независимо от контрольных точек SQLCipher.
    let process = tokio::spawn(async move {
        execute_managed(
            command,
            rx,
            &|chunk| process_run.emit(chunk),
            &|pid| launch_pid.store(pid, Ordering::Relaxed),
            &cancel,
            Duration::from_secs(18),
        )
        .await
    });
    tokio::pin!(process);
    let mut tick =
        tokio::time::interval(Duration::from_millis(100));
    tick.set_missed_tick_behavior(
        tokio::time::MissedTickBehavior::Skip,
    );
    let mut checkpoint = Instant::now();
    let output = loop {
        tokio::select! {
            result = &mut process => break result,
            _ = tick.tick() => {
                if prepared.running() { run.set_active(Status::Running); }
                if let Some((memory, cpu)) = prepared.counters(pid.load(Ordering::Relaxed)) {
                    let mut record = run.record.lock().unwrap();
                    record.session.memory_peak_bytes = record.session.memory_peak_bytes.max(memory);
                    record.session.cpu_usage_usec = record.session.cpu_usage_usec.max(cpu);
                }
                if checkpoint.elapsed() >= Duration::from_secs(1) {
                    if let Err(error) = save(run).await { tracing::warn!(%id, %error, "Не записана контрольная точка запуска"); }
                    checkpoint = Instant::now();
                }
            }
        }
    };
    prepared.stop_scope().await;
    let output = output??;
    let end = match output.end {
        Termination::Exited(_) => prepared.python_end().with_context(|| {
            let details = String::from_utf8_lossy(&output.stderr);
            format!("Строгий запуск не подтвердил завершение Python: {}", details.trim())
        })?,
        other => other,
    };
    if matches!(end, Termination::Exited(_))
        && !run.cancel.is_cancelled()
    {
        let prepared = prepared.clone();
        let scope = run.scope.clone();
        match runtime::blocking(move || {
            let proposals = prepared.proposals()?;
            Ok(Arc::new(Review {
                id,
                scope,
                snapshot,
                proposals,
            }))
        })
        .await
        {
            Ok(review) => {
                let mut registry = REGISTRY.lock().unwrap();
                registry.reviews.push_back(review);
                while registry.reviews.len() > REVIEWS {
                    registry.reviews.pop_front();
                }
            }
            Err(error) => {
                tracing::warn!(%id, %error, "Нет полного отчёта об изменениях проекта")
            }
        }
    }
    Ok(end)
}

async fn history(scope: &Scope) -> Result<Vec<Record>> {
    let scope = scope.clone();
    runtime::blocking(move || {
        let history: Vec<Record> = scope.store.read(KEY)?;
        Ok(history
            .into_iter()
            .filter(|row| owns_history(&scope, row))
            .collect())
    })
    .await
}

async fn record(scope: &Scope, id: Uuid) -> Result<Record> {
    if let Some(run) = live(scope, id) {
        return Ok(run.record());
    }
    history(scope)
        .await?
        .into_iter()
        .find(|row| row.session.id == id)
        .context(
            "Нет такого запуска в текущем чате и проекте",
        )
}

pub(crate) async fn get(
    scope: &Scope,
    id: Uuid,
) -> Result<Session> {
    Ok(record(scope, id).await?.session)
}

pub(crate) async fn list(
    scope: &Scope,
) -> Result<Vec<Session>> {
    let mut rows: HashMap<_, _> = history(scope)
        .await?
        .into_iter()
        .map(|row| (row.session.id, row.session))
        .collect();
    for (id, run) in &REGISTRY.lock().unwrap().active {
        if permitted(&run.scope, scope) {
            rows.insert(*id, run.record().session);
        }
    }
    let mut rows: Vec<_> = rows.into_values().collect();
    rows.sort_by_key(|session| {
        std::cmp::Reverse((session.created_ms, session.id))
    });
    Ok(rows)
}

fn page(
    events: Vec<Event>,
    after: u64,
) -> (Vec<Event>, bool) {
    let mut pending = events
        .into_iter()
        .filter(|event| event.seq > after)
        .peekable();
    let mut result = Vec::new();
    let mut remaining = PAGE;
    while let Some(event) = pending.peek() {
        if result.len() == 128
            || event.bytes.len() > remaining
        {
            break;
        }
        remaining -= event.bytes.len();
        result.extend(pending.next());
    }
    (result, pending.peek().is_some())
}

pub(crate) async fn output_page(
    scope: &Scope,
    id: Uuid,
    after: u64,
) -> Result<(Vec<Event>, bool)> {
    Ok(page(record(scope, id).await?.events, after))
}

#[allow(dead_code)]
pub(crate) async fn output(
    scope: &Scope,
    id: Uuid,
    after: u64,
) -> Result<Vec<Event>> {
    Ok(output_page(scope, id, after).await?.0)
}

pub(crate) fn input(
    scope: &Scope,
    id: Uuid,
    data: Vec<u8>,
    eof: bool,
) -> Result<()> {
    ensure!(
        data.len() <= INPUT_CHUNK
            && (!data.is_empty() || eof),
        "Нужны данные до 4 КиБ или EOF"
    );
    let run = live(scope, id).context(
        "Запуск не активен или принадлежит другому чату",
    )?;
    ensure!(
        !run.cancel.is_cancelled(),
        "Запуск останавливается"
    );
    let mut sender = run.input.lock().unwrap();
    sender
        .as_ref()
        .context("stdin закрыт")?
        .try_send(InputFrame { data, eof })
        .map_err(|error| {
            anyhow::anyhow!(
                "stdin не принял сообщение: {}",
                match error {
                    mpsc::error::TrySendError::Full(_) =>
                        "буфер заполнен",
                    mpsc::error::TrySendError::Closed(
                        _,
                    ) => "поток закрыт",
                }
            )
        })?;
    if eof {
        sender.take();
    }
    Ok(())
}

pub(crate) fn stop(scope: &Scope, id: Uuid) -> Result<()> {
    let run = live(scope, id).context(
        "Запуск не активен или принадлежит другому чату",
    )?;
    let mut record = run.record.lock().unwrap();
    ensure!(
        record.session.status.active(),
        "Запуск уже завершён"
    );
    record.session.status = Status::Cancelling;
    run.cancel.cancel();
    Ok(())
}

pub(crate) async fn changes(
    scope: &Scope,
    id: Uuid,
) -> Result<Vec<Change>> {
    ensure!(
        !get(scope, id).await?.status.active(),
        "Дождитесь завершения запуска"
    );
    let review = REGISTRY.lock().unwrap().reviews.iter().find(|review| review.id == id && permitted(&review.scope, scope))
        .cloned().context("Отчёт недоступен: запуск не завершился штатно или снимок уже очищен")?;
    let root = scope.root.clone();
    runtime::blocking(move || {
        let candidates = review
            .proposals
            .iter()
            .map(|p| Proposal {
                path: p.path.clone(),
                content: p.content.clone(),
            })
            .collect();
        review.snapshot.collect(&root, candidates)
    })
    .await
}

/// Бинарник вызывает перед созданием UI; ветви worker не возвращаются.
pub fn worker_entry() {
    super::workspace_runtime_linux::worker_entry();
}

#[cfg(test)]
mod tests {
    use super::*;
    use advanced_xopilot::db::Database;

    fn fixture(scope: &Scope, status: Status) -> Record {
        Record {
            session: Session {
                id: Uuid::new_v4(),
                chat: scope.chat,
                workspace: scope.workspace.clone(),
                cwd: "/workspace".into(),
                executable: "/usr/bin/python3".into(),
                params: Start {
                    entry: "main.py".into(),
                    files: vec!["main.py".into()],
                    args: Vec::new(),
                },
                status,
                exit_code: None,
                reason: None,
                elapsed_ms: 37,
                created_ms: now_ms(),
                memory_peak_bytes: None,
                cpu_usage_usec: None,
            },
            owner: Owner {
                pid: u32::MAX,
                boot: String::new(),
                start: String::new(),
            },
            events: vec![Event {
                seq: 1,
                stream: Stream::Stdout,
                bytes: b"checkpoint\n".to_vec(),
            }],
        }
    }

    #[tokio::test]
    async fn encrypted_history_recovers_without_restarting_and_stays_scoped()
    -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("history.db");
        let open = || {
            Ok::<_, anyhow::Error>(Store::new(
                Database::open(&path, &"a".repeat(64))?,
            ))
        };
        let mut scope = Scope {
            store: open()?,
            chat: 12,
            workspace: "chosen".into(),
            root: dir.path().into(),
        };
        let old = fixture(&scope, Status::Running);
        let id = old.session.id;
        persist(&scope.store, old)?;
        scope.store = open()?;
        recover(&scope.store)?;
        let restored = get(&scope, id).await?;
        assert_eq!(restored.status, Status::Interrupted);
        assert_eq!(restored.elapsed_ms, 37);
        assert_eq!(
            output(&scope, id, 0).await?[0].bytes,
            b"checkpoint\n"
        );
        assert!(stop(&scope, id).is_err());
        let mut other = scope.clone();
        other.chat += 1;
        assert!(get(&other, id).await.is_err());
        assert!(list(&other).await?.is_empty());
        Ok(())
    }

    #[test]
    fn pagination_is_repeatable_and_bounded_by_bytes_and_sequence()
     {
        let events: Vec<_> = (1..=8)
            .map(|seq| Event {
                seq,
                stream: Stream::Stderr,
                bytes: vec![b'x'; 2048],
            })
            .collect();
        let (first, more) = page(events.clone(), 0);
        assert!(more);
        assert_eq!(first.len(), 4);
        let cursor = first.last().unwrap().seq;
        assert_eq!(cursor, 4);
        assert_eq!(
            page(events.clone(), cursor).0[0].seq,
            5
        );
        assert_eq!(page(events, 0).0[3].seq, cursor);
    }

    #[test]
    fn history_prunes_old_terminal_records_without_touching_live_rows()
    -> Result<()> {
        let dir = tempfile::tempdir()?;
        let scope = Scope {
            store: Store::new(Database::open(
                dir.path().join("history.db"),
                &"b".repeat(64),
            )?),
            chat: 1,
            workspace: "project".into(),
            root: dir.path().into(),
        };
        let mut pending = fixture(&scope, Status::Queued);
        pending.session.created_ms = 0;
        let id = pending.session.id;
        persist(&scope.store, pending)?;
        for i in 1..=HISTORY {
            let mut item = fixture(&scope, Status::Exited);
            item.session.created_ms = i as u64;
            persist(&scope.store, item)?;
        }
        let rows: Vec<Record> = scope.store.read(KEY)?;
        assert_eq!(rows.len(), HISTORY);
        assert_eq!(rows[0].session.id, id);
        assert_eq!(rows[1].session.created_ms, 2);
        Ok(())
    }
}
