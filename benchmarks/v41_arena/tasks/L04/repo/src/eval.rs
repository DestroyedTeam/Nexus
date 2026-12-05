use crate::{Document, ParseError};

/// Resolve section inheritance (`[child : parent]`) and `${section.key}` / `${key}` interpolation.
pub fn resolve_document(doc: Document) -> Result<Document, ParseError> {
    // BUG: no inheritance resolution and no variable interpolation yet!
    Ok(doc)
}
