#[cfg(target_os = "linux")]
fn main() -> anyhow::Result<()> {
    use anyhow::ensure;
    use std::time::Duration;
    use tokio_util::sync::CancellationToken;
    use xopilot::services::{
        execution::{Stream, Termination},
        runtime,
        snippet_runner::{self, Language, Request, Status},
    };
    snippet_runner::worker_entry();
    runtime::runtime().block_on(async {
        if std::env::args().nth(1).as_deref() == Some("--expect-unavailable") {
            ensure!(snippet_runner::available(Language::Rhai).await.is_err(), "ожидался отказ песочницы");
            let result = snippet_runner::run(Language::Rhai, "print(\"FALLBACK_EXECUTED\");".into(), CancellationToken::new()).await;
            if let Ok(value) = result {
                ensure!(value.status == Status::Error && !value.text.contains("FALLBACK_EXECUTED"), "Код запущен без изоляции");
            }
            println!("Unavailable sandbox: run rejected, no fallback");
            return Ok(());
        }
        snippet_runner::available(Language::Rhai).await?;
        let token = CancellationToken::new();
        let value = snippet_runner::run(Language::Rhai, "print(2+3);".into(), token.clone()).await?;
        ensure!(value.status == Status::Done && value.text.trim() == "5", "Rhai: {}", value.text);
        let value = snippet_runner::run(Language::Rhai, "let x = 1;\nthrow \"ошибка\";".into(), token.clone()).await?;
        ensure!(value.status == Status::Error && value.line == Some(2), "error line: {:?} {}", value.line, value.text);
        let value = snippet_runner::run(Language::Rhai, "loop {}".into(), token.clone()).await?;
        ensure!(value.status == Status::Limit, "progress limit: {}", value.text);
        let value = snippet_runner::run(Language::Rhai, "for i in 0..20000 { print(\"0123456789\"); }".into(), token.clone()).await?;
        ensure!(value.status == Status::Limit && value.text.len() <= 32768, "output limit not enforced");
        let stopped = CancellationToken::new();
        let stop = stopped.clone();
        tokio::spawn(async move { tokio::time::sleep(std::time::Duration::from_millis(5)).await; stop.cancel(); });
        let value = snippet_runner::run(Language::Rhai, "loop {}".into(), stopped).await?;
        ensure!(value.status == Status::Stopped, "cancel not observed");
        println!("Rhai: output, error line, limits and cancellation OK");
        snippet_runner::available(Language::Rust).await?;
        let value = snippet_runner::run(Language::Rust, r#"fn main(){ assert!(std::env::vars().next().is_none()); assert!(std::fs::read("/etc/passwd").is_err()); assert!(std::net::TcpStream::connect("127.0.0.1:9").is_err()); println!("{}", 4+5); }"#.into(), token.clone()).await?;
        ensure!(value.status == Status::Done && value.text.trim() == "9", "Rust sandbox: {}", value.text);
        let value = snippet_runner::run(Language::Rust, "fn main() {\n let _: u32 = \"wrong\";\n}".into(), token.clone()).await?;
        ensure!(value.status == Status::Error && value.line == Some(2), "rustc error line: {:?} {}", value.line, value.text);
        let value = snippet_runner::run(Language::Rust, "fn main() { loop { std::hint::spin_loop(); } }".into(), token).await?;
        ensure!(value.status == Status::Limit, "Rust time limit: {}", value.text);
        println!("Rust: compiler, output, isolated environment, error line and time limit OK");
        if std::env::args().nth(1).as_deref() == Some("--with-system-runtimes") {
            for (language, code) in [
                (Language::JavaScript, "console.log(process.argv[2])"),
                (Language::TypeScript, "const word: string = process.argv[2]; console.log(word)"),
            ] {
                snippet_runner::available(language).await?;
                let output = snippet_runner::run_streaming(Request {
                    language, code: code.into(), args: vec!["два слова".into()], stdin: Vec::new(),
                }, CancellationToken::new(), None).await?;
                ensure!(output.termination == Termination::Exited(0) && output.text.trim() == "два слова", "{language:?}: {}", output.text);
            }
            snippet_runner::available(Language::Python).await?;
            let stop = CancellationToken::new();
            let cancel = stop.clone();
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let job = tokio::spawn(snippet_runner::run_streaming(Request {
                language: Language::Python,
                code: "import sys, time\nprint(sys.argv[1] + ':' + input())\nprint('stderr', file=sys.stderr)\ntime.sleep(30)".into(),
                args: vec!["two words".into()],
                stdin: b"input\n".to_vec(),
            }, stop, Some(tx)));
            tokio::time::timeout(Duration::from_secs(2), async {
                let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
                while let Some(chunk) = rx.recv().await {
                    match chunk.stream {
                        Stream::Stdout => stdout.extend(chunk.bytes),
                        Stream::Stderr => stderr.extend(chunk.bytes),
                    }
                    if stdout == b"two words:input\n" && stderr == b"stderr\n" { break; }
                }
                ensure!(stdout == b"two words:input\n" && stderr == b"stderr\n", "Unexpected stream: {:?} {:?}", stdout, stderr);
                ensure!(!job.is_finished(), "No live output before exit");
                Ok::<_, anyhow::Error>(())
            }).await??;
            cancel.cancel();
            ensure!(job.await??.termination == Termination::Cancelled, "Missing cancellation");
            let output = snippet_runner::run(Language::Python, "import time; time.sleep(30)".into(), CancellationToken::new()).await?;
            ensure!(output.termination == Termination::TimedOut, "Missing wall-clock timeout: {}", output.text);
            let outside = tempfile::NamedTempFile::new()?;
            let host_listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
            let code = format!("import os, socket\nassert 'HOME' not in os.environ and 'PATH' not in os.environ\nos.symlink({}, '/tmp/link')\nassert not os.path.exists('/tmp/link') and not os.path.exists('/etc/passwd')\nassert socket.socket().connect_ex(('127.0.0.1', {})) != 0\nraise SystemExit(7)", serde_json::to_string(outside.path())?, host_listener.local_addr()?.port());
            let output = snippet_runner::run(Language::Python, code, CancellationToken::new()).await?;
            ensure!(output.termination == Termination::Exited(7) && output.status == Status::Error, "Isolation or exit code: {}", output.text);
            println!("Python/JS/TS: interpreter, argv, stdin, live stdout/stderr, cancellation, timeout, isolation and non-zero status OK");
        }
        Ok(())
    })
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("Snippet smoke test is Linux-only");
}
