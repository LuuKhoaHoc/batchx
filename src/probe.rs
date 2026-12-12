//! `batchx probe`: answer a whole question set (git state, dir listings, line windows, searches)
//! in one call, with per-line and total output caps and secret files redacted.

use crate::guard::{head, is_secret_path, looks_binary, rel, resolve_in_root};
use anyhow::{Context, Result};
use ignore::{overrides::OverrideBuilder, WalkBuilder};
use regex::RegexBuilder;
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

pub const EXAMPLE: &str = r#"
{
  "root": "/path/to/worktree",
  "max_line_chars": 200,
  "max_total_bytes": 16000,
  "git_status": true,
  "git_diff_stat": false,
  "ls": ["apps/hr/src/features/salary/utils"],
  "reads": [
    { "file": "apps/hr/src/features/salary/hooks/useTimesheet.ts", "start": 1335, "end": 1380 }
  ],
  "searches": [
    { "pattern": "buildQueryParams(", "path": "apps/hr/src/features/salary", "glob": "*.tsx", "context": 2, "limit": 20 },
    { "pattern": "format(Money|Date)", "literal": false, "files_only": true }
  ]
}
"#;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProbeRequest {
    root: PathBuf,
    #[serde(default = "d_line")]
    max_line_chars: usize,
    #[serde(default = "d_total")]
    max_total_bytes: usize,
    #[serde(default)]
    git_status: bool,
    #[serde(default)]
    git_diff_stat: bool,
    #[serde(default)]
    ls: Vec<PathBuf>,
    #[serde(default)]
    reads: Vec<ReadReq>,
    #[serde(default)]
    searches: Vec<SearchReq>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadReq {
    file: PathBuf,
    start: Option<usize>,
    end: Option<usize>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchReq {
    pattern: String,
    #[serde(default = "yes")]
    literal: bool,
    #[serde(default)]
    ignore_case: bool,
    path: Option<PathBuf>,
    glob: Option<OneOrMany>,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    context: usize,
    #[serde(default = "d_limit")]
    limit: usize,
    #[serde(default)]
    files_only: bool,
}

fn d_line() -> usize {
    200
}
fn d_total() -> usize {
    16_000
}
fn d_limit() -> usize {
    30
}
fn yes() -> bool {
    true
}

const DEFAULT_READ_LINES: usize = 150;
const LS_CAP: usize = 80;
const GIT_CAP: usize = 40;

struct Out {
    buf: String,
    max_line: usize,
    max_total: usize,
    truncated: bool,
}

impl Out {
    fn line(&mut self, s: &str) {
        if self.truncated {
            return;
        }
        // Section headers carry the counts and paths the agent decides on: never cut them.
        let s = if s.starts_with("== ") {
            s.to_string()
        } else {
            head(s, self.max_line)
        };
        if self.buf.len() + s.len() + 1 > self.max_total {
            self.truncated = true;
            return;
        }
        self.buf.push_str(&s);
        self.buf.push('\n');
    }
}

pub fn run(raw: &str) -> Result<ExitCode> {
    let req: ProbeRequest = serde_json::from_str(raw).context("invalid probe request JSON")?;
    let root = req
        .root
        .canonicalize()
        .with_context(|| format!("root not found: {}", req.root.display()))?;
    let mut out = Out {
        buf: String::new(),
        max_line: req.max_line_chars.max(20),
        max_total: req.max_total_bytes.max(500),
        truncated: false,
    };

    if req.git_status {
        git(
            &root,
            &["status", "--short"],
            "git status --short",
            &mut out,
        );
    }
    if req.git_diff_stat {
        git(&root, &["diff", "--stat"], "git diff --stat", &mut out);
    }
    for p in &req.ls {
        ls(&root, p, &mut out);
    }
    for r in &req.reads {
        read(&root, r, &mut out);
    }
    for s in &req.searches {
        search(&root, s, &mut out);
    }

    print!("{}", out.buf);
    if out.truncated {
        println!(
            "[truncated: {} byte budget reached; narrow the probe or raise max_total_bytes]",
            out.max_total
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn git(root: &Path, args: &[&str], label: &str, out: &mut Out) {
    out.line(&format!("== {label}"));
    match Command::new("git").arg("-C").arg(root).args(args).output() {
        Ok(o) if o.status.success() => {
            let text = String::from_utf8_lossy(&o.stdout);
            let lines: Vec<&str> = text.lines().collect();
            if lines.is_empty() {
                out.line("(clean)");
            }
            for l in lines.iter().take(GIT_CAP) {
                out.line(l);
            }
            if lines.len() > GIT_CAP {
                out.line(&format!("... (+{} more)", lines.len() - GIT_CAP));
            }
        }
        Ok(o) => out.line(&format!(
            "error: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        )),
        Err(e) => out.line(&format!("error: {e}")),
    }
}

fn ls(root: &Path, p: &Path, out: &mut Out) {
    let dir = match resolve_in_root(root, p) {
        Ok(d) => d,
        Err(kind) => return out.line(&format!("== ls {}: {kind}", p.display())),
    };
    let mut names: Vec<String> = match fs::read_dir(&dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .map(|e| {
                let mut n = e.file_name().to_string_lossy().into_owned();
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    n.push('/');
                }
                n
            })
            .collect(),
        Err(e) => return out.line(&format!("== ls {}: {e}", rel(root, &dir))),
    };
    names.sort();
    out.line(&format!(
        "== ls {} ({} entries)",
        rel(root, &dir),
        names.len()
    ));
    for n in names.iter().take(LS_CAP) {
        out.line(n);
    }
    if names.len() > LS_CAP {
        out.line(&format!("... (+{} more)", names.len() - LS_CAP));
    }
}

fn read(root: &Path, r: &ReadReq, out: &mut Out) {
    let path = match resolve_in_root(root, &r.file) {
        Ok(p) => p,
        Err(kind) => return out.line(&format!("== read {}: {kind}", r.file.display())),
    };
    let shown = rel(root, &path);
    if path.is_dir() {
        return out.line(&format!("== read {shown}: is a directory (use ls)"));
    }
    if is_secret_path(&path) {
        let n = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        return out.line(&format!(
            "== read {shown}: [redacted secret file, exists, {n} bytes]"
        ));
    }
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(e) => return out.line(&format!("== read {shown}: {e}")),
    };
    if looks_binary(&bytes) {
        return out.line(&format!("== read {shown}: [binary, {} bytes]", bytes.len()));
    }
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    let start = r.start.unwrap_or(1).max(1);
    if start > total {
        return out.line(&format!(
            "== read {shown}: start {start} is past the end ({total} lines)"
        ));
    }
    let end = r
        .end
        .unwrap_or(start + DEFAULT_READ_LINES - 1)
        .clamp(start, total);
    out.line(&format!("== read {shown}:{start}-{end} (of {total})"));
    for (i, l) in lines.iter().enumerate().take(end).skip(start - 1) {
        out.line(&format!("{}:{l}", i + 1));
    }
}

fn search(root: &Path, s: &SearchReq, out: &mut Out) {
    let label = format!("== search {:?}", s.pattern);
    let base = match &s.path {
        Some(p) => match resolve_in_root(root, p) {
            Ok(b) => b,
            Err(kind) => return out.line(&format!("{label} in {}: {kind}", p.display())),
        },
        None => root.to_path_buf(),
    };
    let pat = if s.literal {
        regex::escape(&s.pattern)
    } else {
        s.pattern.clone()
    };
    let re = match RegexBuilder::new(&pat)
        .case_insensitive(s.ignore_case)
        .build()
    {
        Ok(r) => r,
        Err(e) => return out.line(&format!("{label}: bad regex: {e}")),
    };
    let globs: Vec<String> = match &s.glob {
        None => vec![],
        Some(OneOrMany::One(g)) => vec![g.clone()],
        Some(OneOrMany::Many(v)) => v.clone(),
    };

    let mut wb = WalkBuilder::new(&base);
    wb.hidden(!s.hidden)
        .sort_by_file_name(|a, b| a.cmp(b))
        .filter_entry(|e| e.file_name() != ".git");
    if !globs.is_empty() {
        let mut ob = OverrideBuilder::new(&base);
        for g in &globs {
            if let Err(e) = ob.add(g) {
                return out.line(&format!("{label}: bad glob {g:?}: {e}"));
            }
        }
        match ob.build() {
            Ok(o) => {
                wb.overrides(o);
            }
            Err(e) => return out.line(&format!("{label}: bad glob: {e}")),
        }
    }

    let limit = s.limit.max(1);
    let mut body: Vec<String> = Vec::new();
    let mut matches = 0usize;
    let mut files_hit = 0usize;
    let mut limit_hit = false;
    let mut secret_skipped = 0usize;

    'walk: for entry in wb.build().filter_map(|e| e.ok()) {
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let path = entry.path();
        if is_secret_path(path) {
            secret_skipped += 1;
            continue;
        }
        let Ok(bytes) = fs::read(path) else { continue };
        if looks_binary(&bytes) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        let lines: Vec<&str> = text.lines().collect();
        let mut hits = Vec::new();
        for (i, l) in lines.iter().enumerate() {
            if re.is_match(l) {
                if matches == limit {
                    limit_hit = true;
                    break;
                }
                matches += 1;
                hits.push(i);
            }
        }
        if !hits.is_empty() {
            files_hit += 1;
            let shown = rel(root, path);
            if s.files_only {
                body.push(format!("{shown} ({})", hits.len()));
            } else {
                emit_hits(&mut body, &shown, &lines, &hits, s.context);
            }
        }
        if limit_hit {
            break 'walk;
        }
    }

    let mut header = format!(
        "{label} in {}{} -> {matches} matches in {files_hit} files",
        rel(root, &base),
        if globs.is_empty() {
            String::new()
        } else {
            format!(" [{}]", globs.join(","))
        }
    );
    if limit_hit {
        header.push_str(&format!(" (limit {limit} hit)"));
    }
    if secret_skipped > 0 {
        header.push_str(&format!(" ({secret_skipped} secret files skipped)"));
    }
    out.line(&header);
    for l in &body {
        out.line(l);
    }
}

/// ripgrep-style output: `path:N:text` for matches, `path-N-text` for context, `--` between windows.
fn emit_hits(body: &mut Vec<String>, shown: &str, lines: &[&str], hits: &[usize], ctx: usize) {
    let mut windows: Vec<(usize, usize)> = Vec::new();
    for &h in hits {
        let (lo, hi) = (h.saturating_sub(ctx), (h + ctx).min(lines.len() - 1));
        match windows.last_mut() {
            Some(w) if lo <= w.1 + 1 => w.1 = w.1.max(hi),
            _ => windows.push((lo, hi)),
        }
    }
    for (wi, (lo, hi)) in windows.iter().enumerate() {
        if ctx > 0 && (wi > 0 || !body.is_empty()) {
            body.push("--".into());
        }
        for (i, line) in lines.iter().enumerate().take(*hi + 1).skip(*lo) {
            let sep = if hits.binary_search(&i).is_ok() {
                ':'
            } else {
                '-'
            };
            body.push(format!("{shown}{sep}{}{sep}{line}", i + 1));
        }
    }
}
