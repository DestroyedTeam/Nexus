use mini_cfg::{parse_config, Value};

#[test]
fn basic_sections_and_primitives_remain_compatible() {
    let cfg = r#"
# top comment
env = dev
[server]
port = 8080
tls = true
host = "127.0.0.1"
"#;
    let doc = parse_config(cfg).expect("parse basic config");
    assert_eq!(doc.get("default", "env"), Some(&Value::Str("dev".into())));
    assert_eq!(doc.get("server", "port"), Some(&Value::Int(8080)));
    assert_eq!(doc.get("server", "tls"), Some(&Value::Bool(true)));
    assert_eq!(doc.get("server", "host"), Some(&Value::Str("127.0.0.1".into())));
}
