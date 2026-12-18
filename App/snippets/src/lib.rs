//! Interpreters for the isolated Android process. No application services are linked here.
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
pub struct Job {
    pub language: String,
    pub code: String,
    pub args: Vec<String>,
    pub stdin: String,
}

#[derive(Default, Deserialize, Serialize)]
pub struct Reply {
    pub text: String,
    pub line: Option<usize>,
    pub error: bool,
    pub limit: bool,
}

mod rust;

pub const OUTPUT_LIMIT: usize = 32 * 1024;

impl Job {
    pub fn valid(&self) -> bool {
        self.code.len() <= 128 * 1024
            && self.stdin.len() <= 64 * 1024
            && self.args.len() <= 63
            && self.args.iter().all(|arg| {
                arg.len() <= 1024 && !arg.contains('\0')
            })
    }
}

impl Reply {
    fn append(&mut self, text: &str) {
        let room = OUTPUT_LIMIT - self.text.len();
        self.limit |= text.len() > room;
        self.text.push_str(
            &text[..text.floor_char_boundary(room)],
        );
    }
    fn fail(&mut self, message: &str) {
        self.error = true;
        self.append(message);
    }
}

pub fn execute(input: &[u8]) -> Vec<u8> {
    let mut reply = Reply::default();
    match serde_json::from_slice::<Job>(input) {
        Ok(job) if job.valid() => {
            match job.language.as_str() {
                "rhai" => reply = rhai_script(job),
                "javascript" | "typescript" => {
                    javascript(job, &mut reply)
                }
                "python" => python(job, &mut reply),
                "rust" => rust::run(&job.code, &mut reply),
                _ => reply.fail("Unsupported language"),
            }
        }
        _ => reply.fail("Invalid or oversized input"),
    }
    serde_json::to_vec(&reply)
        .expect("serializable snippet reply")
}

fn rhai_script(job: Job) -> Reply {
    use rhai::{Dynamic, Engine, EvalAltResult, Scope};
    use std::{cell::RefCell, rc::Rc};
    let result = Rc::new(RefCell::new(Reply::default()));
    let mut engine = Engine::new();
    let write = |target: Rc<RefCell<Reply>>| {
        move |s: &str| {
            let mut reply = target.borrow_mut();
            reply.append(s);
            reply.append("\n");
        }
    };
    let debug = write(result.clone());
    let check = result.clone();
    engine
        .set_max_operations(1_000_000)
        .set_max_string_size(64 * 1024)
        .set_max_array_size(4096)
        .set_max_map_size(1024)
        .set_max_call_levels(32)
        .set_max_expr_depths(64, 32)
        .on_print(write(result.clone()))
        .on_debug(move |s, _, _| debug(s))
        .on_progress(move |_| {
            check.borrow().limit.then_some(Dynamic::UNIT)
        });
    let mut scope = Scope::new();
    let argv: rhai::Array =
        job.args.into_iter().map(Dynamic::from).collect();
    scope
        .push_constant("argv", argv)
        .push_constant("stdin", job.stdin);
    let response = engine
        .eval_with_scope::<Dynamic>(&mut scope, &job.code);
    let mut reply = result.take();
    match response {
        Ok(value) if !value.is_unit() => {
            reply.append(&value.to_string())
        }
        Err(error) => {
            reply.line = error.position().line();
            reply.limit |= matches!(
                *error,
                EvalAltResult::ErrorTooManyOperations(_)
                    | EvalAltResult::ErrorDataTooLarge(..)
                    | EvalAltResult::ErrorStackOverflow(_)
            );
            reply.fail(&error.to_string());
        }
        _ => {}
    }
    reply
}

fn python(job: Job, reply: &mut Reply) {
    use monty::MontyRun;
    use monty_types::{
        ExcType, MontyObject, PrintWriter, ResourceLimits,
        ResourceTracker,
    };
    let limits = ResourceLimits {
        max_memory: Some(32 * 1024 * 1024),
        max_turn_duration: Some(
            std::time::Duration::from_secs(3),
        ),
        max_recursion_depth: 64,
        ..Default::default()
    };
    let inputs = vec![
        MontyObject::list(
            job.args.into_iter().map(MontyObject::string),
        ),
        MontyObject::string(job.stdin),
    ];
    let result = MontyRun::new(
        job.code,
        "main.py",
        vec!["argv".into(), "stdin".into()],
        Default::default(),
    )
    .and_then(|mut run| {
        run.run(
            inputs,
            ResourceTracker::new(limits),
            PrintWriter::CollectString(
                &mut reply.text,
                Some(OUTPUT_LIMIT),
            ),
        )
    });
    if let Err(error) = result {
        reply.line = error
            .traceback()
            .last()
            .map(|frame| frame.start.line as usize);
        reply.limit = matches!(
            error.exc_type(),
            ExcType::TimeoutError
                | ExcType::MemoryError
                | ExcType::RecursionError
        );
        reply.fail(&error.to_string());
    }
}

fn javascript(job: Job, reply: &mut Reply) {
    use zapcode_core::{
        ResourceLimits, Value, VmState, ZapcodeError,
        ZapcodeRun,
    };
    let limits = ResourceLimits {
        max_stack_depth: 64,
        time_limit_ms: 3000,
        ..Default::default()
    };
    let argv = Value::Array(
        job.args
            .into_iter()
            .map(|v| Value::String(v.into()))
            .collect(),
    );
    let result = ZapcodeRun::new(
        job.code,
        vec!["argv".into(), "stdin".into()],
        vec![],
        limits,
    )
    .and_then(|run| {
        run.run(vec![
            ("argv".into(), argv),
            (
                "stdin".into(),
                Value::String(job.stdin.into()),
            ),
        ])
    });
    match result {
        Ok(result) => {
            reply.append(&result.stdout);
            if !matches!(result.state, VmState::Complete(_))
            {
                reply.fail("External calls are disabled");
            }
        }
        Err(error) => {
            reply.limit = matches!(
                error,
                ZapcodeError::TimeLimitExceeded
                    | ZapcodeError::AllocationLimitExceeded
                    | ZapcodeError::MemoryLimitExceeded(_)
                    | ZapcodeError::StackOverflow(_)
            );
            reply.fail(&error.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(language: &str, code: &str) -> Reply {
        let job = Job {
            language: language.into(),
            code: code.into(),
            args: vec!["test".into()],
            stdin: "hello".into(),
        };
        let data = serde_json::to_vec(&job).unwrap();
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(move || {
                serde_json::from_slice(&execute(&data))
                    .unwrap()
            })
            .unwrap()
            .join()
            .unwrap()
    }
    #[test]
    fn all_languages() {
        for (language, source) in [
            ("rhai", "print(6 * 7);"),
            ("python", "print(sum(range(7)) * 2)"),
            ("javascript", "console.log(6 * 7);"),
            (
                "typescript",
                "const n: number = 6; console.log(n * 7);",
            ),
            (
                "rust",
                r#"fn main() { let n = 6; println!("{}", n * 7); }"#,
            ),
        ] {
            let reply = run(language, source);
            assert!(
                !reply.error,
                "{language}: {}",
                reply.text
            );
            assert_eq!(
                reply.text.trim(),
                "42",
                "{language}"
            );
        }
    }
    #[test]
    fn rust_print_literals_and_diagnostics() {
        let reply = run(
            "rust",
            r#"fn main() { print!("Пример: "); println!("{}", 6 * 7); }"#,
        );
        assert_eq!(reply.text, "Пример: 42\n");
        let reply = run(
            "rust",
            "fn main() {\n println!(\"{}\");\n}",
        );
        assert!(reply.error);
        assert_eq!(reply.line, Some(2));
    }

    #[test]
    fn invalid_jobs_are_rejected() {
        assert!(run("shell", "hello").error);
        assert!(
            run("python", &"x".repeat(128 * 1024 + 1))
                .error
        );
        assert!(
            serde_json::from_slice::<Reply>(&execute(
                b"{}"
            ))
            .unwrap()
            .error
        );
    }

    #[test]
    fn errors_and_limits() {
        let reply = run("rhai", "let x=1;\nthrow 42;");
        assert!(reply.error);
        assert_eq!(reply.line, Some(2));
        assert!(run("rhai", "loop {}").limit);
        assert!(run("rust", "fn main() { loop {} }").limit);
        assert!(
            run("python", "open('/etc/passwd').read()")
                .error
        );
        assert!(
            run(
                "javascript",
                "fetch('https://invalid.invalid')"
            )
            .error
        );
        assert!(
            run(
                "rust",
                "fn main(){ std::process::exit(0); }"
            )
            .error
        );
        let reply = run(
            "rhai",
            r#"for i in 0..20000 { print("я"); }"#,
        );
        assert!(
            reply.limit && reply.text.len() <= OUTPUT_LIMIT
        );
    }
    #[test]
    fn text_input_and_arguments() {
        for (language, source) in [
            ("rhai", "print(argv[0]+stdin);"),
            ("python", "print(argv[0]+stdin)"),
            ("javascript", "console.log(argv[0]+stdin);"),
        ] {
            let reply = run(language, source);
            assert_eq!(
                reply.text.trim(),
                "testhello",
                "{language}"
            );
        }
    }
}
