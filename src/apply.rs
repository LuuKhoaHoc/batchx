//! `batchx apply`: asserted exact replacements across files, all-or-nothing.
//!
//! Phase 1 resolves, reads and applies every op in memory (files in parallel) and collects every
//! mismatch with a hint. Phase 2 re-checks that no file changed on disk since it was read, stages
//! temp files beside the targets (mode preserved, fsynced), then renames them into place.
//! Phase 3 runs the verify commands fail-fast with `{touched}` expanded.

use crate::guard::{
    cap_bytes, head, is_git_internal, is_secret_path, looks_binary, rel, resolve_in_root,
    shell_quote,
};
use anyhow::{bail, Context, Result};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use similar::TextDiff;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

pub const EXAMPLE: &str = r#"
{
  "root": "/path/to/worktree",
  "dry_run": false,
  "diff": false,
  "edits": [
    { "file": "src/a.ts", "ops": [
      { "old": "const ready = Boolean(open && record);", "new": "const ready = Boolean(open && record && !loading);" },
      { "old": "export function useX(", "new": "export function useX(\n  // ...\n", "count": 1 }
    ] }
  ],
  "verify": ["pnpm exec prettier --check {touched}", "git diff --stat"]
}
"#;

const DIFF_BUDGET: usize = 12_000;
const VERIFY_TAIL_LINES: usize = 40;
const VERIFY_LINE_CHARS: usize = 200;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplyRequest {
    root: PathBuf,
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    diff: bool,
    edits: Vec<FileEdit>,
    #[serde(default)]
    verify: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileEdit {
    file: PathBuf,
    ops: Vec<ReplaceOp>,
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct ReplaceOp {
    old: String,
    new: String,
    #[serde(default = "one")]
    count: usize,
}

fn one() -> usize {
    1
}

#[derive(Serialize, Default)]
struct OpError {
    file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    op: Option<usize>,
    kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    expected: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    actual: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    anchor_head: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    matches_at: Vec<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    missing_line: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    nearest: Option<Nearest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hint: Option<String>,
}

#[derive(Serialize)]
struct Nearest {
    line: usize,
    text: String,
    ratio: f64,
}

#[derive(Serialize)]
struct FileReport {
    file: String,
    replacements: usize,
    bytes_before: usize,
    bytes_after: usize,
    eol: &'static str,
}

#[derive(Serialize)]
struct VerifyReport {
    cmd: String,
    exit: Option<i32>,
    tail: String,
}

struct Group {
    path: PathBuf,
    rel: String,
    ops: Vec<ReplaceOp>,
}

struct Staged {
    path: PathBuf,
    rel: String,
    original: Vec<u8>,
    updated: String,
    replacements: usize,
    crlf: bool,
}

fn file_error(file: &str, kind: &str, hint: Option<String>) -> OpError {
    OpError {
        file: file.to_string(),
        kind: kind.to_string(),
        hint,
        ..Default::default()
    }
}

fn print_json(mut v: serde_json::Value) -> Result<()> {
    if let Some(obj) = v.as_object_mut() {
        obj.retain(|_, val| !val.is_null());
    }
    println!("{}", serde_json::to_string_pretty(&v)?);
    Ok(())
}

fn abort(errors: Vec<OpError>) -> Result<ExitCode> {
    print_json(serde_json::json!({
        "status": "aborted",
        "files_written": 0,
        "errors": errors,
    }))?;
    Ok(ExitCode::from(2))
}

pub fn run(raw: &str) -> Result<ExitCode> {
    let req: ApplyRequest = serde_json::from_str(raw).context("invalid apply request JSON")?;
    let root = req
        .root
        .canonicalize()
        .with_context(|| format!("root not found: {}", req.root.display()))?;
    if req.edits.is_empty() {
        bail!("`edits` is empty");
    }

    // Resolve and group by canonical path so two entries for one file apply in order to one buffer.
    let mut errors: Vec<OpError> = Vec::new();
    let mut groups: Vec<Group> = Vec::new();
    for e in &req.edits {
        let shown = e.file.display().to_string();
        let path = match resolve_in_root(&root, &e.file) {
            Ok(p) => p,
            Err(kind) => {
                errors.push(file_error(&shown, kind, None));
                continue;
            }
        };
        if is_secret_path(&path) {
            errors.push(file_error(
                &shown,
                "blocked_secret_file",
                Some("secret files are never edited by batchx; ask the user".into()),
            ));
            continue;
        }
        if is_git_internal(&path) {
            errors.push(file_error(&shown, "blocked_git_internal", None));
            continue;
        }
        if !path.is_file() {
            errors.push(file_error(&shown, "not_a_file", None));
            continue;
        }
        if e.ops.is_empty() {
            errors.push(file_error(&shown, "no_ops", None));
            continue;
        }
        match groups.iter_mut().find(|g| g.path == path) {
            Some(g) => g.ops.extend(e.ops.iter().cloned()),
            None => groups.push(Group {
                rel: rel(&root, &path),
                path,
                ops: e.ops.clone(),
            }),
        }
    }

    let results: Vec<Result<Staged, Vec<OpError>>> = groups.par_iter().map(stage).collect();
    let mut staged = Vec::new();
    for r in results {
        match r {
            Ok(s) => staged.push(s),
            Err(mut e) => errors.append(&mut e),
        }
    }
    if !errors.is_empty() {
        return abort(errors);
    }

    let files: Vec<FileReport> = staged
        .iter()
        .map(|s| FileReport {
            file: s.rel.clone(),
            replacements: s.replacements,
            bytes_before: s.original.len(),
            bytes_after: s.updated.len(),
            eol: if s.crlf { "crlf" } else { "lf" },
        })
        .collect();
    let diff = (req.diff || req.dry_run).then(|| render_diffs(&staged));

    if req.dry_run {
        print_json(serde_json::json!({
            "status": "dry_run_ok",
            "files_written": 0,
            "files": files,
            "diff": diff,
        }))?;
        return Ok(ExitCode::SUCCESS);
    }

    match write_all(&staged) {
        Ok(()) => {}
        Err(WriteFail::Changed(errs)) => return abort(errs),
        Err(WriteFail::Io { written, error }) => {
            print_json(serde_json::json!({
                "status": "write_failed",
                "files_written": written.len(),
                "written": written,
                "error": error,
            }))?;
            return Ok(ExitCode::from(1));
        }
    }

    let touched = staged
        .iter()
        .map(|s| shell_quote(&s.rel))
        .collect::<Vec<_>>()
        .join(" ");
    let mut verify = Vec::new();
    let mut failed = false;
    for tpl in &req.verify {
        let report = run_verify(&root, &tpl.replace("{touched}", &touched))?;
        failed = report.exit != Some(0);
        verify.push(report);
        if failed {
            break;
        }
    }

    print_json(serde_json::json!({
        "status": if failed { "verify_failed" } else { "applied" },
        "files_written": staged.len(),
        "files": files,
        "verify": verify,
        "diff": diff,
    }))?;
    Ok(if failed {
        ExitCode::from(3)
    } else {
        ExitCode::SUCCESS
    })
}

fn is_pure_crlf(text: &str) -> bool {
    let crlf = text.matches("\r\n").count();
    crlf > 0 && crlf == text.matches('\n').count()
}

fn line_of(text: &str, byte_pos: usize) -> usize {
    text.as_bytes()[..byte_pos]
        .iter()
        .filter(|b| **b == b'\n')
        .count()
        + 1
}

fn stage(g: &Group) -> Result<Staged, Vec<OpError>> {
    let original = fs::read(&g.path)
        .map_err(|e| vec![file_error(&g.rel, "read_error", Some(e.to_string()))])?;
    if looks_binary(&original) {
        return Err(vec![file_error(&g.rel, "binary_file", None)]);
    }
    let text = String::from_utf8(original.clone()).map_err(|_| {
        vec![file_error(
            &g.rel,
            "not_utf8",
            Some("use the Python path with an explicit encoding".into()),
        )]
    })?;
    let crlf = is_pure_crlf(&text);

    let mut cur = text;
    let mut errs = Vec::new();
    let mut replacements = 0;
    for (i, op) in g.ops.iter().enumerate() {
        if op.old.is_empty() || op.old == op.new || op.count == 0 {
            errs.push(OpError {
                op: Some(i),
                kind: "empty_or_noop".into(),
                hint: Some("old must be non-empty, differ from new, and count >= 1".into()),
                ..file_error(&g.rel, "", None)
            });
            continue;
        }
        // An LF-authored anchor on a CRLF file: adapt both sides so the file keeps its line endings.
        let (old, new) = if crlf && !op.old.contains('\r') && !op.new.contains('\r') {
            (op.old.replace('\n', "\r\n"), op.new.replace('\n', "\r\n"))
        } else {
            (op.old.clone(), op.new.clone())
        };
        let positions: Vec<usize> = cur.match_indices(old.as_str()).map(|(p, _)| p).collect();
        if positions.len() != op.count {
            let mut e = OpError {
                op: Some(i),
                kind: "count_mismatch".into(),
                expected: Some(op.count),
                actual: Some(positions.len()),
                anchor_head: Some(head(&op.old, 80)),
                ..file_error(&g.rel, "", None)
            };
            if positions.is_empty() {
                diagnose_missing(&cur, &old, &mut e);
            } else {
                e.matches_at = positions.iter().map(|p| line_of(&cur, *p)).collect();
                e.hint = Some(if positions.len() > op.count {
                    "anchor matches more places than `count`: widen it with neighbouring lines or raise `count`".into()
                } else {
                    "anchor matches fewer places than `count`".into()
                });
            }
            errs.push(e);
            continue;
        }
        cur = cur.replace(old.as_str(), new.as_str());
        replacements += op.count;
    }

    if errs.is_empty() {
        Ok(Staged {
            path: g.path.clone(),
            rel: g.rel.clone(),
            original,
            updated: cur,
            replacements,
            crlf,
        })
    } else {
        Err(errs)
    }
}

fn diagnose_missing(text: &str, old: &str, e: &mut OpError) {
    let missing = old
        .lines()
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| !l.trim().is_empty())
        .find(|l| !text.contains(*l));
    match missing {
        Some(line) => {
            e.missing_line = Some(head(line.trim(), 120));
            e.nearest = nearest_line(text, line);
            e.hint = Some(if e.nearest.is_some() {
                "this anchor line is not in the file; `nearest` is the closest real line (line numbers are after earlier ops)".into()
            } else {
                "this anchor line is not in the file and nothing is close: re-probe the window".into()
            });
        }
        None => {
            e.hint = Some(
                "every anchor line exists but not contiguously: check blank lines and indentation between them, or overlap with an earlier op's edit"
                    .into(),
            )
        }
    }
}

fn nearest_line(text: &str, needle: &str) -> Option<Nearest> {
    let target = needle.trim();
    let tlen = target.chars().count();
    if tlen == 0 {
        return None;
    }
    let mut best: Option<(f32, usize, String)> = None;
    for (i, line) in text.lines().enumerate() {
        let cand = line.trim();
        let clen = cand.chars().count();
        if clen == 0 || clen * 3 < tlen || clen > 4000 {
            continue;
        }
        let (ratio, shown) = similarity(target, cand, tlen);
        if ratio >= 0.55 && best.as_ref().is_none_or(|b| ratio > b.0) {
            best = Some((ratio, i + 1, shown));
        }
    }
    best.map(|(ratio, line, text)| Nearest {
        line,
        text,
        ratio: (f64::from(ratio) * 100.0).round() / 100.0,
    })
}

/// Similarity of `target` to `cand`. An anchor is often a fragment of a long line (markdown, JSX),
/// so a candidate much longer than the target is scored by its best target-sized window.
fn similarity(target: &str, cand: &str, tlen: usize) -> (f32, String) {
    let chars: Vec<char> = cand.chars().collect();
    if chars.len() <= tlen * 2 {
        return (TextDiff::from_chars(target, cand).ratio(), head(cand, 200));
    }
    let step = (tlen / 4).max(1);
    let mut best = (0.0f32, 0usize, 0usize);
    let mut start = 0;
    loop {
        let end = (start + tlen + tlen / 4).min(chars.len());
        let window: String = chars[start..end].iter().collect();
        let r = TextDiff::from_chars(target, window.as_str()).ratio();
        if r > best.0 {
            best = (r, start, end);
        }
        if end == chars.len() {
            break;
        }
        start += step;
    }
    let (r, s, e) = best;
    let mut shown: String = chars[s..e].iter().collect();
    if s > 0 {
        shown.insert(0, '…');
    }
    if e < chars.len() {
        shown.push('…');
    }
    (r, head(&shown, 200))
}

fn render_diffs(staged: &[Staged]) -> String {
    let mut out = String::new();
    for s in staged {
        let before = String::from_utf8_lossy(&s.original);
        let diff = TextDiff::from_lines(before.as_ref(), s.updated.as_str());
        out.push_str(
            &diff
                .unified_diff()
                .context_radius(3)
                .header(&format!("a/{}", s.rel), &format!("b/{}", s.rel))
                .to_string(),
        );
    }
    let (mut capped, cut) = cap_bytes(&out, DIFF_BUDGET);
    if cut {
        capped.push_str("\n[diff truncated]\n");
    }
    capped
}

enum WriteFail {
    Changed(Vec<OpError>),
    Io { written: Vec<String>, error: String },
}

fn write_all(staged: &[Staged]) -> Result<(), WriteFail> {
    // Another agent may share the checkout: refuse if any file moved under us since phase 1.
    let changed: Vec<OpError> = staged
        .iter()
        .filter(|s| fs::read(&s.path).map_or(true, |now| now != s.original))
        .map(|s| {
            file_error(
                &s.rel,
                "changed_on_disk",
                Some("file changed after it was read; re-probe and rerun".into()),
            )
        })
        .collect();
    if !changed.is_empty() {
        return Err(WriteFail::Changed(changed));
    }

    let io = |written: &[String], e: &dyn std::fmt::Display| WriteFail::Io {
        written: written.to_vec(),
        error: e.to_string(),
    };
    let mut temps = Vec::with_capacity(staged.len());
    for s in staged {
        let parent = s.path.parent().unwrap_or(Path::new("."));
        let mut tmp = tempfile::Builder::new()
            .prefix(".batchx-")
            .tempfile_in(parent)
            .map_err(|e| io(&[], &e))?;
        tmp.write_all(s.updated.as_bytes())
            .map_err(|e| io(&[], &e))?;
        tmp.as_file().sync_all().map_err(|e| io(&[], &e))?;
        let perms = fs::metadata(&s.path)
            .map_err(|e| io(&[], &e))?
            .permissions();
        fs::set_permissions(tmp.path(), perms).map_err(|e| io(&[], &e))?;
        temps.push((tmp, s));
    }
    let mut written = Vec::new();
    for (tmp, s) in temps {
        tmp.persist(&s.path).map_err(|e| io(&written, &e.error))?;
        written.push(s.rel.clone());
    }
    Ok(())
}

fn run_verify(root: &Path, cmd: &str) -> Result<VerifyReport> {
    let script = format!("set -o pipefail 2>/dev/null\n{{ {cmd}\n}} 2>&1");
    let out = Command::new("sh")
        .arg("-c")
        .arg(&script)
        .current_dir(root)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("failed to spawn verify command: {cmd}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = text.lines().collect();
    let skipped = lines.len().saturating_sub(VERIFY_TAIL_LINES);
    let mut tail: Vec<String> = Vec::new();
    if skipped > 0 {
        tail.push(format!("[{skipped} earlier lines omitted]"));
    }
    tail.extend(lines[skipped..].iter().map(|l| head(l, VERIFY_LINE_CHARS)));
    Ok(VerifyReport {
        cmd: cmd.to_string(),
        exit: out.status.code(),
        tail: tail.join("\n"),
    })
}
