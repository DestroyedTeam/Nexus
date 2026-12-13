//! Clap CLI definition for `nexus` (Primary-Screen Inline TUI + Headless JSON CLI over `nexusd`).

use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Debug, Clone, Parser)]
#[command(
    name = "nexus",
    version,
    about = "Nexus AI Harness — Pure-Rust inline terminal harness & headless CLI sharing nexusd with Nexus.app"
)]
pub struct Cli {
    /// Connect to in-memory `nexus_protocol::LoopbackDaemon` (standalone mode before `nexusd` merges).
    #[arg(long, global = true)]
    pub loopback: bool,

    /// Custom Unix Domain Socket path (default: ~/Library/Application Support/dev.nexus.harness/run/nexusd-ui.sock).
    #[arg(long, global = true, env = "NEXUS_UI_SOCKET")]
    pub socket: Option<PathBuf>,

    /// Disable on-demand `nexusd` auto-spawn (`flock` + `kqueue`).
    #[arg(long, global = true)]
    pub no_auto_spawn: bool,

    /// Emit single-line machine-readable JSON / NDJSON output.
    #[arg(long, global = true)]
    pub json: bool,

    /// Opt-in alternate-screen (`EnterAlternateScreen`) mode; default interactive `nexus` renders inline on the primary terminal screen.
    #[arg(long, global = true)]
    pub fullscreen: bool,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Debug, Clone, Subcommand)]
pub enum Commands {
    /// Launch interactive Primary-Screen Inline TUI (explicit alias for bare `nexus`).
    Tui {
        /// Optional existing session ID (`ses_...`) to attach directly.
        #[arg(long, short = 's')]
        session: Option<String>,
    },

    /// Attach interactive TUI directly to an existing session.
    Attach {
        /// Target session ID (`ses_...`).
        session_id: String,
        /// Print catch-up state headlessly instead of entering interactive TUI.
        #[arg(long)]
        headless: bool,
        /// Resume from known durable ledger sequence.
        #[arg(long, default_value_t = 0)]
        last_ledger_seq: u64,
        /// Resume from known hot stream sequence.
        #[arg(long, default_value_t = 0)]
        last_stream_seq: u64,
    },

    /// Execute a prompt against `nexusd` and stream semantic/token events.
    Run {
        /// Prompt text to submit (may be omitted when stdin is piped).
        #[arg(default_value = "")]
        prompt: String,
        /// Project workspace path associated with this run.
        #[arg(long, short = 'p')]
        project: Option<PathBuf>,
        /// Session permission mode: ask, plan, auto-edit, or full-access.
        #[arg(long = "permission-mode", default_value = "ask", value_parser = ["ask", "plan", "auto-edit", "full-access"])]
        permission_mode: String,
        /// Existing session ID (`ses_...`) to append to; creates a new session if omitted.
        #[arg(long, short = 's')]
        session: Option<String>,
        /// Session-scoped model identifier (does not modify global vault configuration).
        #[arg(long)]
        model: Option<String>,
        /// JSON Schema file path or inline JSON string enforcing structured output (`SubmitPromptRich`).
        #[arg(long = "output-schema")]
        output_schema: Option<String>,
        /// Optional multimodal image or workspace file paths to attach (`SubmitPromptRich`).
        #[arg(long = "attach")]
        attach: Vec<PathBuf>,
        /// Wait for external L1 approval resolution (e.g., from Nexus.app) when interrupted.
        #[arg(long)]
        wait_approval: bool,
        /// Idle stream settle timeout in milliseconds for headless streaming.
        #[arg(long, env = "NEXUS_RUN_IDLE_TIMEOUT_MS", default_value_t = 120_000)]
        idle_timeout_ms: u64,
        /// Session-scoped reasoning effort applied before the prompt is submitted (`SetSessionModelOptions`).
        #[arg(long = "reasoning-effort", env = "NEXUS_RUN_REASONING_EFFORT", value_parser = ["none", "minimal", "low", "medium", "high", "xhigh", "max"])]
        reasoning_effort: Option<String>,
        /// Do not attempt to read piped stdin even when stdin is not a TTY.
        #[arg(long = "no-stdin", default_value_t = false)]
        no_stdin: bool,
    },

    /// Manage long-lived Nexus sessions (`list | create | attach | fork | delegate | search | rename | export`).
    Session {
        #[command(subcommand)]
        action: SessionCommand,
    },

    /// Inspect explainable configuration schema, redacted values, revision history, & CAS rollback.
    /// Strictly forbids any plaintext secret export.
    Config {
        #[command(subcommand)]
        action: ConfigCommand,
    },

    /// Manage built-in first-party and external MCP 2025-03-26 servers (`list | status | add | remove | restart`).
    Mcp {
        #[command(subcommand)]
        action: McpCommand,
    },

    /// Discover and execute `SKILL.md` skills (`list | run`).
    Skill {
        #[command(subcommand)]
        action: SkillCommand,
    },

    /// Native Computer Use powered by RWI (`status | targets | route | call | stop`).
    Computer {
        #[command(subcommand)]
        action: ComputerCommand,
    },

    /// Search and list `.claude-plugin`, `SKILL.md`, and MCP Registry plugins.
    Plugin {
        #[command(subcommand)]
        action: PluginCommand,
    },

    /// Show live `nexusd` connection, active sessions, RWI substrate, and provider health summary.
    Status,

    /// List live Magpie gateway models.
    Models {
        #[command(subcommand)]
        action: ModelsCommand,
    },

    /// Run thin-client environment, APFS storage, and `nexusd-ui.sock` health checks.
    Doctor,

    /// Start Agent Client Protocol (ACP) JSON-RPC 2.0 stdio bridge backed by `nexusd`.
    Acp {
        /// Speak ACP over stdin/stdout (default).
        #[arg(long, default_value_t = true)]
        stdio: bool,
    },
    /// Start the MCP 2025-03-26 control-plane server over stdio.
    McpServer {
        #[arg(long, default_value_t = true)]
        stdio: bool,
        /// Opt into connecting as a privileged human surface over `nexusd-ui.sock`.
        /// Default (`false`) uses restricted `ExternalMcp` origin over `nexusd-agent.sock`.
        #[arg(long, default_value_t = false)]
        privileged_ui_socket: bool,
    },
}

#[derive(Debug, Clone, Subcommand)]
pub enum ModelsCommand {
    /// List models from the live gateway or curated fallback catalog.
    List {
        #[arg(long)]
        refresh: bool,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Clone, Subcommand)]
pub enum SessionCommand {
    /// List active and persisted sessions from `nexusd`.
    List,
    /// Create a new long-lived session.
    Create {
        #[arg(long, short = 't', default_value = "New Session")]
        title: String,
        #[arg(long, short = 'p')]
        project: Option<PathBuf>,
    },
    /// Attach to a session (`AttachCursor` zero-loss catch-up).
    Attach {
        session_id: String,
        #[arg(long)]
        headless: bool,
        #[arg(long, default_value_t = 0)]
        last_ledger_seq: u64,
        #[arg(long, default_value_t = 0)]
        last_stream_seq: u64,
    },
    /// Time-travel fork a session from its latest or specified `ledger_seq` (`ForkSession`).
    Fork {
        session_id: String,
        #[arg(long = "at-seq", visible_alias = "at-ledger-seq")]
        at_seq: Option<u64>,
        #[arg(long, short = 't')]
        title: Option<String>,
    },
    /// Dispatch a clean-room `ContextSlice` delegation (`<= 4,000` input tokens) via `DispatchSubAgent`.
    Delegate {
        session_id: String,
        #[arg(long)]
        objective: String,
        #[arg(long, default_value = "subagent_explore")]
        role: String,
        #[arg(long = "fact")]
        facts: Vec<String>,
        #[arg(long = "file")]
        files: Vec<String>,
        #[arg(long, default_value_t = 4_000)]
        max_tokens: u32,
    },
    /// Inject non-interrupting guidance into the next LLM request (`SteerTurn`).
    Steer {
        /// Target session ID (`ses_...`).
        session_id: String,
        /// Guidance text to inject.
        guidance: String,
        /// Wrap guidance as a Desktop-compatible BTW annotation.
        #[arg(long)]
        btw: bool,
        /// Optional steering weight (BTW defaults to 1.8).
        #[arg(long)]
        weight: Option<f32>,
    },
    /// Add a prompt to the session's FIFO queue (`QueuePrompt`).
    Queue {
        /// Target session ID (`ses_...`).
        session_id: String,
        /// Prompt to enqueue.
        prompt: String,
    },
    /// Search historic session transcripts via SQLite FTS5 (`SearchSessions`).
    Search {
        query: String,
        #[arg(long, short = 'n', default_value_t = 20)]
        limit: usize,
    },
    /// Rename an existing session (`RenameSession`).
    Rename { session_id: String, title: String },
    /// Export a session transcript as Markdown or JSON (`ExportSession`).
    Export {
        session_id: String,
        #[arg(long, short = 'f', default_value = "markdown")]
        format: String,
    },
}

#[derive(Debug, Clone, Subcommand)]
pub enum ConfigCommand {
    /// Show Chinese schema explanation and L0/L1/L2 risk tier for `<key>`.
    Explain { key: String },
    /// Read configuration value (secrets are strictly masked as write-only sidecars).
    Get { key: String },
    /// Propose an optimistic CAS configuration update (`L0` direct, `L1` approval, `L2` hard-blocked).
    Set {
        key: String,
        value: String,
        #[arg(long, default_value_t = 1)]
        expected_rev: u64,
        /// Explicitly approve an L1 sensitive configuration patch over the verified human CLI socket.
        #[arg(long, default_value_t = false)]
        approve_l1: bool,
    },
    /// Show ordered configuration patch revision history.
    History {
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Roll back configuration state to a prior revision `<rev>`.
    Rollback {
        rev: u64,
        #[arg(long, default_value_t = 1)]
        expected_rev: u64,
    },
    /// Seal a write-only credential into `nexus-vault` (`NXV2` independent DEK envelope).
    SetSecret {
        cred_id: String,
        secret_value: String,
        #[arg(long, default_value = "provider")]
        scope: String,
    },
    /// List redacted write-only credential sidecars stored in `nexus-vault`.
    Secrets,
}

#[derive(Debug, Clone, Subcommand)]
pub enum McpCommand {
    /// List all built-in first-party MCP servers (including RWI Computer Use) and external brokers.
    List,
    /// Inspect runtime health and lazy-loading tier of MCP servers.
    Status { name: Option<String> },
    /// Mount or update an external `stdio` or `Streamable HTTP` MCP server (`UpsertExternalMcpServer`).
    Add {
        /// Unique server identifier.
        id: String,
        /// Executable command for `stdio` transport.
        #[arg(long)]
        command: Option<String>,
        /// Arguments passed to `--command` (repeatable).
        #[arg(long = "arg", visible_alias = "args", allow_hyphen_values = true)]
        args: Vec<String>,
        /// Environment variables `KEY=VALUE` for `stdio` transport (repeatable).
        #[arg(long = "env")]
        env: Vec<String>,
        /// Endpoint URL for MCP 2025-03-26 Streamable HTTP transport.
        #[arg(long)]
        url: Option<String>,
        /// HTTP headers `KEY=VALUE` for `--url` transport (repeatable).
        #[arg(long = "header")]
        headers: Vec<String>,
        /// Optional description of the MCP server.
        #[arg(long, default_value = "")]
        description: String,
        /// Register the server disabled without auto-starting.
        #[arg(long)]
        disabled: bool,
    },
    /// Remove a mounted external MCP server (`RemoveExternalMcpServer`).
    Remove {
        /// Server identifier.
        id: String,
    },
    /// Hot-restart a mounted external MCP server (`RestartExternalMcpServer`).
    Restart {
        /// Server identifier.
        id: String,
    },
    /// List MCP 2025-03-26 resources exposed by MCP servers (`McpListResources`).
    Resources {
        #[arg(long)]
        server: Option<String>,
    },
    /// Read an MCP 2025-03-26 resource by URI (`McpReadResource`).
    ReadResource { server: String, uri: String },
    /// List MCP 2025-03-26 prompt templates (`McpListPrompts`).
    Prompts {
        #[arg(long)]
        server: Option<String>,
    },
}

#[derive(Debug, Clone, Subcommand)]
pub enum SkillCommand {
    /// List all discovered `SKILL.md` skills (`ListSkills`).
    List,
    /// Invoke a `SKILL.md` skill in an active or newly created session (`InvokeSkill`).
    Run {
        /// Skill identifier (`<skill_id>`).
        skill_id: String,
        /// Target session ID (`ses_...`); creates a new session if omitted.
        #[arg(long, short = 's')]
        session: Option<String>,
        /// Optional skill arguments.
        #[arg(long, allow_hyphen_values = true)]
        args: Option<String>,
    },
}

#[derive(Debug, Clone, Subcommand)]
pub enum ComputerCommand {
    /// Inspect Native Computer Use (RWI) runtime health, paired devices, active leases, & L2 lock.
    Status,
    /// Query live paired RWI device targets and capability readiness (defaults to `mac-host`).
    Targets {
        #[arg(long)]
        device_id: Option<String>,
    },
    /// Preview default-preferred Computer Use routing decision for a prompt (RWI primary).
    Route { prompt: String },
    /// Invoke an RWI native tool (`computer.*` / `browser.*`) through Nexus's L0/L1/L2 policy gate.
    Call {
        tool_name: String,
        #[arg(long, default_value = "{}")]
        args: String,
    },
    /// Emergency stop: cancel active RWI operations & release all tracked desktop window leases.
    Stop {
        #[arg(long, default_value = "cli_operator_emergency_stop")]
        reason: String,
    },
}

#[derive(Debug, Clone, Subcommand)]
pub enum PluginCommand {
    /// Fuzzy-search compatible `.claude-plugin`, `SKILL.md`, and MCP Registry entries.
    Search { query: String },
    /// List installed plugins, skills, and lifecycle hooks.
    List,
}

#[cfg(test)]
mod tests {
    use super::{Cli, Commands, SessionCommand};
    use clap::Parser;

    #[test]
    fn parses_session_steer_btw_and_queue_without_changing_existing_shape() {
        let cli = Cli::try_parse_from([
            "nexus",
            "session",
            "steer",
            "ses_test",
            "tighten the answer",
            "--btw",
        ])
        .expect("session steer args parse");
        match cli.command {
            Some(Commands::Session {
                action:
                    SessionCommand::Steer {
                        session_id,
                        guidance,
                        btw,
                        weight,
                    },
            }) => {
                assert_eq!(session_id, "ses_test");
                assert_eq!(guidance, "tighten the answer");
                assert!(btw);
                assert_eq!(weight, None);
            }
            other => panic!("unexpected parsed command: {other:?}"),
        }

        let cli = Cli::try_parse_from(["nexus", "session", "queue", "ses_test", "next prompt"])
            .expect("session queue args parse");
        assert!(matches!(
            cli.command,
            Some(Commands::Session {
                action: SessionCommand::Queue { session_id, prompt }
            }) if session_id == "ses_test" && prompt == "next prompt"
        ));
    }

    #[test]
    fn live_run_idle_timeout_defaults_to_two_minutes() {
        let cli = Cli::try_parse_from(["nexus", "run", "prompt"]).expect("run args parse");
        match cli.command {
            Some(Commands::Run {
                idle_timeout_ms, ..
            }) => assert_eq!(idle_timeout_ms, 120_000),
            other => panic!("unexpected parsed command: {other:?}"),
        }
    }

    #[test]
    fn run_accepts_session_scoped_model_flag() {
        let cli = Cli::try_parse_from(["nexus", "run", "prompt", "--model", "local/test"])
            .expect("run --model args parse");
        assert!(matches!(
            cli.command,
            Some(Commands::Run { model: Some(model), .. }) if model == "local/test"
        ));
    }
}
