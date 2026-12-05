use mini_cfg::{parse_config, ParseError, Value};

#[test]
fn multi_level_inheritance_with_interpolation_uses_overridden_child_value() {
    let cfg = r#"
[root]
domain = "local.test"
endpoint = "https://${domain}/v1"

[staging : root]
domain = "staging.test"

[canary : staging]
canary_url = "${endpoint}/canary"
"#;
    let doc = parse_config(cfg).expect("multi-level inheritance + interpolation");
    assert_eq!(
        doc.get("staging", "endpoint"),
        Some(&Value::Str("https://staging.test/v1".into()))
    );
    assert_eq!(
        doc.get("canary", "canary_url"),
        Some(&Value::Str("https://staging.test/v1/canary".into()))
    );
}

#[test]
fn undefined_and_cyclic_variables_error_cleanly() {
    let undef = parse_config("[a]\nx = \"${nope.key}\"\n").unwrap_err();
    assert!(matches!(undef, ParseError::UndefinedVariable { .. }));

    let cyc = parse_config("[a]\nx = \"${y}\"\ny = \"${x}\"\n").unwrap_err();
    assert!(matches!(cyc, ParseError::CyclicVariable { .. }));
}

#[test]
fn unterminated_quote_is_syntax_error() {
    let err = parse_config("[a]\nx = \"unterminated\n").unwrap_err();
    assert!(matches!(err, ParseError::Syntax { .. }));
}
