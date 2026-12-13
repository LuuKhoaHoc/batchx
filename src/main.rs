mod apply;
mod diff_safe;
mod guard;
mod json_edit;
mod probe;
mod schema;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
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

#[derive(Subcommand)]
enum Cmd {
    /// Batch reads, searches, ls and git status in one call (JSON on stdin, capped text out)
    Probe,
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
        Cmd::Probe => read_stdin().and_then(|raw| probe::run(&raw)),
        Cmd::Apply => read_stdin().and_then(|raw| apply::run(&raw)),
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
