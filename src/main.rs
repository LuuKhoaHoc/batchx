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
use std::io::Read;
use std::path::PathBuf;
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
    /// Serve probe, apply and diff_safe over MCP stdio
    Mcp {
        #[arg(long)]
        root: PathBuf,
        /// Allow apply.verify to run shell commands (trusted workspaces only)
        #[arg(long)]
        allow_verify: bool,
    },
    /// Print a Markdown snippet to add to AGENTS.md or an editing skill
    Init,
    /// Undo a journaled transaction if its paths still match the recorded result
    Undo { tx_id: String },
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
        Cmd::Undo { tx_id } => apply::undo(&tx_id, &mut std::io::stdout().lock()),
        Cmd::Apply => read_stdin().and_then(|raw| apply::run(&raw, &mut std::io::stdout().lock())),
        Cmd::Mcp { root, allow_verify } => mcp::run(&root, allow_verify),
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
