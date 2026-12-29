# jdx-err

Unified error reporting, bounded source diagnostics, and CLI exit handling for Rust libraries and CLIs across [jdx.dev](https://jdx.dev).

`jdx-err` consolidates context chains (`eyre`/`anyhow`), source-span diagnostics (`miette`), terminal rendering (`color-eyre`), and wire-serializable diagnostics into one small crate with a zero-dependency core.

## Design Goals

- **Zero dependencies by default**: library crates (`wasm32`-safe, `build.rs`-friendly) pay no terminal, color, backtrace, or serde compile cost.
- **Data separated from rendering**: no fragile global `set_hook` race; choose `Friendly`, `Verbose`, `Compact`, `GitHubActions`, or `Json` output at render time.
- **Safe on untrusted inputs**: bounds excerpt bytes, multiline spans, line length, and related-error counts by default, and escapes ANSI/control/bidi characters in filenames and source lines.
- **Host-overridable diagnostics**: outer CLIs can inspect `err.has_code(...)` and call `replace_help(...)` or `replace_url(...)` without flattening or losing the cause chain.
- **Pairs with `thiserror`**: keep `#[derive(thiserror::Error)]` for `Display`/`source`, and add `#[derive(jdx_err::Diagnostic)]` (without `unused_assignments` lint noise).
- **Cheap CLI exit control flow**: `Report::exit(code)` and `Report::cancelled()` skip backtrace capture and survive `.wrap_err(...)`.
- **Wire-serializable**: round-trip rich diagnostics over IPC, HTTP, MCP, or helper subprocesses with `DiagnosticData` (`serde` feature).

## Feature Flags

| Feature | Default | Description |
| --- | --- | --- |
| *(none)* | yes | Core `Report`, `Result`, `Diagnostic`, `Source`, `Span`, `Label`, `Severity`, `WrapErr`, macros, silent exit & cancellation. Zero dependencies, `wasm32`-clean. |
| `derive` | no | `#[derive(Diagnostic)]` proc-macro crate (`jdx-err-derive`). |
| `render` | no | Terminal snippet renderer, `Friendly`/`Verbose`/`Compact`/`GitHubActions` formats, OSC-8 hyperlinks, redaction hook, and `Renderer::handle_exit`. |
| `backtrace` | no | Lazy, runtime-configurable `std::backtrace::Backtrace` capture and frame filtering. |
| `panic` | no | Broken-stderr-safe `PanicHook` with pre-abort cleanup callbacks, extra sections, and redaction. |
| `serde` | no | Wire-serializable `DiagnosticData` and `Mode::Json`. |
| `cli` | no | Convenience bundle (`derive` + `render` + `backtrace` + `panic`) for CLI binaries. |

## Quick Start

### In a library crate

```toml
[dependencies]
jdx-err = { version = "0.1", features = ["derive"] }
thiserror = "2"
```

```rust
use jdx_err::{Diagnostic, Source, Span};
use thiserror::Error;

#[derive(Debug, Error, Diagnostic)]
#[error("invalid TOML in config file")]
#[diagnostic(
    code(mise::config::parse_error),
    url("https://mise.jdx.dev/configuration.html")
)]
pub struct TomlParseError {
    #[source_code]
    pub src: Source,
    #[label("{message}")]
    pub span: Span,
    pub message: String,
    #[help]
    pub help: Option<String>,
}
```

### In a CLI binary

```toml
[dependencies]
jdx-err = { version = "0.1", features = ["cli", "serde"] }
```

```rust
use std::process::ExitCode;
use jdx_err::{Mode, PanicHook, Renderer, Result, WrapErr};

fn main() -> ExitCode {
    PanicHook::new()
        .app("my-cli", env!("CARGO_PKG_VERSION"))
        .issues_url("https://github.com/jdx/my-cli/issues")
        .install();

    let renderer = Renderer::new()
        .mode(Mode::Friendly)
        .footer(format!("Version: {}", env!("CARGO_PKG_VERSION")))
        .verbose_hint("Run with --verbose for more information");

    renderer.handle_exit(run())
}

fn run() -> Result<()> {
    std::fs::read_to_string("config.toml")
        .wrap_err("failed to read config.toml")?;
    Ok(())
}
```

## License

Dual-licensed under MIT or Apache-2.0.
