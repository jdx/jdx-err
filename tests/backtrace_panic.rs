#![cfg(all(feature = "backtrace", feature = "panic"))]

use std::sync::Mutex;

use jdx_err::backtrace::filter_backtrace;
use jdx_err::{
    BacktraceMode, ColorChoice, Mode, PanicHook, Renderer, Report, err, set_backtrace_mode,
};

static BT_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn backtrace_mode_controls_capture_and_skips_silent_exits() {
    let _guard = BT_LOCK.lock().unwrap();

    set_backtrace_mode(BacktraceMode::Always);
    let normal = err!("something failed");
    assert!(normal.backtrace().is_some());

    // Silent exits and cancellations NEVER capture backtraces even in Always mode.
    let exit = Report::exit(2);
    assert!(exit.backtrace().is_none());
    let cancelled = Report::cancelled();
    assert!(cancelled.backtrace().is_none());

    // `no_backtrace()` explicitly drops a captured backtrace.
    let user_err = err!("invalid flag").no_backtrace();
    assert!(user_err.backtrace().is_none());

    set_backtrace_mode(BacktraceMode::Never);
    let skipped = err!("no trace");
    assert!(skipped.backtrace().is_none());

    set_backtrace_mode(BacktraceMode::Auto);
}

#[test]
fn filter_backtrace_hides_internal_and_custom_frames() {
    let raw = "\
   0: jdx_err::report::Report::new
             at src/report.rs:42
   1: my_cli::config::load
             at src/config.rs:10
   2: tokio::runtime::park::CachedParkThread::block_on
             at tokio/src/runtime.rs:99
   3: std::rt::lang_start
             at std/src/rt.rs:1
";
    let filtered = filter_backtrace(raw, &["tokio::runtime::".to_string()]);
    assert!(filtered.contains("my_cli::config::load"), "{filtered}");
    assert!(!filtered.contains("jdx_err::report"), "{filtered}");
    assert!(!filtered.contains("tokio::runtime::"), "{filtered}");
    assert!(!filtered.contains("std::rt::lang_start"), "{filtered}");
    assert!(
        filtered.contains("3 runtime/internal frames hidden"),
        "{filtered}"
    );
}

#[test]
fn verbose_renderer_includes_filtered_backtrace() {
    let _guard = BT_LOCK.lock().unwrap();
    set_backtrace_mode(BacktraceMode::Always);
    let report = err!("boom");
    set_backtrace_mode(BacktraceMode::Auto);

    let out = Renderer::new()
        .mode(Mode::Verbose)
        .color(ColorChoice::Never)
        .render(&report);
    assert!(out.contains("Backtrace:"), "{out}");
    assert!(out.contains("Location:"), "{out}");
}

#[test]
fn panic_hook_formats_with_extra_sections_and_redaction() {
    let hook = PanicHook::new()
        .app("mise", "2026.12.21")
        .issues_url("https://github.com/jdx/mise/issues")
        .color(ColorChoice::Never)
        .extra_section(|_| Some(("Async Tasks".into(), "task-1 (running)".into())))
        .redactor(|s| s.replace("s3cr3t", "[REDACTED]"));

    let captured = std::sync::Arc::new(Mutex::new(String::new()));
    let captured_clone = std::sync::Arc::clone(&captured);

    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        *captured_clone.lock().unwrap() = hook.format_panic(info);
    }));

    let result = std::panic::catch_unwind(|| {
        panic!("token s3cr3t leaked");
    });
    std::panic::set_hook(prev);

    assert!(result.is_err());
    let text = captured.lock().unwrap().clone();
    assert!(text.contains("mise 2026.12.21 panicked"), "{text}");
    assert!(text.contains("token [REDACTED] leaked"), "{text}");
    assert!(!text.contains("s3cr3t"), "{text}");
    assert!(text.contains("Async Tasks:"), "{text}");
    assert!(text.contains("task-1 (running)"), "{text}");
    assert!(
        text.contains("https://github.com/jdx/mise/issues"),
        "{text}"
    );
}
