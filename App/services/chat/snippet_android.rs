// The host never evaluates source. The isolated service owns one job and no app state.
use super::{
    Chunk, Language, Output, Request, Status, Termination,
    UnboundedSender,
};
use crate::services::{
    android::with_context, execution::Stream,
};
use anyhow::{Result, ensure};
use jni::{
    jni_sig, jni_str,
    objects::{JByteArray, JObject, JValue},
    refs::Global,
};
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use xopilot_snippets::{Job, Reply};

struct Connection(Global<JObject<'static>>);

impl Drop for Connection {
    fn drop(&mut self) {
        if let Err(error) = with_context(|env, _| {
            env.call_method(
                &*self.0,
                jni_str!("close"),
                jni_sig!("()V"),
                &[],
            )?;
            Ok(())
        }) {
            tracing::warn!(%error, "Не удалось отключить исполнитель");
        }
    }
}

impl Connection {
    fn start(request: &[u8]) -> Result<Self> {
        with_context(|env, activity| {
            let bytes =
                env.byte_array_from_slice(request)?;
            let handle = env.call_method(
                activity, jni_str!("startSnippet"),
                jni_sig!("([B)Ldev/dioxus/main/SnippetConnection;"),
                &[JValue::Object(&bytes)],
            )?.l()?;
            ensure!(
                !handle.is_null(),
                "Android не запустил изолированный процесс"
            );
            Ok(Self(env.new_global_ref(handle)?))
        })
    }

    fn poll(&self) -> Result<Option<Reply>> {
        with_context(|env, _| {
            let result = env
                .call_method(
                    &*self.0,
                    jni_str!("poll"),
                    jni_sig!("()[B"),
                    &[],
                )?
                .l()?;
            if result.is_null() {
                return Ok(None);
            }
            let bytes =
                JByteArray::cast_local(env, result)?;
            ensure!(
                bytes.len(env)? <= 256 * 1024,
                "Слишком большой ответ исполнителя"
            );
            let data = env.convert_byte_array(bytes)?;
            ensure!(
                !data.is_empty(),
                "Изолированный процесс завершился без результата"
            );
            let reply: Reply =
                serde_json::from_slice(&data)?;
            ensure!(
                reply.text.len()
                    <= xopilot_snippets::OUTPUT_LIMIT,
                "Превышен лимит вывода"
            );
            Ok(Some(reply))
        })
    }
}

pub(super) async fn run(
    request: Request,
    token: CancellationToken,
    events: Option<UnboundedSender<Chunk>>,
) -> Result<Output> {
    static SLOT: Semaphore = Semaphore::const_new(1);
    let stopped = || Output {
        status: Status::Stopped,
        termination: Termination::Cancelled,
        line: None,
        text: String::new(),
    };
    let _slot = tokio::select! {
        biased;
        _ = token.cancelled() => return Ok(stopped()),
        slot = SLOT.acquire() => slot?,
    };
    let language = match request.language {
        Language::Rhai => "rhai",
        Language::Python => "python",
        Language::JavaScript => "javascript",
        Language::TypeScript => "typescript",
        Language::Rust => "rust",
    };
    let job = Job {
        language: language.into(),
        code: request.code,
        args: request.args,
        stdin: String::from_utf8(request.stdin)?,
    };
    ensure!(
        job.valid(),
        "Превышен размер кода, ввода или аргументов"
    );
    let bytes = serde_json::to_vec(&job)?;
    ensure!(
        bytes.len() <= 480 * 1024,
        "Превышен размер сообщения Android"
    );
    let connection = Connection::start(&bytes)?;
    let deadline =
        tokio::time::sleep(Duration::from_secs(5));
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            biased;
            _ = token.cancelled() => return Ok(stopped()),
            _ = &mut deadline => return Ok(Output {status: Status::Limit, termination: Termination::TimedOut, line: None, text: String::new()}),
            _ = tokio::time::sleep(Duration::from_millis(40)) => {}
        }
        if let Some(reply) = connection.poll()? {
            let (status, code) = if reply.limit {
                (Status::Limit, 125)
            } else if reply.error {
                (Status::Error, 1)
            } else {
                (Status::Done, 0)
            };
            if let Some(events) = events
                && !reply.text.is_empty()
            {
                let _ = events.send(Chunk {
                    stream: if reply.error {
                        Stream::Stderr
                    } else {
                        Stream::Stdout
                    },
                    bytes: reply.text.as_bytes().into(),
                });
            }
            return Ok(Output {
                status,
                termination: Termination::Exited(code),
                text: reply.text,
                line: reply.line,
            });
        }
    }
}
