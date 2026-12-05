use mini_cfg::{parse_config, ParseError, Value};

#[test]
fn quoted_strings_preserve_hash_and_unescape_quotes() {
    let cfg = r#"
[web]
url = "https://example.com/docs#intro" # trailing comment
greeting = "say \"hello\"\nworld\\"
"#;
    let doc = parse_config(cfg).expect("parse quoted strings");
    assert_eq!(
        doc.get("web", "url"),
        Some(&Value::Str("https://example.com/docs#intro".into()))
    );
    assert_eq!(
        doc.get("web", "greeting"),
        Some(&Value::Str("say \"hello\"\nworld\\".into()))
    );
}

#[test]
fn section_inheritance_merges_and_overrides() {
    let cfg = r#"
[base]
host = "0.0.0.0"
port = 8000
workers = 2

[prod : base]
port = 443
tls = true
"#;
    let doc = parse_config(cfg).expect("parse inheritance");
    assert_eq!(doc.get("prod", "host"), Some(&Value::Str("0.0.0.0".into())));
    assert_eq!(doc.get("prod", "port"), Some(&Value::Int(443)));
    assert_eq!(doc.get("prod", "workers"), Some(&Value::Int(2)));
    assert_eq!(doc.get("prod", "tls"), Some(&Value::Bool(true)));
}

#[test]
fn variable_interpolation_same_and_cross_section() {
    let cfg = r#"
[net]
host = "api.internal"
port = 9000

[app]
base = "https://${net.host}:${net.port}"
health = "${base}/healthz"
"#;
    let doc = parse_config(cfg).expect("parse interpolation");
    assert_eq!(
        doc.get("app", "base"),
        Some(&Value::Str("https://api.internal:9000".into()))
    );
    assert_eq!(
        doc.get("app", "health"),
        Some(&Value::Str("https://api.internal:9000/healthz".into()))
    );
}

#[test]
fn detects_unknown_parent_and_cycles() {
    let err = parse_config("[a : missing]\nx = 1\n").unwrap_err();
    assert!(matches!(err, ParseError::UnknownParent { .. }));

    let cyc = parse_config("[a : b]\nx = 1\n[b : a]\ny = 2\n").unwrap_err();
    assert!(matches!(cyc, ParseError::CyclicInheritance { .. }));
}
