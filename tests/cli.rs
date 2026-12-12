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
fn success_output_is_one_compact_line_without_per_file_listing() {
    let d = tempfile::tempdir().unwrap();
    for i in 0..30 {
        write(d.path(), &format!("f{i}.ts"), "const a = 1;\n");
    }
    let edits: Vec<Value> = (0..30)
        .map(|i| serde_json::json!({"file": format!("f{i}.ts"), "ops": [{"old": "const a = 1;", "new": "const a = 2;"}]}))
        .collect();
    let req = serde_json::json!({"root": root(&d), "edits": edits, "verify": ["true", "echo hi"]});
    let (code, out, _) = batchx(&["apply"], &req.to_string());
    assert_eq!(code, 0, "{out}");
    assert_eq!(out.trim_end().lines().count(), 1, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["files_written"], 30);
    assert_eq!(v["replacements"], 30);
    assert!(
        v.get("files").is_none(),
        "no per-file listing on success: {out}"
    );
    assert!(
        v["verify"][0].get("cmd").is_none(),
        "successful verify is not echoed: {out}"
    );
    assert_eq!(v["verify"][1]["tail"], "hi");
    assert!(
        out.len() < 300,
        "success summary must stay small, got {} bytes",
        out.len()
    );
}

#[test]
fn dry_run_lists_files_and_flags_crlf() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "w.txt", "alpha\r\nbeta\r\n");
    let (code, v) = apply(serde_json::json!({
        "root": root(&d), "dry_run": true,
        "edits": [{"file": "w.txt", "ops": [{"old": "alpha", "new": "ALPHA"}]}]
    }));
    assert_eq!(code, 0);
    assert_eq!(v["files"][0]["file"], "w.txt");
    assert_eq!(v["files"][0]["crlf"], true);
    assert_eq!(read(d.path(), "w.txt"), "alpha\r\nbeta\r\n");
}

#[test]
fn durable_flag_is_accepted_and_writes() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.ts", "one\n");
    let (code, v) = apply(serde_json::json!({
        "root": root(&d), "durable": true,
        "edits": [{"file": "a.ts", "ops": [{"old": "one", "new": "two"}]}]
    }));
    assert_eq!(code, 0, "{v}");
    assert_eq!(read(d.path(), "a.ts"), "two\n");
}

#[test]
fn after_and_before_insert_without_rewriting_the_anchor() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.ts", "import a from 'a';\nconst x = f();\n");
    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [{"file": "a.ts", "ops": [
            {"old": "import a from 'a';", "after": "\nimport b from 'b';"},
            {"old": "const x = f();", "before": "// run first\n"}
        ]}]
    }));
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["replacements"], 2);
    assert_eq!(
        read(d.path(), "a.ts"),
        "import a from 'a';\nimport b from 'b';\n// run first\nconst x = f();\n"
    );
}

#[test]
fn insert_ops_keep_crlf() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "w.txt", "alpha\r\nbeta\r\n");
    let (code, _) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [{"file": "w.txt", "ops": [{"old": "alpha", "after": "\nmid"}]}]
    }));
    assert_eq!(code, 0);
    assert_eq!(read(d.path(), "w.txt"), "alpha\r\nmid\r\nbeta\r\n");
}

#[test]
fn op_needs_exactly_one_action() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.ts", "one\n");
    for op in [
        serde_json::json!({"old": "one"}),
        serde_json::json!({"old": "one", "new": "two", "after": "x"}),
    ] {
        let (code, v) =
            apply(serde_json::json!({"root": root(&d), "edits": [{"file": "a.ts", "ops": [op]}]}));
        assert_eq!(code, 2);
        assert_eq!(v["errors"][0]["kind"], "bad_op");
    }
    assert_eq!(read(d.path(), "a.ts"), "one\n");
}

#[test]
fn padding_only_anchor_gets_no_guess_instead_of_a_wrong_one() {
    let d = tempfile::tempdir().unwrap();
    write(
        d.path(),
        "t.md",
        "# Title\n| `--a`        | first option here |\n| `--b`        | second option here |\n",
    );
    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [{"file": "t.md", "ops": [{"old": "                    s", "new": "x"}]}]
    }));
    assert_eq!(code, 2);
    let e = &v["errors"][0];
    assert!(
        e.get("nearest").is_none(),
        "must not guess from padding: {v}"
    );
    assert!(
        e["hint"].as_str().unwrap().contains("nothing close enough"),
        "{v}"
    );
}

#[test]
fn hint_ignores_whitespace_padding_differences() {
    let d = tempfile::tempdir().unwrap();
    write(
        d.path(),
        "t.md",
        "intro\n| `--clearScreen`          | Allow/disable clear screen when logging |\nend\n",
    );
    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [{"file": "t.md", "ops": [{"old": "| `--clearScreen`    | Allow/disable clear screen when loging |", "new": "x"}]}]
    }));
    assert_eq!(code, 2);
    let n = &v["errors"][0]["nearest"];
    assert_eq!(n["line"], 2, "{v}");
    assert!(
        n["text"]
            .as_str()
            .unwrap()
            .contains("--clearScreen`          |"),
        "text must be the real line: {v}"
    );
}

#[test]
fn identical_lines_are_listed_and_neighbour_context_breaks_the_tie() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.ts", "alpha();\nexpect(isReadable(file)).toBe(true)\nbeta();\ngamma();\nexpect(isReadable(file)).toBe(true)\n");
    // typo in line 2 of the anchor; the real neighbour `gamma();` selects line 5 over line 2
    let (_, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [{"file": "a.ts", "ops": [{"old": "gamma();\nexpect(isReadabl(file)).toBe(true)", "new": "x"}]}]
    }));
    let n = &v["errors"][0]["nearest"];
    assert_eq!(n["line"], 5, "{v}");
    assert!(
        n.get("also_at").is_none(),
        "context made it unambiguous: {v}"
    );

    // with no distinguishing neighbour both lines are reported
    let (_, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [{"file": "a.ts", "ops": [{"old": "expect(isReadabl(file)).toBe(true)", "new": "x"}]}]
    }));
    let n = &v["errors"][0]["nearest"];
    assert_eq!(n["line"], 2, "{v}");
    assert_eq!(n["also_at"], serde_json::json!([5]), "{v}");
}

fn block_file() -> String {
    let mut s = String::from("head();\n");
    s.push_str("function old() {\n");
    for i in 0..10 {
        s.push_str(&format!("  step{i}();\n"));
    }
    s.push_str("}\n");
    s.push_str("tail();\n");
    s
}

#[test]
fn range_replaces_a_block_named_by_its_first_and_last_line() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.ts", &block_file());
    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [{"file": "a.ts", "ops": [
            {"from": "function old() {", "to": "\n}\n", "new": "function old() {\n  return 1;\n}\n", "lines": 12}
        ]}]
    }));
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["replacements"], 1);
    assert_eq!(
        read(d.path(), "a.ts"),
        "head();\nfunction old() {\n  return 1;\n}\ntail();\n"
    );
}

#[test]
fn range_lines_mismatch_aborts_and_says_where_the_span_runs() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.ts", &block_file());
    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [{"file": "a.ts", "ops": [
            {"from": "function old() {", "to": "step4();", "new": "x", "lines": 13}
        ]}]
    }));
    assert_eq!(code, 2, "{v}");
    let e = &v["errors"][0];
    assert_eq!(e["kind"], "range_lines_mismatch");
    assert_eq!(e["expected"], 13);
    assert_eq!(e["actual"], 6);
    assert!(e["hint"].as_str().unwrap().contains("line 2"), "{v}");
    assert_eq!(read(d.path(), "a.ts"), block_file());
}

#[test]
fn range_requires_lines_even_for_a_long_block() {
    let d = tempfile::tempdir().unwrap();
    let mut big = String::from("start();\n");
    for i in 0..250 {
        big.push_str(&format!("  line{i}();\n"));
    }
    big.push_str("end();\n");
    write(d.path(), "b.ts", &big);
    let op = |lines: Option<u64>| {
        let mut o = serde_json::json!({"from": "start();", "to": "end();", "new": "gone();"});
        if let Some(n) = lines {
            o["lines"] = n.into();
        }
        serde_json::json!({"root": root(&d), "edits": [{"file": "b.ts", "ops": [o]}]})
    };
    let (code, v) = apply(op(None));
    assert_eq!(code, 2);
    assert_eq!(v["errors"][0]["kind"], "bad_op");
    assert_eq!(read(d.path(), "b.ts"), big);

    let (code, v) = apply(op(Some(252)));
    assert_eq!(code, 0, "{v}");
    assert_eq!(read(d.path(), "b.ts"), "gone();\n");
}

#[test]
fn range_from_must_be_unique_and_to_must_come_after_it() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "c.ts", "x();\nend();\nx();\nmid();\n");
    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [{"file": "c.ts", "ops": [{"from": "x();", "to": "mid();", "new": "y", "lines": 3}]}]
    }));
    assert_eq!(code, 2);
    assert_eq!(v["errors"][0]["kind"], "count_mismatch");
    assert_eq!(v["errors"][0]["matches_at"], serde_json::json!([1, 3]));

    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [{"file": "c.ts", "ops": [{"from": "mid();", "to": "end();", "new": "y", "lines": 1}]}]
    }));
    assert_eq!(code, 2);
    assert_eq!(v["errors"][0]["kind"], "range_to_not_found");
    assert_eq!(read(d.path(), "c.ts"), "x();\nend();\nx();\nmid();\n");
}

#[test]
fn range_keeps_crlf_and_rejects_mixed_forms() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "w.txt", "a\r\nb\r\nc\r\nd\r\n");
    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [{"file": "w.txt", "ops": [{"from": "b", "to": "c", "new": "B\nC", "lines": 2}]}]
    }));
    assert_eq!(code, 0, "{v}");
    assert_eq!(read(d.path(), "w.txt"), "a\r\nB\r\nC\r\nd\r\n");

    for op in [
        serde_json::json!({"from": "a", "to": "d", "new": "x"}),
        serde_json::json!({"from": "a", "to": "d", "old": "a", "new": "x", "lines": 4}),
        serde_json::json!({"from": "a", "new": "x"}),
        serde_json::json!({"old": "a", "new": "x", "lines": 1}),
        serde_json::json!({"from": "a", "to": "d", "new": "x", "count": 2}),
    ] {
        let (code, v) =
            apply(serde_json::json!({"root": root(&d), "edits": [{"file": "w.txt", "ops": [op]}]}));
        assert_eq!(code, 2, "{v}");
        assert_eq!(v["errors"][0]["kind"], "bad_op", "{v}");
    }
}

#[test]
fn range_is_atomic_with_other_files() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "ok.ts", "one\n");
    write(d.path(), "a.ts", &block_file());
    let (code, _) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [
            {"file": "ok.ts", "ops": [{"old": "one", "new": "two"}]},
            {"file": "a.ts", "ops": [{"from": "function old() {", "to": "nope();", "new": "x", "lines": 5}]}
        ]
    }));
    assert_eq!(code, 2);
    assert_eq!(read(d.path(), "ok.ts"), "one\n");
}

#[test]
fn verify_output_on_fail_hides_success_output_but_keeps_failure_output() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.ts", "one\n");
    let (code, v) = apply(serde_json::json!({
        "root": root(&d), "verify_output": "on_fail",
        "edits": [{"file": "a.ts", "ops": [{"old": "one", "new": "two"}]}],
        "verify": ["echo noisy-success"]
    }));
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["verify"][0], serde_json::json!({"exit": 0}));

    let (code, v) = apply(serde_json::json!({
        "root": root(&d), "verify_output": "on_fail",
        "edits": [{"file": "a.ts", "ops": [{"old": "two", "new": "three"}]}],
        "verify": ["echo boom; exit 4"]
    }));
    assert_eq!(code, 3);
    assert_eq!(v["verify"][0]["exit"], 4);
    assert_eq!(v["verify"][0]["tail"], "boom");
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
