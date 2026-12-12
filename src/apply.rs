//! `batchx apply`: asserted exact replacements across files, all-or-nothing.
//!
//! Phase 1 resolves, reads and applies every op in memory (files in parallel) and collects every
//! mismatch with a hint. Phase 2 re-checks that no file changed on disk since it was read, stages
//! temp files beside the targets (mode preserved; fsynced only with `durable`), then renames them
//! into place. Phase 3 runs the verify commands fail-fast with `{touched}` expanded.
//!
//! Output is one line of compact JSON: the agent pays tokens for every byte it reads back, so a
//! success is a summary, not a per-file listing (`dry_run` adds the listing and a diff).

use crate::guard::{
    cap_bytes, head, is_git_internal, is_secret_path, looks_binary, rel, resolve_in_root,
    shell_quote,
};
use anyhow::{bail, Context, Result};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use similar::TextDiff;
use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

pub const EXAMPLE: &str = r#"
{
  "root": "/path/to/worktree",
  "dry_run": false,
  "diff": false,
  "durable": false,
  "verify_output": "always",
  "edits": [
    { "file": "src/a.ts", "ops": [
      { "old": "const ready = Boolean(open && record);", "new": "const ready = Boolean(open && record && !loading);" },
      { "old": "import { a } from './a';", "after": "\nimport { b } from './b';" },
      { "old": "export function useX(", "new": "export function useX(\n  // ...\n", "count": 1 },
      { "from": "export function old() {", "to": "\n}\n", "new": "export function old() {\n  return 1;\n}\n", "lines": 12 }
    ] }
  ],
  "verify": ["pnpm exec prettier --check {touched}", "git diff --stat"]
}
"#;

const DIFF_BUDGET: usize = 12_000;
const VERIFY_TAIL_LINES: usize = 40;
const VERIFY_LINE_CHARS: usize = 200;

/// A hint is only offered when the guessed line is at least this similar to the anchor line.
const HINT_MIN_RATIO: f32 = 0.6;
/// An anchor line with fewer non-whitespace chars than this is too thin to guess from.
const HINT_MIN_CONTENT: usize = 10;
/// Same line before/after the guess as in the anchor breaks ties between look-alike lines.
const CONTEXT_BONUS: f32 = 0.05;
const TIE_EPS: f32 = 0.005;
const ALSO_AT_MAX: usize = 4;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplyRequest {
    root: PathBuf,
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    diff: bool,
    /// fsync every file and its directory before reporting success.
    #[serde(default)]
    durable: bool,
    /// `always` returns each verify command's output tail; `on_fail` only when it failed.
    #[serde(default)]
    verify_output: VerifyOutput,
    edits: Vec<FileEdit>,
    #[serde(default)]
    verify: Vec<String>,
}

#[derive(Deserialize, Default, PartialEq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum VerifyOutput {
    #[default]
    Always,
    OnFail,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileEdit {
    file: PathBuf,
    ops: Vec<ReplaceOp>,
}

/// Anchor form: `old` is the anchor and exactly one of `new` (replace it), `before` (insert ahead
/// of it) or `after` (insert behind it) says what to do; the last two keep the anchor
/// byte-identical and spare the agent from writing it out twice.
///
/// Range form: `from` .. `to` (inclusive) is replaced by `new`, so a long block is named by its
/// first and last line instead of being retyped. `lines` asserts how many lines the block spans.
#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct ReplaceOp {
    old: Option<String>,
    new: Option<String>,
    before: Option<String>,
    after: Option<String>,
    #[serde(default = "one")]
    count: usize,
    from: Option<String>,
    to: Option<String>,
    lines: Option<usize>,
}

fn one() -> usize {
    1
}

enum Resolved {
    Anchor {
        old: String,
        new: String,
    },
    Range {
        from: String,
        to: String,
        new: String,
        lines: usize,
    },
}

fn resolve_op(op: &ReplaceOp) -> Result<Resolved, &'static str> {
    if op.from.is_some() || op.to.is_some() {
        if op.old.is_some() || op.before.is_some() || op.after.is_some() || op.count != 1 {
            return Err("a range op uses only `from`, `to`, `new` and `lines`");
        }
        return match (&op.from, &op.to, &op.new, op.lines) {
            (Some(from), Some(to), Some(new), Some(lines)) => Ok(Resolved::Range {
                from: from.clone(),
                to: to.clone(),
                new: new.clone(),
                lines,
            }),
            _ => Err("a range op needs `from`, `to`, `new` and `lines` (how many lines it spans)"),
        };
    }
    if op.lines.is_some() {
        return Err("`lines` only applies to a range op (`from` and `to`)");
    }
    let Some(old) = &op.old else {
        return Err("an op needs `old` (or `from` and `to`)");
    };
    let set = [&op.new, &op.before, &op.after]
        .iter()
        .filter(|v| v.is_some())
        .count();
    if set != 1 {
        return Err("an op needs exactly one of `new`, `before`, `after`");
    }
    let new = match (&op.new, &op.before, &op.after) {
        (Some(n), _, _) => n.clone(),
        (_, Some(b), _) => format!("{b}{old}"),
        (_, _, Some(a)) => format!("{old}{a}"),
        _ => unreachable!("exactly one is set"),
    };
    Ok(Resolved::Anchor {
        old: old.clone(),
        new,
    })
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
    /// Other lines that scored the same: the guess is ambiguous between them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    also_at: Vec<usize>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Serialize)]
struct FileReport {
    file: String,
    replacements: usize,
    #[serde(skip_serializing_if = "is_false")]
    crlf: bool,
}

#[derive(Serialize)]
struct VerifyReport {
    /// Echoed only when the command failed; on success the agent already knows what it sent.
    #[serde(skip_serializing_if = "Option::is_none")]
    cmd: Option<String>,
    exit: Option<i32>,
    #[serde(skip_serializing_if = "String::is_empty")]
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
    println!("{}", serde_json::to_string(&v)?);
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

    let replacements: usize = staged.iter().map(|s| s.replacements).sum();

    if req.dry_run {
        let files: Vec<FileReport> = staged
            .iter()
            .map(|s| FileReport {
                file: s.rel.clone(),
                replacements: s.replacements,
                crlf: s.crlf,
            })
            .collect();
        print_json(serde_json::json!({
            "status": "dry_run_ok",
            "files_written": 0,
            "replacements": replacements,
            "files": files,
            "diff": render_diffs(&staged),
        }))?;
        return Ok(ExitCode::SUCCESS);
    }

    match write_all(&staged, req.durable) {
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
        let mut report = run_verify(&root, &tpl.replace("{touched}", &touched))?;
        failed = report.exit != Some(0);
        if !failed && req.verify_output == VerifyOutput::OnFail {
            report.tail.clear();
        }
        verify.push(report);
        if failed {
            break;
        }
    }

    print_json(serde_json::json!({
        "status": if failed { "verify_failed" } else { "applied" },
        "files_written": staged.len(),
        "replacements": replacements,
        "verify": verify,
        "diff": req.diff.then(|| render_diffs(&staged)),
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
        let (old_raw, new_raw) = match resolve_op(op) {
            Ok(Resolved::Anchor { old, new }) => (old, new),
            Ok(Resolved::Range {
                from,
                to,
                new,
                lines,
            }) => {
                match apply_range(&cur, crlf, &from, &to, &new, lines) {
                    Ok(next) => {
                        cur = next;
                        replacements += 1;
                    }
                    Err(mut e) => {
                        e.file = g.rel.clone();
                        e.op = Some(i);
                        errs.push(e);
                    }
                }
                continue;
            }
            Err(hint) => {
                errs.push(OpError {
                    op: Some(i),
                    kind: "bad_op".into(),
                    hint: Some(hint.into()),
                    ..file_error(&g.rel, "", None)
                });
                continue;
            }
        };
        if old_raw.is_empty() || old_raw == new_raw || op.count == 0 {
            errs.push(OpError {
                op: Some(i),
                kind: "empty_or_noop".into(),
                hint: Some("old must be non-empty, the edit must change it, count >= 1".into()),
                ..file_error(&g.rel, "", None)
            });
            continue;
        }
        // An LF-authored anchor on a CRLF file: adapt both sides so the file keeps its line endings.
        let (old, new) = if crlf && !old_raw.contains('\r') && !new_raw.contains('\r') {
            (old_raw.replace('\n', "\r\n"), new_raw.replace('\n', "\r\n"))
        } else {
            (old_raw.clone(), new_raw)
        };
        let positions: Vec<usize> = cur.match_indices(old.as_str()).map(|(p, _)| p).collect();
        if positions.len() != op.count {
            let mut e = OpError {
                op: Some(i),
                kind: "count_mismatch".into(),
                expected: Some(op.count),
                actual: Some(positions.len()),
                anchor_head: Some(head(&old_raw, 80)),
                ..file_error(&g.rel, "", None)
            };
            if positions.is_empty() {
                diagnose_missing(&cur, &old, &mut e);
            } else {
                e.matches_at = positions.iter().map(|p| line_of(&cur, *p)).collect();
                e.hint = Some(if positions.len() > op.count {
                    "matches more places than `count`: widen the anchor or raise `count`".into()
                } else {
                    "matches fewer places than `count`".into()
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

/// Replace the span from the single `from` match through the first `to` after it with `new`.
/// `lines` must equal the span's line count: a `to` that matches earlier or later than the
/// author meant changes the count, so the edit is refused instead of leaving half a block behind
/// (or eating code past it).
#[allow(clippy::result_large_err)] // an error is built once per failed op, never on a hot path
fn apply_range(
    text: &str,
    crlf: bool,
    from_raw: &str,
    to_raw: &str,
    new_raw: &str,
    lines: usize,
) -> Result<String, OpError> {
    let err = |kind: &str, hint: String| OpError {
        kind: kind.into(),
        hint: Some(hint),
        ..Default::default()
    };
    if from_raw.is_empty() || to_raw.is_empty() {
        return Err(err(
            "empty_or_noop",
            "`from` and `to` must be non-empty".into(),
        ));
    }
    let adapt = crlf && ![from_raw, to_raw, new_raw].iter().any(|s| s.contains('\r'));
    let fix = |s: &str| {
        if adapt {
            s.replace('\n', "\r\n")
        } else {
            s.to_string()
        }
    };
    let (from, to, new) = (fix(from_raw), fix(to_raw), fix(new_raw));

    let found: Vec<usize> = text.match_indices(from.as_str()).map(|(p, _)| p).collect();
    if found.len() != 1 {
        let mut e = OpError {
            kind: "count_mismatch".into(),
            expected: Some(1),
            actual: Some(found.len()),
            anchor_head: Some(head(from_raw, 80)),
            ..Default::default()
        };
        if found.is_empty() {
            diagnose_missing(text, &from, &mut e);
        } else {
            e.matches_at = found.iter().map(|p| line_of(text, *p)).collect();
            e.hint = Some("`from` matches more than once: widen it until it is unique".into());
        }
        return Err(e);
    }
    let start = found[0];
    let after_from = start + from.len();
    let Some(off) = text[after_from..].find(to.as_str()) else {
        return Err(OpError {
            matches_at: vec![line_of(text, start)],
            missing_line: Some(head(to_raw.trim(), 120)),
            ..err(
                "range_to_not_found",
                "`to` does not occur after `from`: the range runs forward only".into(),
            )
        });
    };
    let end = after_from + off + to.len();
    let first = line_of(text, start);
    let last = line_of(text, end.saturating_sub(1));
    let span = last - first + 1;
    let span_note = format!("`from` is at line {first}, `to` ends at line {last}: {span} lines");
    if lines != span {
        return Err(OpError {
            expected: Some(lines),
            actual: Some(span),
            ..err(
                "range_lines_mismatch",
                format!("{span_note}; fix `lines` or tighten `from`/`to`"),
            )
        });
    }
    if text[start..end] == *new.as_str() {
        return Err(err(
            "empty_or_noop",
            "the range already equals `new`".into(),
        ));
    }
    Ok(format!("{}{}{}", &text[..start], new, &text[end..]))
}

fn diagnose_missing(text: &str, old: &str, e: &mut OpError) {
    let lines: Vec<&str> = old.lines().collect();
    let Some(j) = lines
        .iter()
        .position(|l| !l.trim().is_empty() && !text.contains(*l))
    else {
        e.hint = Some(
            "every anchor line exists but not together: check blank lines, indentation, or an earlier op's edit"
                .into(),
        );
        return;
    };
    e.missing_line = Some(head(lines[j].trim(), 120));
    e.anchor_head = None;
    e.nearest = nearest_line(text, &lines, j);
    e.hint = Some(if e.nearest.is_some() {
        "anchor line not found: see `nearest` (line numbers follow earlier ops in this file)".into()
    } else {
        "anchor line not found and nothing close enough to guess: re-probe the window".into()
    });
}

/// A line with whitespace runs collapsed to one space, remembering where each kept char came from
/// so a match can be shown as the real, copy-pasteable text.
struct Squashed {
    chars: Vec<char>,
    map: Vec<usize>,
}

fn squash(s: &str) -> Squashed {
    let mut chars = Vec::new();
    let mut map = Vec::new();
    let mut pending_space: Option<usize> = None;
    for (i, c) in s.chars().enumerate() {
        if c.is_whitespace() {
            if !chars.is_empty() && pending_space.is_none() {
                pending_space = Some(i);
            }
        } else {
            if let Some(p) = pending_space.take() {
                chars.push(' ');
                map.push(p);
            }
            chars.push(c);
            map.push(i);
        }
    }
    Squashed { chars, map }
}

fn nearest_line(text: &str, lines: &[&str], j: usize) -> Option<Nearest> {
    let target = squash(lines[j]);
    let content = target.chars.iter().filter(|c| !c.is_whitespace()).count();
    if content < HINT_MIN_CONTENT {
        return None;
    }
    let tstr: String = target.chars.iter().collect();
    let tlen = target.chars.len();
    let flat_of = |l: &str| -> String { squash(l).chars.iter().collect() };
    let prev = j
        .checked_sub(1)
        .map(|k| flat_of(lines[k]))
        .filter(|s| !s.is_empty());
    let next = lines
        .get(j + 1)
        .map(|l| flat_of(l))
        .filter(|s| !s.is_empty());

    let hay: Vec<(&str, Squashed)> = text.lines().map(|l| (l, squash(l))).collect();
    let flat: Vec<String> = hay.iter().map(|(_, s)| s.chars.iter().collect()).collect();

    // (score with context bonus, raw ratio, 1-based line, text to show)
    let mut scored: Vec<(f32, f32, usize, String)> = Vec::new();
    for (i, (orig, sq)) in hay.iter().enumerate() {
        let clen = sq.chars.len();
        if clen == 0 || clen * 3 < tlen || clen > 4000 {
            continue;
        }
        let (ratio, s, e) = similarity(&tstr, &sq.chars, tlen);
        if ratio < HINT_MIN_RATIO {
            continue;
        }
        let mut score = ratio;
        if prev.as_ref().is_some_and(|p| i > 0 && flat[i - 1] == *p) {
            score += CONTEXT_BONUS;
        }
        if next.as_ref().is_some_and(|n| flat.get(i + 1) == Some(n)) {
            score += CONTEXT_BONUS;
        }
        scored.push((score, ratio, i + 1, show(orig, sq, s, e)));
    }
    let best = scored.iter().map(|s| s.0).reduce(f32::max)?;
    let mut top = scored.into_iter().filter(|s| best - s.0 <= TIE_EPS);
    let (_, ratio, line, text) = top.next()?;
    Some(Nearest {
        line,
        text,
        ratio: (f64::from(ratio) * 100.0).round() / 100.0,
        also_at: top.map(|s| s.2).take(ALSO_AT_MAX).collect(),
    })
}

/// Similarity of `target` to `cand` plus the matched char range in `cand`. An anchor is often a
/// fragment of a long line (markdown, JSX), so a candidate much longer than the target is scored
/// by its best target-sized window.
fn similarity(target: &str, cand: &[char], tlen: usize) -> (f32, usize, usize) {
    if cand.len() <= tlen * 2 {
        let s: String = cand.iter().collect();
        return (
            TextDiff::from_chars(target, s.as_str()).ratio(),
            0,
            cand.len(),
        );
    }
    let step = (tlen / 4).max(1);
    let mut best = (0.0f32, 0usize, 0usize);
    let mut start = 0;
    loop {
        let end = (start + tlen + tlen / 4).min(cand.len());
        let window: String = cand[start..end].iter().collect();
        let r = TextDiff::from_chars(target, window.as_str()).ratio();
        if r > best.0 {
            best = (r, start, end);
        }
        if end == cand.len() {
            break;
        }
        start += step;
    }
    best
}

/// The real text of squashed range `s..e`, ellipsised where it is part of a longer line.
fn show(line: &str, sq: &Squashed, s: usize, e: usize) -> String {
    let orig: Vec<char> = line.chars().collect();
    let mut out: String = orig[sq.map[s]..=sq.map[e - 1]].iter().collect();
    if s > 0 {
        out.insert(0, '…');
    }
    if e < sq.chars.len() {
        out.push('…');
    }
    head(&out, 200)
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

fn write_all(staged: &[Staged], durable: bool) -> Result<(), WriteFail> {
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
        if durable {
            tmp.as_file().sync_all().map_err(|e| io(&[], &e))?;
        }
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
    if durable {
        // Make the renames themselves survive a power cut. Not every platform can open a directory.
        let dirs: BTreeSet<&Path> = staged.iter().filter_map(|s| s.path.parent()).collect();
        for d in dirs {
            if let Ok(f) = fs::File::open(d) {
                let _ = f.sync_all();
            }
        }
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
        cmd: (out.status.code() != Some(0)).then(|| cmd.to_string()),
        exit: out.status.code(),
        tail: tail.join("\n"),
    })
}
