#[cfg(target_os = "linux")]
fn main() -> anyhow::Result<()> {
    use anyhow::ensure;
    use tokio_util::sync::CancellationToken;
    use xopilot::services::{
        runtime,
        snippet_runner::{self, Language, Status},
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
        Ok(())
    })
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("Snippet smoke test is Linux-only");
}
