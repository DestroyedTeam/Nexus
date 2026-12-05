use crate::lexer::{tokenize_line, LineToken};
use crate::{Document, ParseError, Section};
use std::collections::BTreeMap;

pub fn parse_raw(input: &str) -> Result<Document, ParseError> {
    let mut sections: BTreeMap<String, Section> = BTreeMap::new();
    let mut current = "default".to_string();
    sections.insert(
        current.clone(),
        Section {
            name: current.clone(),
            parent: None,
            entries: BTreeMap::new(),
        },
    );
    for (idx, line) in input.lines().enumerate() {
        let line_no = idx + 1;
        let Some(tok) = tokenize_line(line_no, line)? else {
            continue;
        };
        match tok {
            LineToken::SectionHeader { name, parent } => {
                current = name.clone();
                sections.entry(name.clone()).or_insert_with(|| Section {
                    name,
                    parent,
                    entries: BTreeMap::new(),
                });
            }
            LineToken::KeyValue { key, value } => {
                if let Some(sec) = sections.get_mut(&current) {
                    sec.entries.insert(key, value);
                }
            }
        }
    }
    Ok(Document { sections })
}
