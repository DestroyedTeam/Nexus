use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ToolError {
    #[error("path '{path}' escapes workspace root '{workspace_root}'")]
    WorkspaceEscape {
        path: String,
        workspace_root: PathBuf,
    },

    #[error("file not found: {0}")]
    FileNotFound(PathBuf),

    #[error("ERR_NEXUSIGNORE_DENIED: access to ignored path '{0}' is denied")]
    NexusIgnoreDenied(PathBuf),

    #[error("file already exists for create op: {0}")]
    FileAlreadyExists(PathBuf),

    #[error("binary file cannot be read as UTF-8 text: {0}")]
    BinaryFileUnsupported(PathBuf),

    #[error("corrupt or truncated media '{path}' ({format}): {reason}")]
    CorruptOrTruncatedMedia {
        path: PathBuf,
        format: String,
        reason: String,
    },

    #[error("optimistic BLAKE3 CAS mismatch on '{path}': expected {expected}, actual {actual}")]
    CasMismatch {
        path: String,
        expected: String,
        actual: String,
    },

    #[error("duplicate target path in atomic batch: {0}")]
    DuplicatePathInBatch(String),

    #[error(
        "hashline drift conflict on '{path}' at line {line}: expected tag #{expected_tag}, actual #{actual_tag}. Context:\n{fresh_context}"
    )]
    HashlineDriftConflict {
        path: String,
        line: usize,
        expected_tag: String,
        actual_tag: String,
        fresh_context: String,
    },

    #[error("invalid hashline span {start_line}..={end_line} (file has {total_lines} lines)")]
    InvalidLineSpan {
        start_line: usize,
        end_line: usize,
        total_lines: usize,
    },

    #[error("overlapping hashline edit operations on '{path}'")]
    OverlappingEditSpans { path: String },

    #[error("patch hunk did not match any sequence in '{path}': {snippet}")]
    PatchMatchFailed { path: String, snippet: String },

    #[error("ambiguous patch hunk matched {count} locations in '{path}'")]
    AmbiguousPatchMatch { path: String, count: usize },

    #[error(
        "2PC commit aborted at op #{failed_index} ('{failed_path}'): {cause}; rolled back {rolled_back_count} committed file(s) in reverse order (verified={rollback_verified})"
    )]
    RollbackTriggered {
        failed_index: usize,
        failed_path: String,
        cause: String,
        rolled_back_count: usize,
        rollback_verified: bool,
    },

    #[error("LSP error: {0}")]
    Lsp(String),

    #[error("Git engine error: {0}")]
    Git(String),

    #[error("PR verification error: {0}")]
    PrVerification(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialization error: {0}")]
    Serde(#[from] serde_json::Error),

    #[error("HTTP transport error: {0}")]
    Http(#[from] reqwest::Error),
}
