mod apply;
mod config_edit;
mod diff_safe;
mod file_lock;
mod guard;
mod hashline;
mod journal;
mod json_edit;
mod mcp;
mod probe;
mod schema;
mod snapshot;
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
    after_help = "Exit codes: 0 ok, 1 usage/IO error, 2 aborted before any write, 3 verify failed (files stay written, or are restored with on_verify_fail:revert).\nRun `batchx example apply|probe` for a request template."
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
        /// Allow apply.verify to run shell commands (trusted workspaces only)
        #[arg(long)]
        allow_verify: bool,
    },
    /// Print a Markdown snippet to add to AGENTS.md or an editing skill
    Init,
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

fn main() -> ExitCode {
    let cli = Cli::parse();
    let res = match cli.command {
        Cmd::Probe { format } => read_stdin().and_then(|raw| {
            let result = probe::collect(&raw)?;
            match format {
                ProbeFormat::Text => print!("{}", result.text()),
                ProbeFormat::Json => println!("{}", serde_json::to_string(&result)?),
            }
            Ok(ExitCode::SUCCESS)
        }),
        Cmd::Undo {
            tx_id,
            last: _,
            list,
            dry_run,
            root,
        } => undo(tx_id.as_deref(), list, dry_run, root.as_deref()),
        Cmd::Apply => read_stdin().and_then(|raw| apply::run(&raw, &mut std::io::stdout().lock())),
        Cmd::Mcp { root, allow_verify } => mcp::run(root.as_deref(), allow_verify),
        Cmd::Init => {
            print!("{}", include_str!("agent-rules.md"));
            Ok(ExitCode::SUCCESS)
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
