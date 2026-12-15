mod apply;
mod config_edit;
mod diff_safe;
mod file_lock;
mod guard;
mod hashline;
mod init;
mod journal;
mod json_edit;
mod mcp;
mod normalize;
mod outline;
mod probe;
mod retry;
mod schema;
mod snapshot;
mod surface;
mod telemetry;
mod verify;
mod yaml_editing;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    name = "batchx",
    version,
    about = "Transactional probe/edit engine for coding agents. Requests are JSON on stdin.",
    after_help = "Exit codes: 0 ok, 1 usage/IO error, 2 aborted before any write, 3 verify failed (files stay written, or are restored with on_verify_fail:revert), 4 partial (some files written, the rest in `skipped`).\nRun `batchx example apply|probe` for a request template."
)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Clone, Copy, ValueEnum)]
enum ProbeFormat {
    Text,
    Json,
}

#[derive(Subcommand)]
enum Cmd {
    /// Serve probe, apply, diff_safe, undo and tx_list over MCP stdio
    Mcp {
        /// Fixed workspace (strict: a per-call `root` is refused). Without it the workspace is the
        /// roots the MCP client shares, else the current directory (never a home directory)
        #[arg(long)]
        root: Option<PathBuf>,
        /// Extra workspace parent (repeatable) for a client that shares no roots and starts the
        /// server in $HOME (Antigravity): a per-call `root` may name it or a directory inside it
        #[arg(long = "allow-root", value_name = "DIR", conflicts_with = "root")]
        allow_root: Vec<PathBuf>,
        /// Refuse apply.verify, which runs shell commands (on by default, as from the CLI); use it
        /// for a client you do not trust with a shell
        #[arg(long)]
        no_verify: bool,
        /// Accepted so older configs keep working: verify is on by default
        #[arg(long, hide = true, conflicts_with = "no_verify")]
        allow_verify: bool,
        /// Tools and schema detail to list: core (probe, apply, undo; default), edit (apply only,
        /// for agents with their own read and search tools) or full (all five, complete schemas)
        #[arg(long, value_enum, default_value = "core")]
        surface: surface::Surface,
    },
    /// Print the agent rules (Markdown), or with an agent flag write its MCP entry and rules
    #[command(group(clap::ArgGroup::new("agent").multiple(true).args(["claude", "codex", "cursor", "opencode", "antigravity", "omp", "zed"])))]
    Init {
        /// Claude Code: .mcp.json and CLAUDE.md
        #[arg(long)]
        claude: bool,
        /// Codex: .codex/config.toml and AGENTS.md (with --global: ~/.codex)
        #[arg(long)]
        codex: bool,
        /// Cursor: .cursor/mcp.json and .cursor/rules/batchx.mdc
        #[arg(long)]
        cursor: bool,
        /// OpenCode: opencode.json and AGENTS.md
        #[arg(long)]
        opencode: bool,
        /// Antigravity: ~/.gemini/*/mcp_config.json with --allow-root (needs --global) and AGENTS.md
        /// (with --global: ~/.gemini/GEMINI.md)
        #[arg(long)]
        antigravity: bool,
        /// oh-my-pi: .omp/mcp.json and AGENTS.md (with --global: ~/.omp/agent)
        #[arg(long)]
        omp: bool,
        /// Zed: .zed/settings.json (apply only) and AGENTS.md (with --global: the user settings)
        #[arg(long)]
        zed: bool,
        /// Workspace parent the Antigravity entry allows (repeatable; default: the home directory)
        #[arg(long = "allow-root", value_name = "DIR", requires = "antigravity")]
        allow_root: Vec<PathBuf>,
        /// Write the user-level files instead of the project's
        #[arg(long, requires = "agent")]
        global: bool,
        /// Project directory (default: the current directory)
        #[arg(long, requires = "agent")]
        dir: Option<PathBuf>,
        /// Show what would change without writing
        #[arg(long, requires = "agent")]
        dry_run: bool,
        /// Replace a batchx entry that differs from the default
        #[arg(long, requires = "agent")]
        force: bool,
        /// Write this binary's absolute path as the server command (default: `batchx` from PATH)
        #[arg(long, requires = "agent")]
        absolute: bool,
    },
    /// Undo a journaled transaction if its paths still match the recorded result
    #[command(group(clap::ArgGroup::new("target").required(true).args(["tx_id", "last", "list"])))]
    Undo {
        /// Transaction id printed by `apply` with `journal: true`
        tx_id: Option<String>,
        /// Undo the newest journaled transaction
        #[arg(long)]
        last: bool,
        /// List recent journaled transactions (JSON) instead of undoing one
        #[arg(long, conflicts_with = "dry_run")]
        list: bool,
        /// Run every check and report the files that would be restored, without writing
        #[arg(long)]
        dry_run: bool,
        /// Only consider transactions whose root is inside this directory
        #[arg(long)]
        root: Option<PathBuf>,
    },
    /// Batch reads, searches, ls and git status in one call (JSON on stdin, capped text out)
    Probe {
        #[arg(long, value_enum, default_value = "text")]
        format: ProbeFormat,
    },
    /// Asserted replacements across files: check every anchor, then write all or nothing (JSON on stdin, JSON out)
    Apply,
    /// Unified diff of two files with secret-looking lines redacted
    DiffSafe {
        a: PathBuf,
        b: PathBuf,
        /// Context lines around each hunk
        #[arg(long, default_value_t = 3)]
        context: usize,
        /// Output budget in bytes
        #[arg(long, default_value_t = 16000)]
        max_bytes: usize,
    },
    /// Summarize the call log: outcomes, error kinds and re-sent payload per agent
    Stats {
        /// Look back this many days
        #[arg(long, default_value_t = 14)]
        days: u64,
        /// Print the summary as JSON
        #[arg(long)]
        json: bool,
    },
    /// Print an example request for `apply` or `probe`
    Example { which: String },
    /// Print the JSON Schema of the `apply` or `probe` request
    Schema { which: String },
}

fn read_stdin() -> Result<String> {
    let mut raw = String::new();
    std::io::stdin()
        .read_to_string(&mut raw)
        .context("failed to read JSON request from stdin")?;
    if raw.trim().is_empty() {
        bail!("empty stdin: pipe a JSON request (see `batchx example apply`)");
    }
    Ok(raw)
}

fn example(which: &str) -> Result<ExitCode> {
    let text = match which {
        "apply" => apply::EXAMPLE,
        "probe" => probe::EXAMPLE,
        other => bail!("unknown example `{other}`: use apply or probe"),
    };
    println!("{}", text.trim());
    Ok(ExitCode::SUCCESS)
}

fn schema(which: &str) -> Result<ExitCode> {
    let text = match which {
        "apply" => schema::APPLY,
        "probe" => schema::PROBE,
        other => bail!("unknown schema `{other}`: use apply or probe"),
    };
    println!("{}", text.trim());
    Ok(ExitCode::SUCCESS)
}

fn undo(tx_id: Option<&str>, list: bool, dry_run: bool, root: Option<&Path>) -> Result<ExitCode> {
    let scope = root
        .map(|r| {
            r.canonicalize()
                .context("--root not found")
                .map(|p| vec![p])
        })
        .transpose()?;
    let mut out = std::io::stdout().lock();
    if list {
        let found = journal::recent(scope.as_deref(), usize::MAX)?;
        serde_json::to_writer(&mut out, &serde_json::json!({ "transactions": found }))?;
        writeln!(out)?;
        return Ok(ExitCode::SUCCESS);
    }
    apply::undo(tx_id, dry_run, scope.as_deref(), &mut out)
}

fn probe_cli(raw: &str, format: ProbeFormat) -> Result<ExitCode> {
    let call = telemetry::start("probe", &telemetry::cli_agent(), raw.len());
    let rendered = probe::collect(raw).and_then(|result| match format {
        ProbeFormat::Text => Ok(result.text()),
        ProbeFormat::Json => Ok(serde_json::to_string(&result)? + "\n"),
    });
    match rendered {
        Ok(text) => {
            print!("{text}");
            call.finish(Some(&text), None);
            Ok(ExitCode::SUCCESS)
        }
        Err(e) => {
            call.finish(None, Some(&format!("{e:#}")));
            Err(e)
        }
    }
}

fn apply_cli(raw: &str) -> Result<ExitCode> {
    let call = telemetry::start("apply", &telemetry::cli_agent(), raw.len());
    let mut buf = Vec::new();
    match apply::run(raw, &mut buf) {
        Ok(code) => {
            std::io::stdout().lock().write_all(&buf)?;
            call.finish(Some(&String::from_utf8_lossy(&buf)), None);
            Ok(code)
        }
        Err(e) => {
            call.finish(None, Some(&format!("{e:#}")));
            Err(e)
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let res = match cli.command {
        Cmd::Probe { format } => read_stdin().and_then(|raw| probe_cli(&raw, format)),
        Cmd::Undo {
            tx_id,
            last: _,
            list,
            dry_run,
            root,
        } => undo(tx_id.as_deref(), list, dry_run, root.as_deref()),
        Cmd::Apply => read_stdin().and_then(|raw| apply_cli(&raw)),
        Cmd::Stats { days, json } => {
            telemetry::report(days, json, &mut std::io::stdout().lock()).map(|()| ExitCode::SUCCESS)
        }
        Cmd::Mcp {
            root,
            allow_root,
            no_verify,
            allow_verify: _,
            surface,
        } => mcp::run(root.as_deref(), &allow_root, !no_verify, surface),
        Cmd::Init {
            claude,
            codex,
            cursor,
            opencode,
            antigravity,
            omp,
            zed,
            allow_root,
            global,
            dir,
            dry_run,
            force,
            absolute,
        } => {
            let agents: Vec<init::Agent> = [
                (claude, init::Agent::Claude),
                (codex, init::Agent::Codex),
                (cursor, init::Agent::Cursor),
                (opencode, init::Agent::OpenCode),
                (antigravity, init::Agent::Antigravity),
                (omp, init::Agent::Omp),
                (zed, init::Agent::Zed),
            ]
            .into_iter()
            .filter_map(|(on, agent)| on.then_some(agent))
            .collect();
            if agents.is_empty() {
                print!("{}", init::rules_text());
                Ok(ExitCode::SUCCESS)
            } else {
                init::run(
                    &init::Options {
                        agents,
                        global,
                        dir: dir.unwrap_or_else(|| PathBuf::from(".")),
                        dry_run,
                        force,
                        absolute,
                        allow_roots: allow_root,
                    },
                    &mut std::io::stdout().lock(),
                )
                .map(|()| ExitCode::SUCCESS)
            }
        }
        Cmd::DiffSafe {
            a,
            b,
            context,
            max_bytes,
        } => diff_safe::run(&a, &b, context, max_bytes),
        Cmd::Example { which } => example(&which),
        Cmd::Schema { which } => schema(&which),
    };
    match res {
        Ok(code) => code,
        Err(e) => {
            eprintln!("batchx error: {e:#}");
            ExitCode::from(1)
        }
    }
}
