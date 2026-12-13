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
    resolve_new_in_root, shell_quote,
};
use crate::json_edit::{self, JsonOp};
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
  "on_verify_fail": "keep",
  "edits": [
    { "file": "src/a.ts", "ops": [
      { "old": "const ready = Boolean(open && record);", "new": "const ready = Boolean(open && record && !loading);" },
      { "old": "import { a } from './a';", "after": "\nimport { b } from './b';" },
      { "old": "export function useX(", "new": "export function useX(\n  // ...\n", "count": 1 },
      { "from": "export function old() {", "to": "\n}\n", "new": "export function old() {\n  return 1;\n}\n", "lines": 12 }
    ] },
    { "file": "package.json", "ops": [
      { "set": "/scripts/lint", "value": "eslint ." },
      { "delete": "/scripts/old" }
    ] },
    { "file": "src/new.ts", "create": "export const x = 1;\n" }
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
    /// `keep` leaves the edited files in place for a fix-forward; `revert` restores them.
    #[serde(default)]
    on_verify_fail: OnVerifyFail,
    #[serde(default, deserialize_with = "supplied")]
    edits: Option<Vec<FileEdit>>,
    #[serde(default, deserialize_with = "supplied")]
    each: Option<Vec<SharedEdit>>,
    #[serde(default, deserialize_with = "supplied")]
    replace: Option<Vec<ReplacementGroup>>,
    #[serde(default)]
    verify: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SharedEdit {
    at: Vec<(PathBuf, String)>,
    #[serde(default, deserialize_with = "supplied")]
    new: Option<String>,
    #[serde(default, deserialize_with = "supplied")]
    before: Option<String>,
    #[serde(default, deserialize_with = "supplied")]
    after: Option<String>,
    #[serde(default, deserialize_with = "supplied")]
    below: Option<String>,
}

// A missing field is optional, but an explicit null must not hide a conflicting action.
fn supplied<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(d).map(Some)
}

const MAX_SHARED_BYTES: usize = 32 * 1024 * 1024;

#[derive(Deserialize)]
struct ReplacementGroup(String, Vec<(String, String, String)>);

fn grouped_replacements(groups: Vec<ReplacementGroup>) -> Result<Vec<FileEdit>> {
    let mut edits = Vec::new();
    let mut remaining = MAX_SHARED_BYTES;
    for ReplacementGroup(dir, rows) in groups {
        if rows.is_empty() || (dir != "." && !dir.split('/').all(valid_component)) {
            bail!("`replace` needs a relative directory (or `.`) and at least one row");
        }
        for (name, old, new) in rows {
            if !valid_component(&name) {
                bail!("`replace` needs a filename without directory components");
            }
            remaining = remaining
                .checked_sub(dir.len() + 1 + name.len() + old.len() + new.len())
                .context("expanded `replace` payload exceeds 32 MiB")?;
            edits.push(FileEdit {
                file: Path::new(&dir).join(name),
                ops: vec![ReplaceOp {
                    old: Some(old),
                    new: Some(new),
                    count: 1,
                    ..Default::default()
                }],
                create: None,
            });
        }
    }
    Ok(edits)
}

fn valid_component(s: &str) -> bool {
    !matches!(s, "" | "." | "..") && !s.contains(['/', '\\', ':', '\0'])
}

impl ApplyRequest {
    fn take_edits(&mut self) -> Result<Vec<FileEdit>> {
        let shared = match (self.edits.take(), self.each.take(), self.replace.take()) {
            (Some(edits), None, None) if !edits.is_empty() => return Ok(edits),
            (None, Some(groups), None) if !groups.is_empty() => groups,
            (None, None, Some(groups)) if !groups.is_empty() => {
                return grouped_replacements(groups)
            }
            _ => bail!("provide exactly one nonempty array: `edits`, `each` or `replace`"),
        };
        let mut edits = Vec::new();
        // Avoid expanding a small shared request into unbounded copies of the payload.
        let mut remaining = MAX_SHARED_BYTES;
        for group in shared {
            if group.at.is_empty() {
                bail!("`each.at` needs at least one [file, anchor] pair");
            }
            if let Some(line) = &group.below {
                if group.new.is_some() || group.before.is_some() || group.after.is_some() {
                    bail!("`below` cannot be combined with another action");
                }
                if line.is_empty() || line.contains(['\r', '\n']) {
                    bail!("`below` needs one nonempty line without a line ending");
                }
            }
            let bytes = [&group.new, &group.before, &group.after, &group.below]
                .into_iter()
                .flatten()
                .map(String::len)
                .sum::<usize>();
            remaining = remaining
                .checked_sub(bytes.saturating_mul(group.at.len()))
                .context("expanded `each` payload exceeds 32 MiB")?;
            for (file, old) in group.at {
                let after = if let Some(line) = &group.below {
                    if old.trim().is_empty() || old.contains(['\r', '\n']) {
                        bail!("`below` needs a nonblank, single-line anchor");
                    }
                    let indent = &old[..old.len() - old.trim_start_matches([' ', '\t']).len()];
                    Some(format!("\n{indent}{line}"))
                } else {
                    group.after.clone()
                };
                let op = ReplaceOp {
                    old: Some(old),
                    new: group.new.clone(),
                    before: group.before.clone(),
                    after,
                    whole_line: group.below.is_some(),
                    count: 1,
                    ..Default::default()
                };
                edits.push(FileEdit {
                    file,
                    ops: vec![op],
                    create: None,
                });
            }
        }
        Ok(edits)
    }
}

#[derive(Deserialize, Default, PartialEq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum VerifyOutput {
    #[default]
    Always,
    OnFail,
}

#[derive(Deserialize, Default, PartialEq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum OnVerifyFail {
    #[default]
    Keep,
    Revert,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileEdit {
    file: PathBuf,
    #[serde(default)]
    ops: Vec<ReplaceOp>,
    /// Full content of a new file; the path must not exist yet. Used instead of `ops`.
    create: Option<String>,
}

/// Anchor form: `old` is the anchor and exactly one of `new` (replace it), `before` (insert ahead
/// of it) or `after` (insert behind it) says what to do; the last two keep the anchor
/// byte-identical and spare the agent from writing it out twice.
///
/// Range form: `from` .. `to` (inclusive) is replaced by `new`, so a long block is named by its
/// first and last line instead of being retyped. `lines` says how many lines the block spans; it
/// is needed only when `to` occurs more than once after `from`, or the block is long.
///
/// JSON form: `set` (a JSON Pointer) + `value`, or `delete`, edits one member of a JSON file
/// without reformatting the rest of it.
#[derive(Deserialize, Clone, Default)]
#[serde(deny_unknown_fields)]
struct ReplaceOp {
    #[serde(skip)]
    whole_line: bool,
    old: Option<String>,
    new: Option<String>,
    before: Option<String>,
    after: Option<String>,
    #[serde(default = "one")]
    count: usize,
    from: Option<String>,
    to: Option<String>,
    lines: Option<usize>,
    set: Option<String>,
    #[serde(default, deserialize_with = "present")]
    value: Option<serde_json::Value>,
    delete: Option<String>,
}

fn one() -> usize {
    1
}

/// `"value": null` is a real value (set a key to null), not an absent field.
fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<serde_json::Value>, D::Error> {
    serde_json::Value::deserialize(d).map(Some)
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
        lines: Option<usize>,
    },
    Json(JsonOp),
}

fn resolve_op(op: &ReplaceOp) -> Result<Resolved, &'static str> {
    if op.set.is_some() || op.delete.is_some() || op.value.is_some() {
        if op.old.is_some()
            || op.new.is_some()
            || op.before.is_some()
            || op.after.is_some()
            || op.from.is_some()
            || op.to.is_some()
            || op.lines.is_some()
            || op.count != 1
        {
            return Err("a JSON op uses only `set` + `value`, or only `delete`");
        }
        return match (&op.set, &op.value, &op.delete) {
            (Some(ptr), Some(value), None) => Ok(Resolved::Json(JsonOp::Set {
                ptr: ptr.clone(),
                value: value.clone(),
            })),
            (None, None, Some(ptr)) => Ok(Resolved::Json(JsonOp::Delete { ptr: ptr.clone() })),
            _ => Err("a JSON op needs `set` + `value` (set or add a key) or `delete`"),
        };
    }
    if op.from.is_some() || op.to.is_some() {
        if op.old.is_some() || op.before.is_some() || op.after.is_some() || op.count != 1 {
            return Err("a range op uses only `from`, `to`, `new` and `lines`");
        }
        return match (&op.from, &op.to, &op.new, op.lines) {
            (Some(from), Some(to), Some(new), lines) => Ok(Resolved::Range {
                from: from.clone(),
                to: to.clone(),
                new: new.clone(),
                lines,
            }),
            _ => {
                Err("a range op needs `from`, `to` and `new` (and `lines` when `to` is not unique)")
            }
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
    #[serde(skip_serializing_if = "is_false")]
    created: bool,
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
    /// Content of a file to create (then `ops` is empty).
    create: Option<String>,
}

struct Staged {
    path: PathBuf,
    rel: String,
    original: Vec<u8>,
    updated: String,
    replacements: usize,
    crlf: bool,
    /// A new file: `original` is empty and undoing it means deleting the file.
    created: bool,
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
    let mut req: ApplyRequest = serde_json::from_str(raw).context("invalid apply request JSON")?;
    let root = req
        .root
        .canonicalize()
        .with_context(|| format!("root not found: {}", req.root.display()))?;
    let shared = req.each.is_some() || req.replace.is_some();
    let edits = req.take_edits()?;
    let mut seen = BTreeSet::new();

    // Resolve and group by canonical path so two entries for one file apply in order to one buffer.
    let mut errors: Vec<OpError> = Vec::new();
    let mut groups: Vec<Group> = Vec::new();
    for e in edits {
        let shown = e.file.display().to_string();
        let resolved = if e.create.is_some() {
            resolve_new_in_root(&root, &e.file)
        } else {
            resolve_in_root(&root, &e.file)
        };
        let path = match resolved {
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
        if let Some(content) = &e.create {
            let problem = if !e.ops.is_empty() {
                Some((
                    "create_with_ops",
                    "`create` and `ops` cannot share one entry",
                ))
            } else if path.exists() {
                Some((
                    "already_exists",
                    "`create` only makes new files; edit an existing one with `ops`",
                ))
            } else if content.contains('\0') {
                Some(("binary_content", "`create` writes text only"))
            } else if groups.iter().any(|g| g.path == path) {
                Some(("duplicate_file", "the same new file is created twice"))
            } else {
                None
            };
            match problem {
                Some((kind, hint)) => errors.push(file_error(&shown, kind, Some(hint.into()))),
                None => groups.push(Group {
                    rel: rel(&root, &path),
                    path,
                    ops: Vec::new(),
                    create: Some(content.clone()),
                }),
            }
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
        if shared {
            let anchor = e.ops[0]
                .old
                .as_deref()
                .unwrap_or_default()
                .replace("\r\n", "\n");
            if !seen.insert((path.clone(), anchor)) {
                errors.push(file_error(&shown, "duplicate_target", None));
                continue;
            }
        }
        match groups.iter_mut().find(|g| g.path == path) {
            Some(g) => g.ops.extend(e.ops),
            None => groups.push(Group {
                rel: rel(&root, &path),
                path,
                ops: e.ops,
                create: None,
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
                created: s.created,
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

    let created_dirs = match write_all(&staged, req.durable) {
        Ok(dirs) => dirs,
        Err(WriteFail::Changed(errs)) => return abort(errs),
        Err(WriteFail::Io {
            written,
            created_dirs,
            error,
        }) => {
            // Some renames may already have landed: put those files back so the tree stays whole.
            let landed: Vec<&Staged> = staged.iter().filter(|s| written.contains(&s.rel)).collect();
            let back = revert(&landed, &created_dirs);
            print_json(serde_json::json!({
                "status": "write_failed",
                "files_written": back.kept.len(),
                "rolled_back": back.restored,
                "not_reverted": (!back.kept.is_empty()).then_some(back.kept),
                "error": error,
            }))?;
            return Ok(ExitCode::from(1));
        }
    };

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

    let reverted = (failed && req.on_verify_fail == OnVerifyFail::Revert).then(|| {
        let all: Vec<&Staged> = staged.iter().collect();
        revert(&all, &created_dirs)
    });
    let created = staged.iter().filter(|s| s.created).count();
    print_json(serde_json::json!({
        "status": if failed { "verify_failed" } else { "applied" },
        "files_written": reverted.as_ref().map_or(staged.len(), |r| r.kept.len()),
        "created": (created > 0 && reverted.is_none()).then_some(created),
        "replacements": replacements,
        "reverted": reverted.as_ref().map(|r| r.restored),
        "not_reverted": reverted
            .as_ref()
            .filter(|r| !r.kept.is_empty())
            .map(|r| r.kept.clone()),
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

// `match_indices` skips the second possible start of `aa` in `aaa`.
fn literal_positions(
    text: &str,
    needle: &str,
    field: &str,
    mut cursor: usize,
) -> Result<Vec<usize>, Box<OpError>> {
    let mut positions = Vec::new();
    let step = needle.chars().next().expect("nonempty anchor").len_utf8();
    while let Some(offset) = text[cursor..].find(needle) {
        let start = cursor + offset;
        if let Some(&prev) = positions.last() {
            if start < prev + needle.len() {
                return Err(Box::new(OpError {
                    kind: "overlapping_matches".into(),
                    matches_at: vec![line_of(text, prev), line_of(text, start)],
                    hint: Some(format!("`{field}` matches overlap: widen the anchor")),
                    ..Default::default()
                }));
            }
        }
        positions.push(start);
        cursor = start + step;
    }
    Ok(positions)
}

fn stage(g: &Group) -> Result<Staged, Vec<OpError>> {
    if let Some(content) = &g.create {
        return Ok(Staged {
            path: g.path.clone(),
            rel: g.rel.clone(),
            original: Vec::new(),
            updated: content.clone(),
            replacements: 0,
            crlf: is_pure_crlf(content),
            created: true,
        });
    }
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
            Ok(Resolved::Json(jop)) => {
                match json_edit::apply(&cur, crlf, &jop) {
                    Ok(next) => {
                        cur = next;
                        replacements += 1;
                    }
                    Err(je) => errs.push(OpError {
                        op: Some(i),
                        kind: je.kind.into(),
                        hint: Some(je.hint),
                        ..file_error(&g.rel, "", None)
                    }),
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
        let positions = match literal_positions(&cur, &old, "old", 0) {
            Ok(positions) => positions,
            Err(mut error) => {
                error.file = g.rel.clone();
                error.op = Some(i);
                errs.push(*error);
                continue;
            }
        };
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
        if op.whole_line {
            let start = positions[0];
            let rest = &cur[start + old.len()..];
            if !(start == 0 || cur[..start].ends_with('\n'))
                || !(rest.is_empty() || rest.starts_with('\n') || rest.starts_with("\r\n"))
            {
                errs.push(OpError {
                    op: Some(i),
                    ..file_error(
                        &g.rel,
                        "partial_line",
                        Some("`below` requires the complete line including indentation".into()),
                    )
                });
                continue;
            }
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
            created: false,
        })
    } else {
        Err(errs)
    }
}

/// A range span longer than this must be confirmed with `lines`; a shorter one with a `to` that
/// occurs once after `from` needs no count.
const UNCHECKED_RANGE_MAX_LINES: usize = 40;
/// Candidate end lines named in a range error.
const RANGE_CANDIDATES_SHOWN: usize = 6;

/// Replace the span from the single `from` match through a `to` after it with `new`.
///
/// Every `to` after `from` is a candidate end. With `lines`, the candidate whose span covers
/// exactly that many lines is the one meant: a closer like `}` that also occurs earlier no longer
/// ends the range early, and a wrong count is refused instead of leaving half a block behind.
/// Without `lines`, `to` must occur exactly once after `from` and the span must stay short; a
/// long span is where an overrun costs most, so it has to be confirmed by counting.
#[allow(clippy::result_large_err)] // an error is built once per failed op, never on a hot path
fn apply_range(
    text: &str,
    crlf: bool,
    from_raw: &str,
    to_raw: &str,
    new_raw: &str,
    lines: Option<usize>,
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

    let found = literal_positions(text, &from, "from", 0).map_err(|e| *e)?;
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
    let first = line_of(text, start);

    // Every `to` after `from`: (end byte, line the match ends on). Lines are counted
    // incrementally so a closer like `}` that occurs thousands of times stays linear.
    let mut ends: Vec<(usize, usize)> = Vec::new();
    let (mut cursor, mut cursor_line) = (start, first);
    for off in literal_positions(text, &to, "to", after_from).map_err(|e| *e)? {
        let end = off + to.len();
        let last_byte = end - 1;
        cursor_line += text.as_bytes()[cursor..last_byte]
            .iter()
            .filter(|b| **b == b'\n')
            .count();
        cursor = last_byte;
        ends.push((end, cursor_line));
    }
    if ends.is_empty() {
        return Err(OpError {
            matches_at: vec![first],
            missing_line: Some(head(to_raw.trim(), 120)),
            ..err(
                "range_to_not_found",
                "`to` does not occur after `from`: the range runs forward only".into(),
            )
        });
    }
    let span = |last: usize| last - first + 1;
    let listed = || {
        let shown: Vec<String> = ends
            .iter()
            .take(RANGE_CANDIDATES_SHOWN)
            .map(|(_, l)| format!("line {l} ({} lines)", span(*l)))
            .collect();
        let more = ends.len().saturating_sub(RANGE_CANDIDATES_SHOWN);
        format!(
            "{}{}",
            shown.join(", "),
            if more > 0 {
                format!(", and {more} more")
            } else {
                String::new()
            }
        )
    };
    let candidate_lines = || -> Vec<usize> {
        ends.iter()
            .take(RANGE_CANDIDATES_SHOWN)
            .map(|(_, l)| *l)
            .collect()
    };

    let end = match lines {
        Some(n) => {
            let hits: Vec<&(usize, usize)> = ends.iter().filter(|(_, l)| span(*l) == n).collect();
            match hits.as_slice() {
                [hit] => hit.0,
                [] => {
                    let hint = if ends.len() == 1 {
                        format!(
                            "`from` is at line {first}, `to` ends at line {}: {} lines; fix `lines` or tighten `from`/`to`",
                            ends[0].1,
                            span(ends[0].1)
                        )
                    } else {
                        format!(
                            "`from` is at line {first}; `to` occurs {} times after it, ending at {}: none spans {n} lines; set `lines` to the span you mean or widen `to` until it occurs once",
                            ends.len(),
                            listed()
                        )
                    };
                    return Err(OpError {
                        expected: Some(n),
                        actual: Some(span(ends[0].1)),
                        matches_at: candidate_lines(),
                        ..err("range_lines_mismatch", hint)
                    });
                }
                _ => {
                    return Err(OpError {
                        matches_at: vec![hits[0].1],
                        ..err(
                            "range_to_ambiguous",
                            "`to` occurs twice on the line the range would end on: widen `to` until it occurs once".into(),
                        )
                    });
                }
            }
        }
        None => match ends.as_slice() {
            [(end, last)] if span(*last) <= UNCHECKED_RANGE_MAX_LINES => *end,
            [(_, last)] => {
                return Err(OpError {
                    actual: Some(span(*last)),
                    matches_at: vec![*last],
                    ..err(
                        "range_needs_lines",
                        format!(
                            "`from` is at line {first}, `to` ends at line {last}: {} lines, more than {UNCHECKED_RANGE_MAX_LINES}; pass `lines: {}` to confirm the block is that long",
                            span(*last),
                            span(*last)
                        ),
                    )
                });
            }
            _ => {
                return Err(OpError {
                    actual: Some(ends.len()),
                    matches_at: candidate_lines(),
                    ..err(
                        "range_to_ambiguous",
                        format!(
                            "`from` is at line {first}; `to` occurs {} times after it, ending at {}: pass `lines` with the span you mean, or widen `to` until it occurs once",
                            ends.len(),
                            listed()
                        ),
                    )
                });
            }
        },
    };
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
    Io {
        written: Vec<String>,
        created_dirs: Vec<PathBuf>,
        error: String,
    },
}

#[cfg(unix)]
fn new_file_mode(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o644))
}

#[cfg(not(unix))]
fn new_file_mode(_: &Path) -> std::io::Result<()> {
    Ok(())
}

fn prepare_temp(s: &Staged, durable: bool) -> std::io::Result<tempfile::NamedTempFile> {
    let parent = s.path.parent().unwrap_or(Path::new("."));
    let mut tmp = tempfile::Builder::new()
        .prefix(".batchx-")
        .tempfile_in(parent)?;
    tmp.write_all(s.updated.as_bytes())?;
    if s.created {
        new_file_mode(tmp.path())?;
    } else {
        fs::set_permissions(tmp.path(), fs::metadata(&s.path)?.permissions())?;
    }
    if durable {
        tmp.as_file().sync_all()?;
    }
    Ok(tmp)
}

/// Write every staged file. Returns the directories it had to create, shallowest first.
fn write_all(staged: &[Staged], durable: bool) -> Result<Vec<PathBuf>, WriteFail> {
    // Another agent may share the checkout: refuse if any file moved under us since phase 1.
    let changed: Vec<OpError> = staged
        .iter()
        .filter(|s| {
            if s.created {
                s.path.exists()
            } else {
                fs::read(&s.path).map_or(true, |now| now != s.original)
            }
        })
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

    let mut new_dirs: BTreeSet<PathBuf> = BTreeSet::new();
    for s in staged.iter().filter(|s| s.created) {
        let mut p = s.path.parent();
        while let Some(d) = p {
            if d.exists() {
                break;
            }
            new_dirs.insert(d.to_path_buf());
            p = d.parent();
        }
    }
    let new_dirs: Vec<PathBuf> = new_dirs.into_iter().collect();
    let io = |written: &[String], e: &dyn std::fmt::Display| WriteFail::Io {
        written: written.to_vec(),
        created_dirs: new_dirs.clone(),
        error: e.to_string(),
    };
    for d in &new_dirs {
        fs::create_dir(d).map_err(|e| io(&[], &e))?;
    }

    // Bound I/O fanout; no rename starts until every temporary file is ready.
    let prepared = if staged.len() >= 32 {
        let chunks: Vec<_> = staged
            .par_chunks(staged.len().div_ceil(4))
            .map(|chunk| {
                chunk
                    .iter()
                    .map(|s| prepare_temp(s, durable))
                    .collect::<std::io::Result<Vec<_>>>()
            })
            .collect::<std::io::Result<_>>()
            .map_err(|e| io(&[], &e))?;
        chunks.into_iter().flatten().collect()
    } else {
        staged
            .iter()
            .map(|s| prepare_temp(s, durable))
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(|e| io(&[], &e))?
    };
    let mut written = Vec::new();
    for (tmp, s) in prepared.into_iter().zip(staged) {
        let landed = if s.created {
            tmp.persist_noclobber(&s.path)
        } else {
            tmp.persist(&s.path)
        };
        landed.map_err(|e| io(&written, &e.error))?;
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
    Ok(new_dirs)
}

struct Reverted {
    restored: usize,
    /// Files left as they are: something else changed them after batchx wrote them.
    kept: Vec<String>,
}

fn restore(s: &Staged) -> std::io::Result<()> {
    let parent = s.path.parent().unwrap_or(Path::new("."));
    let mut tmp = tempfile::Builder::new()
        .prefix(".batchx-")
        .tempfile_in(parent)?;
    tmp.write_all(&s.original)?;
    fs::set_permissions(tmp.path(), fs::metadata(&s.path)?.permissions())?;
    tmp.persist(&s.path).map_err(|e| e.error)?;
    Ok(())
}

/// Put every file back to its original bytes (delete the ones batchx created, then the empty
/// directories it made). A file whose content is no longer what batchx wrote is left alone: a
/// verify command such as `prettier --write` or another agent changed it, and that work is not
/// ours to throw away.
fn revert(staged: &[&Staged], created_dirs: &[PathBuf]) -> Reverted {
    let mut restored = 0;
    let mut kept = Vec::new();
    for s in staged {
        let ours = fs::read(&s.path).is_ok_and(|now| now == s.updated.as_bytes());
        let done = ours
            && if s.created {
                fs::remove_file(&s.path).is_ok()
            } else {
                restore(s).is_ok()
            };
        if done {
            restored += 1;
        } else {
            kept.push(s.rel.clone());
        }
    }
    for d in created_dirs.iter().rev() {
        let _ = fs::remove_dir(d); // fails, harmlessly, when something else lives there
    }
    Reverted { restored, kept }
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
