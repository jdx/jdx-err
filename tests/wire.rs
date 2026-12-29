#![cfg(feature = "serde")]

use jdx_err::{DiagnosticData, Severity, Source, err};

#[test]
fn diagnostic_data_json_roundtrip_rehydrates_report() {
    let original = err!("invalid syntax")
        .wrap_err("failed to parse pitchfork.toml")
        .code("pitchfork::config::parse")
        .severity(Severity::Error)
        .source_code(Source::new("pitchfork.toml", "daemon = [\n"))
        .primary_label(9..10, "unclosed array")
        .help("close the array with `]`")
        .note("parsed by daemon")
        .url("https://pitchfork.jdx.dev/configuration")
        .section("Daemon", "pid=1234")
        .exit_code(2)
        .related(err!("secondary issue").severity(Severity::Warning));

    let wire = DiagnosticData::from_report(&original);
    let json = wire.to_json_pretty().expect("serialize");
    let decoded = DiagnosticData::from_json(&json).expect("deserialize");
    assert_eq!(wire, decoded);

    let rehydrated = decoded.into_report();
    assert_eq!(rehydrated.to_string(), "failed to parse pitchfork.toml");
    assert_eq!(
        format!("{rehydrated:#}"),
        "failed to parse pitchfork.toml: invalid syntax"
    );
    assert_eq!(rehydrated.get_code(), Some("pitchfork::config::parse"));
    assert_eq!(rehydrated.help_messages(), ["close the array with `]`"]);
    assert_eq!(rehydrated.notes(), ["parsed by daemon"]);
    assert_eq!(
        rehydrated.get_url(),
        Some("https://pitchfork.jdx.dev/configuration")
    );
    assert_eq!(rehydrated.sections().len(), 1);
    assert_eq!(rehydrated.labels().len(), 1);
    assert_eq!(rehydrated.get_exit_code(), Some(2));
    assert_eq!(rehydrated.related_diagnostics().len(), 1);
    assert_eq!(
        rehydrated.related_diagnostics()[0].get_severity(),
        Severity::Warning
    );
}

#[cfg(feature = "render")]
#[test]
fn json_renderer_mode_outputs_valid_diagnostic_data() {
    use jdx_err::{Mode, Renderer};

    let report = err!("missing key").code("fnox::missing_key");
    let json = Renderer::new().mode(Mode::Json).render(&report);
    let parsed = DiagnosticData::from_json(&json).expect("valid JSON");
    assert_eq!(parsed.message, "missing key");
    assert_eq!(parsed.code.as_deref(), Some("fnox::missing_key"));
}
