use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn batchx(args: &[&str], stdin: &str) -> (i32, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_batchx"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let o = child.wait_with_output().unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn apply(req: Value) -> (i32, Value) {
    let (code, out, err) = batchx(&["apply"], &req.to_string());
    let v = serde_json::from_str(&out).unwrap_or_else(|_| panic!("stdout not JSON: {out} / {err}"));
    (code, v)
}

fn root(dir: &tempfile::TempDir) -> String {
    dir.path().canonicalize().unwrap().display().to_string()
}

fn write(dir: &Path, name: &str, body: &str) {
    let p = dir.join(name);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

fn read(dir: &Path, name: &str) -> String {
    fs::read_to_string(dir.join(name)).unwrap()
}

#[test]
fn applies_all_files_and_runs_verify_with_touched() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "src/a.ts", "const a = 1;\nconst b = 2;\n");
    write(d.path(), "src/b ts.ts", "export function f() {}\n");
    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [
            {"file": "src/a.ts", "ops": [{"old": "const a = 1;", "new": "const a = 10;"}]},
            {"file": "src/b ts.ts", "ops": [{"old": "f()", "new": "g()"}]}
        ],
        "verify": ["echo checked {touched}"]
    }));
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["status"], "applied");
    assert_eq!(v["files_written"], 2);
    assert_eq!(read(d.path(), "src/a.ts"), "const a = 10;\nconst b = 2;\n");
    assert_eq!(read(d.path(), "src/b ts.ts"), "export function g() {}\n");
    assert_eq!(v["verify"][0]["tail"], "checked src/a.ts src/b ts.ts");
}

#[test]
fn any_mismatch_writes_nothing_and_points_at_nearest_line() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.ts", "const a = 1;\n");
    write(
        d.path(),
        "b.ts",
        "line one\n  const ready = Boolean(open && record);\nline three\n",
    );
    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [
            {"file": "a.ts", "ops": [{"old": "const a = 1;", "new": "const a = 2;"}]},
            {"file": "b.ts", "ops": [{"old": "const ready = Boolean(open && recrd);", "new": "x"}]}
        ]
    }));
    assert_eq!(code, 2);
    assert_eq!(v["status"], "aborted");
    assert_eq!(v["files_written"], 0);
    assert_eq!(read(d.path(), "a.ts"), "const a = 1;\n");
    let e = &v["errors"][0];
    assert_eq!(e["file"], "b.ts");
    assert_eq!(e["actual"], 0);
    assert_eq!(e["nearest"]["line"], 2);
}

#[test]
fn typo_inside_a_long_line_still_gets_a_nearest_window() {
    let d = tempfile::tempdir().unwrap();
    let long = format!(
        "{} The unit of work is the question set, not the file. {}",
        "a ".repeat(150),
        "b ".repeat(150)
    );
    write(d.path(), "doc.md", &format!("intro\n{long}\n"));
    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [{"file": "doc.md", "ops": [{"old": "The unit of work is the question set, not teh file.", "new": "x"}]}]
    }));
    assert_eq!(code, 2);
    let n = &v["errors"][0]["nearest"];
    assert_eq!(n["line"], 2, "{v}");
    assert!(n["text"].as_str().unwrap().contains("not the file"), "{v}");
}

#[test]
fn reports_every_error_across_files_in_one_pass() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.ts", "x x\n");
    write(d.path(), "b.ts", "y\n");
    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [
            {"file": "a.ts", "ops": [{"old": "x", "new": "z"}]},
            {"file": "b.ts", "ops": [{"old": "nope", "new": "z"}, {"old": "y", "new": "y"}]},
            {"file": "missing.ts", "ops": [{"old": "a", "new": "b"}]}
        ]
    }));
    assert_eq!(code, 2);
    let kinds: Vec<&str> = v["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"file_not_found"));
    assert!(kinds.contains(&"empty_or_noop"));
    assert_eq!(kinds.iter().filter(|k| **k == "count_mismatch").count(), 2);
    let multi = v["errors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["file"] == "a.ts")
        .unwrap();
    assert_eq!(multi["actual"], 2);
    assert_eq!(multi["matches_at"], serde_json::json!([1, 1]));
}

#[test]
fn crlf_file_keeps_crlf_with_lf_anchor() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "w.txt", "alpha\r\nbeta\r\ngamma\r\n");
    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [{"file": "w.txt", "ops": [{"old": "alpha\nbeta", "new": "alpha\nBETA\nextra"}]}]
    }));
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["files"][0]["eol"], "crlf");
    assert_eq!(
        read(d.path(), "w.txt"),
        "alpha\r\nBETA\r\nextra\r\ngamma\r\n"
    );
}

#[cfg(unix)]
#[test]
fn preserves_file_mode() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "run.sh", "#!/bin/sh\necho a\n");
    let p = d.path().join("run.sh");
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    let (code, _) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [{"file": "run.sh", "ops": [{"old": "echo a", "new": "echo b"}]}]
    }));
    assert_eq!(code, 0);
    assert_eq!(
        fs::metadata(&p).unwrap().permissions().mode() & 0o777,
        0o755
    );
}

#[test]
fn blocks_outside_root_secret_and_git_files() {
    let outer = tempfile::tempdir().unwrap();
    write(outer.path(), "outside.txt", "a\n");
    write(outer.path(), "repo/.env", "TOKEN=x\n");
    write(outer.path(), "repo/.git/config", "a\n");
    let r = outer.path().join("repo").canonicalize().unwrap();
    let (code, v) = apply(serde_json::json!({
        "root": r,
        "edits": [
            {"file": "../outside.txt", "ops": [{"old": "a", "new": "b"}]},
            {"file": ".env", "ops": [{"old": "x", "new": "y"}]},
            {"file": ".git/config", "ops": [{"old": "a", "new": "b"}]}
        ]
    }));
    assert_eq!(code, 2);
    let kinds: Vec<&str> = v["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "outside_root",
            "blocked_secret_file",
            "blocked_git_internal"
        ]
    );
    assert_eq!(read(outer.path(), "outside.txt"), "a\n");
}

#[test]
fn duplicate_entries_for_one_file_apply_in_order() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.ts", "one\n");
    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [
            {"file": "a.ts", "ops": [{"old": "one", "new": "two"}]},
            {"file": "./a.ts", "ops": [{"old": "two", "new": "three"}]}
        ]
    }));
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["files_written"], 1);
    assert_eq!(read(d.path(), "a.ts"), "three\n");
}

#[test]
fn verify_failure_stops_chain_with_exit_3() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.ts", "one\n");
    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [{"file": "a.ts", "ops": [{"old": "one", "new": "two"}]}],
        "verify": ["echo boom; exit 4", "echo never"]
    }));
    assert_eq!(code, 3);
    assert_eq!(v["status"], "verify_failed");
    assert_eq!(v["verify"].as_array().unwrap().len(), 1);
    assert_eq!(v["verify"][0]["exit"], 4);
    assert_eq!(read(d.path(), "a.ts"), "two\n");
}

#[test]
fn dry_run_writes_nothing_and_returns_diff() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.ts", "one\n");
    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "dry_run": true,
        "edits": [{"file": "a.ts", "ops": [{"old": "one", "new": "two"}]}],
        "verify": ["exit 1"]
    }));
    assert_eq!(code, 0);
    assert_eq!(v["status"], "dry_run_ok");
    assert!(v["diff"].as_str().unwrap().contains("-one\n+two"));
    assert_eq!(read(d.path(), "a.ts"), "one\n");
}

#[test]
fn unknown_request_field_is_rejected() {
    let (code, _, err) = batchx(
        &["apply"],
        r#"{"root":".","edits":[{"file":"a","ops":[{"old":"a","new":"b","n":2}]}]}"#,
    );
    assert_eq!(code, 1);
    assert!(err.contains("unknown field"), "{err}");
}

#[test]
fn probe_reads_searches_redacts_and_caps() {
    let d = tempfile::tempdir().unwrap();
    let long = "x".repeat(500);
    write(
        d.path(),
        "src/a.tsx",
        &format!("import a;\nbuildQueryParams(1)\n{long}\nend\n"),
    );
    write(d.path(), "src/b.ts", "buildQueryParams(2)\n");
    write(d.path(), ".env", "TOKEN=supersecret\n");
    let req = serde_json::json!({
        "root": root(&d),
        "max_line_chars": 60,
        "ls": ["src"],
        "reads": [{"file": "src/a.tsx", "start": 2, "end": 3}, {"file": ".env"}],
        "searches": [
            {"pattern": "buildQueryParams(", "glob": "*.tsx", "context": 1},
            {"pattern": "supersecret", "hidden": true}
        ]
    });
    let (code, out, _) = batchx(&["probe"], &req.to_string());
    assert_eq!(code, 0);
    assert!(out.contains("== ls src (2 entries)"));
    assert!(out.contains("== read src/a.tsx:2-3 (of 4)\n2:buildQueryParams(1)\n"));
    assert!(out.contains("[redacted secret file, exists, 18 bytes]"));
    assert!(!out.contains("TOKEN=super"), "{out}");
    assert!(out.contains("src/a.tsx:2:buildQueryParams(1)"));
    assert!(!out.contains("src/b.ts:"), "glob must filter: {out}");
    assert!(out.contains("-> 0 matches in 0 files (1 secret files skipped)"));
    assert!(
        out.lines()
            .filter(|l| !l.starts_with("== "))
            .all(|l| l.chars().count() <= 61),
        "{out}"
    );
    assert!(out.contains(&format!("3:{}…", "x".repeat(58))), "{out}");

    let tiny = serde_json::json!({"root": root(&d), "max_total_bytes": 500, "reads": [{"file": "src/a.tsx"}, {"file": "src/a.tsx"}, {"file": "src/a.tsx"}, {"file": "src/a.tsx"}, {"file": "src/a.tsx"}]});
    let (_, out, _) = batchx(&["probe"], &tiny.to_string());
    assert!(out.contains("[truncated: 500 byte budget reached"), "{out}");
}

#[test]
fn diff_safe_redacts_and_refuses_missing_file() {
    let d = tempfile::tempdir().unwrap();
    write(
        d.path(),
        "a.toml",
        "model = \"a\"\napi_key = \"sk-aaaaaaaaaaaaaaaaaaaa\"\n",
    );
    write(
        d.path(),
        "b.toml",
        "model = \"b\"\napi_key = \"sk-bbbbbbbbbbbbbbbbbbbb\"\n",
    );
    let a = d.path().join("a.toml").display().to_string();
    let b = d.path().join("b.toml").display().to_string();
    let (code, out, _) = batchx(&["diff-safe", &a, &b], "");
    assert_eq!(code, 0);
    assert!(out.contains("-model = \"a\"\n+model = \"b\""), "{out}");
    assert!(!out.contains("sk-"), "{out}");

    let missing = d.path().join("nope.toml").display().to_string();
    let (code, out, err) = batchx(&["diff-safe", &a, &missing], "");
    assert_eq!(code, 1);
    assert!(out.is_empty());
    assert!(err.contains("missing file"));
}
