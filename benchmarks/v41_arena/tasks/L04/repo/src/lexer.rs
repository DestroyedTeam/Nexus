use crate::{ParseError, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineToken {
    SectionHeader { name: String, parent: Option<String> },
    KeyValue { key: String, value: Value },
}

pub fn tokenize_line(line_no: usize, raw: &str) -> Result<Option<LineToken>, ParseError> {
    // BUG: naive comment split corrupts '#' inside double-quoted strings!
    let stripped = raw.split('#').next().unwrap_or("").trim();
    if stripped.is_empty() {
        return Ok(None);
    }
    if stripped.starts_with('[') && stripped.ends_with(']') {
        let inner = stripped[1..stripped.len() - 1].trim();
        if inner.is_empty() {
            return Err(ParseError::Syntax {
                line: line_no,
                message: "empty section header".into(),
            });
        }
        // BUG: ignores `: parent` inheritance syntax
        return Ok(Some(LineToken::SectionHeader {
            name: inner.to_string(),
            parent: None,
        }));
    }
    let Some((k, v)) = stripped.split_once('=') else {
        return Err(ParseError::Syntax {
            line: line_no,
            message: format!("expected key = value, got {stripped:?}"),
        });
    };
    let key = k.trim();
    let val_raw = v.trim();
    if key.is_empty() {
        return Err(ParseError::Syntax {
            line: line_no,
            message: "empty key".into(),
        });
    }
    let value = parse_value(line_no, val_raw)?;
    Ok(Some(LineToken::KeyValue {
        key: key.to_string(),
        value,
    }))
}

fn parse_value(_line_no: usize, raw: &str) -> Result<Value, ParseError> {
    if raw == "true" {
        return Ok(Value::Bool(true));
    }
    if raw == "false" {
        return Ok(Value::Bool(false));
    }
    if let Ok(n) = raw.parse::<i64>() {
        return Ok(Value::Int(n));
    }
    if raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2 {
        // BUG: does not unescape \" \\ \n
        return Ok(Value::Str(raw[1..raw.len() - 1].to_string()));
    }
    Ok(Value::Str(raw.to_string()))
}
