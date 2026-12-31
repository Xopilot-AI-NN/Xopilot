#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

#[cfg(all(
    feature = "dev-test",
    feature = "desktop",
    target_os = "linux"
))]
mod dev_test;
// Файл: App/main.rs
// Разработчик: DenBroLiik
// Описание: Точка входа Xopilot для Linux и Android.

#[cfg(not(any(feature = "desktop", feature = "mobile")))]
fn main() {
    #[cfg(target_os = "linux")]
    xopilot::services::snippet_runner::worker_entry();
    #[cfg(target_os = "linux")]
    xopilot::services::managed_execution::worker_entry();
    eprintln!(
        "Для запуска: cargo run -p xopilot --features desktop"
    );
}

/// Настраивает платформенное окно и запускает Dioxus.
#[cfg(any(feature = "desktop", feature = "mobile"))]
fn main() {
    #[cfg(target_os = "linux")]
    xopilot::services::snippet_runner::worker_entry();
    #[cfg(target_os = "linux")]
    xopilot::services::managed_execution::worker_entry();
    xopilot::services::app_log::init();
    xopilot::services::app_log::install_panic_hook();
    xopilot::flow_trace::begin("Запуск Xopilot");
    {
        use tracing_subscriber::prelude::*;
        let filter = tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn,xopilot=info"));
        let _ = tracing_subscriber::registry()
            .with(filter)
            .with(tracing_subscriber::fmt::layer())
            .with(xopilot::services::app_log::layer())
            .try_init();
    }
    xopilot::flow_trace::step("Настроено логирование");

    #[cfg(target_os = "android")]
    xopilot::services::startup::preload();

    let startup_head =
        include_str!("app/theme/startup.html");
    let startup_head = if cfg!(feature = "dev-test") {
        startup_head.replace(
            "xopilot-startup-color",
            "xopilot-dev-test-startup-color",
        )
    } else {
        startup_head.into()
    };

    xopilot::flow_trace::step(
        "Запуск платформенного интерфейса Dioxus",
    );

    #[cfg(not(target_os = "android"))]
    {
        let launcher = dioxus::LaunchBuilder::desktop()
        .with_cfg(
            dioxus::desktop::Config::new()
                .with_menu(None)
                .with_custom_head(startup_head)
                // Убрал системное меню WebView с пунктом исследования элементов.
                .with_disable_context_menu(true)
                .with_window(
                dioxus::desktop::WindowBuilder::new()
                    .with_title("Xopilot")
                    .with_window_icon(
                        dioxus::desktop::icon_from_memory(
                            include_bytes!(
                                "assets/icon.png"
                            ),
                        )
                        .ok(),
                    )
                    .with_inner_size(
                        dioxus::desktop::LogicalSize::new(
                            1060.0, 760.0,
                        ),
                    )
                    .with_min_inner_size(
                        dioxus::desktop::LogicalSize::new(
                            380.0, 560.0,
                        ),
                    ),
            ),
        );
        #[cfg(all(
            feature = "dev-test",
            feature = "desktop",
            target_os = "linux"
        ))]
        dev_test::launch(launcher);
        #[cfg(not(all(
            feature = "dev-test",
            feature = "desktop",
            target_os = "linux"
        )))]
        launcher.launch(xopilot::app::main::build_app_ui);
    }

    #[cfg(target_os = "android")]
    dioxus::LaunchBuilder::mobile()
        .with_cfg(
            dioxus::mobile::Config::new()
                .with_custom_head(startup_head)
                .with_disable_context_menu(!cfg!(
                    feature = "dev-test"
                )),
        )
        .launch(xopilot::app::main::build_app_ui);

    xopilot::services::app_log::record(
        "INFO",
        "app.lifecycle",
        "Xopilot exiting",
    );
    xopilot::flow_trace::end("Завершение Xopilot");
}

/// Invoked by the isolated Android service, never in the UI process.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dioxus_main_SnippetService_execute<
    'a,
>(
    mut unowned: jni::EnvUnowned<'a>,
    _service: jni::objects::JObject<'a>,
    input: jni::objects::JByteArray<'a>,
) -> jni::objects::JByteArray<'a> {
    let outcome =
        unowned.with_env(|env| -> jni::errors::Result<_> {
            if !limit_snippet_memory() {
                return env.byte_array_from_slice(&[]);
            }
            let data = env.convert_byte_array(input)?;
            env.byte_array_from_slice(
                &xopilot_snippets::execute(&data),
            )
        });
    outcome
        .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

// The isolated process has already mapped ART and the app library. Bound
// additional address space before parsing the request, including JS output.
#[cfg(target_os = "android")]
fn limit_snippet_memory() -> bool {
    let Some(pages) =
        std::fs::read_to_string("/proc/self/statm")
            .ok()
            .and_then(|line| {
                line.split_whitespace()
                    .next()?
                    .parse::<u64>()
                    .ok()
            })
    else {
        return false;
    };
    // SAFETY: sysconf takes no pointers. This process handles one job only.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if page <= 0 {
        return false;
    }
    let cap = pages
        .saturating_mul(page as u64)
        .saturating_add(192 * 1024 * 1024);
    let limit = libc::rlimit {
        rlim_cur: cap,
        rlim_max: cap,
    };
    // SAFETY: the limit is initialized and valid throughout the call.
    unsafe { libc::setrlimit(libc::RLIMIT_AS, &limit) == 0 }
}
