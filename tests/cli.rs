use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn batchx(args: &[&str], stdin: &str) -> (i32, String, String) {
    batchx_with_state(args, stdin, None)
}

fn batchx_with_state(args: &[&str], stdin: &str, state: Option<&Path>) -> (i32, String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_batchx"));
    if let Some(state) = state {
        cmd.env("XDG_STATE_HOME", state);
    }
    let mut child = cmd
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
fn range_lines_is_optional_for_a_unique_to_and_a_short_span_only() {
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
    // 252 lines without a count: an overrun here costs most, so it has to be confirmed.
    let (code, v) = apply(op(None));
    assert_eq!(code, 2);
    assert_eq!(v["errors"][0]["kind"], "range_needs_lines");
    assert_eq!(v["errors"][0]["actual"], 252);
    assert!(
        v["errors"][0]["hint"]
            .as_str()
            .unwrap()
            .contains("lines: 252"),
        "{v}"
    );
    assert_eq!(read(d.path(), "b.ts"), big);

    let (code, v) = apply(op(Some(252)));
    assert_eq!(code, 0, "{v}");
    assert_eq!(read(d.path(), "b.ts"), "gone();\n");

    // A short block with a unique `to` needs no count.
    write(d.path(), "s.ts", &block_file());
    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [{"file": "s.ts", "ops": [
            {"from": "function old() {", "to": "tail();", "new": "function old() {}\ntail();"}
        ]}]
    }));
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        read(d.path(), "s.ts"),
        "head();\nfunction old() {}\ntail();\n"
    );
}

/// `}` closes the inner block (line 5) and the function (line 7).
const NESTED: &str = "head();\nfunction f() {\n  if (a) {\n    x();\n  }\n  y();\n}\ntail();\n";

#[test]
fn range_without_lines_refuses_a_to_that_occurs_more_than_once() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "n.ts", NESTED);
    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [{"file": "n.ts", "ops": [{"from": "function f() {", "to": "}", "new": "x"}]}]
    }));
    assert_eq!(code, 2, "{v}");
    let e = &v["errors"][0];
    assert_eq!(e["kind"], "range_to_ambiguous");
    assert_eq!(e["actual"], 2);
    assert_eq!(e["matches_at"], serde_json::json!([5, 7]));
    let hint = e["hint"].as_str().unwrap();
    assert!(
        hint.contains("line 5 (4 lines)") && hint.contains("line 7 (6 lines)"),
        "{v}"
    );
    assert_eq!(read(d.path(), "n.ts"), NESTED);
}

#[test]
fn range_lines_picks_the_to_that_spans_that_many_lines() {
    let d = tempfile::tempdir().unwrap();
    let run = |lines: u64| {
        apply(serde_json::json!({
            "root": root(&d),
            "edits": [{"file": "n.ts", "ops": [
                {"from": "function f() {", "to": "}", "new": "function g() {}", "lines": lines}
            ]}]
        }))
    };
    // The whole function: the first `}` would have ended the range early and left `y(); }` behind.
    write(d.path(), "n.ts", NESTED);
    let (code, v) = run(6);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        read(d.path(), "n.ts"),
        "head();\nfunction g() {}\ntail();\n"
    );

    // The inner block is still reachable by naming its own length.
    write(d.path(), "n.ts", NESTED);
    let (code, v) = run(4);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        read(d.path(), "n.ts"),
        "head();\nfunction g() {}\n  y();\n}\ntail();\n"
    );

    // A count that fits no `to` is refused and the candidates are listed.
    write(d.path(), "n.ts", NESTED);
    let (code, v) = run(5);
    assert_eq!(code, 2, "{v}");
    let e = &v["errors"][0];
    assert_eq!(e["kind"], "range_lines_mismatch");
    assert_eq!(e["expected"], 5);
    assert_eq!(e["matches_at"], serde_json::json!([5, 7]));
    assert!(
        e["hint"].as_str().unwrap().contains("line 7 (6 lines)"),
        "{v}"
    );
    assert_eq!(read(d.path(), "n.ts"), NESTED);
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
    assert!(out.contains("== read src/a.tsx:2-3 (of 4) if_match="));
    assert!(out.contains("\n2:buildQueryParams(1)\n"));
    assert!(out.contains("[redacted secret file, exists, 18 bytes]\n"));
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

#[test]
fn revert_restores_every_file_deletes_created_ones_and_reports_it() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.ts", "one\n");
    write(d.path(), "b.ts", "two\n");
    let (code, v) = apply(serde_json::json!({
        "root": root(&d), "on_verify_fail": "revert",
        "edits": [
            {"file": "a.ts", "ops": [{"old": "one", "new": "ONE"}]},
            {"file": "b.ts", "ops": [{"old": "two", "new": "TWO"}]},
            {"file": "sub/dir/new.ts", "create": "x\n"}
        ],
        "verify": ["test -f sub/dir/new.ts && exit 9"]
    }));
    assert_eq!(code, 3, "{v}");
    assert_eq!(v["status"], "verify_failed");
    assert_eq!(v["reverted"], 3);
    assert_eq!(v["files_written"], 0);
    assert!(v.get("not_reverted").is_none(), "{v}");
    assert_eq!(read(d.path(), "a.ts"), "one\n");
    assert_eq!(read(d.path(), "b.ts"), "two\n");
    assert!(
        !d.path().join("sub").exists(),
        "created directories are removed too"
    );
}

#[test]
fn keep_is_the_default_and_leaves_the_edit_for_a_fix_forward() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.ts", "one\n");
    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [{"file": "a.ts", "ops": [{"old": "one", "new": "ONE"}]}],
        "verify": ["exit 1"]
    }));
    assert_eq!(code, 3, "{v}");
    assert_eq!(v["files_written"], 1);
    assert!(v.get("reverted").is_none());
    assert_eq!(read(d.path(), "a.ts"), "ONE\n");
}

#[test]
fn revert_does_not_throw_away_a_file_the_verify_command_rewrote() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.ts", "one\n");
    write(d.path(), "b.ts", "two\n");
    let (code, v) = apply(serde_json::json!({
        "root": root(&d), "on_verify_fail": "revert",
        "edits": [
            {"file": "a.ts", "ops": [{"old": "one", "new": "ONE"}]},
            {"file": "b.ts", "ops": [{"old": "two", "new": "TWO"}]}
        ],
        "verify": ["echo formatted > a.ts; exit 1"]
    }));
    assert_eq!(code, 3, "{v}");
    assert_eq!(v["reverted"], 1);
    assert_eq!(v["not_reverted"], serde_json::json!(["a.ts"]));
    assert_eq!(v["files_written"], 1);
    assert_eq!(read(d.path(), "a.ts"), "formatted\n");
    assert_eq!(read(d.path(), "b.ts"), "two\n");
}

#[test]
fn create_makes_a_new_file_with_parents_and_counts_it() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.ts", "one\n");
    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [
            {"file": "a.ts", "ops": [{"old": "one", "new": "two"}]},
            {"file": "src/deep/new.ts", "create": "export const x = 1;\n"}
        ],
        "verify": ["cat {touched}"]
    }));
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["created"], 1);
    assert_eq!(v["files_written"], 2);
    assert_eq!(read(d.path(), "src/deep/new.ts"), "export const x = 1;\n");
    assert_eq!(v["verify"][0]["tail"], "two\nexport const x = 1;");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(d.path().join("src/deep/new.ts"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o644);
    }
}

#[test]
fn create_refuses_existing_files_escapes_secrets_and_mixed_entries() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.ts", "one\n");
    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [
            {"file": "a.ts", "create": "x"},
            {"file": "../outside.ts", "create": "x"},
            {"file": "sub/.env", "create": "TOKEN=x"},
            {"file": "n.ts", "create": "x", "ops": [{"old": "a", "new": "b"}]},
            {"file": "bin.ts", "create": "a\u{0}b"},
            {"file": "dup.ts", "create": "x"},
            {"file": "dup.ts", "create": "y"},
            {"file": "a.ts/child.ts", "create": "x"}
        ]
    }));
    assert_eq!(code, 2, "{v}");
    let kinds: Vec<&str> = v["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "already_exists",
            "outside_root",
            "blocked_secret_file",
            "create_with_ops",
            "binary_content",
            "duplicate_file",
            "parent_not_a_directory"
        ],
        "{v}"
    );
    assert!(!d.path().join("sub").exists() && !d.path().join("dup.ts").exists());
}

#[test]
fn dry_run_marks_created_files_and_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let (code, v) = apply(serde_json::json!({
        "root": root(&d), "dry_run": true,
        "edits": [{"file": "x/y.ts", "create": "hi\n"}]
    }));
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["files"][0]["created"], true);
    assert!(v["diff"].as_str().unwrap().contains("+hi"));
    assert!(!d.path().join("x").exists());
}

const PKG: &str = "{\n  \"name\": \"app\",\n  \"scripts\": {\n    \"build\": \"tsc\",\n    \"old\": \"x\"\n  },\n  \"files\": [\"dist\"]\n}\n";

#[test]
fn json_ops_touch_only_the_edited_member_and_mix_with_text_ops() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "package.json", PKG);
    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [{"file": "package.json", "ops": [
            {"set": "/scripts/lint", "value": "eslint ."},
            {"delete": "/scripts/old"},
            {"set": "/files/-", "value": "lib"},
            {"set": "/engines", "value": {"node": ">=20"}},
            {"old": "\"app\"", "new": "\"app2\""}
        ]}],
        "verify": ["grep -c lint package.json"]
    }));
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["replacements"], 5);
    assert_eq!(
        read(d.path(), "package.json"),
        "{\n  \"name\": \"app2\",\n  \"scripts\": {\n    \"build\": \"tsc\",\n    \"lint\": \"eslint .\"\n  },\n  \"files\": [\"dist\", \"lib\"],\n  \"engines\": {\n    \"node\": \">=20\"\n  }\n}\n"
    );
}

#[test]
fn json_op_errors_are_per_op_and_write_nothing() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "package.json", PKG);
    write(d.path(), "broken.json", "{\n  \"a\": 1,\n}\n");
    write(d.path(), "ok.ts", "one\n");
    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [
            {"file": "ok.ts", "ops": [{"old": "one", "new": "two"}]},
            {"file": "package.json", "ops": [
                {"delete": "/nope"},
                {"set": "/name", "value": "app"},
                {"set": "scripts", "value": 1},
                {"set": "/name", "value": 1, "old": "x"},
                {"value": 1}
            ]},
            {"file": "broken.json", "ops": [{"set": "/a", "value": 2}]}
        ]
    }));
    assert_eq!(code, 2, "{v}");
    let kinds: Vec<(&str, i64)> = v["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["kind"].as_str().unwrap(), e["op"].as_i64().unwrap_or(-1)))
        .collect();
    assert_eq!(
        kinds,
        [
            ("json_path_missing", 0),
            ("empty_or_noop", 1),
            ("json_bad_pointer", 2),
            ("bad_op", 3),
            ("bad_op", 4),
            ("json_parse_error", 0)
        ],
        "{v}"
    );
    assert_eq!(read(d.path(), "ok.ts"), "one\n");
    assert_eq!(read(d.path(), "package.json"), PKG);
}

#[test]
fn json_null_is_a_value_and_crlf_files_keep_their_line_endings() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.json", "{\r\n  \"a\": 1\r\n}\r\n");
    let (code, v) = apply(serde_json::json!({
        "root": root(&d),
        "edits": [{"file": "a.json", "ops": [{"set": "/b", "value": null}]}]
    }));
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        read(d.path(), "a.json"),
        "{\r\n  \"a\": 1,\r\n  \"b\": null\r\n}\r\n"
    );
}

fn serde_fields(sub: &str, req: &str) -> std::collections::BTreeSet<String> {
    let (_, out, err) = batchx(&[sub], req);
    let msg = format!("{out}{err}");
    msg.split("expected one of ")
        .nth(1)
        .unwrap_or_else(|| panic!("no field list in: {msg}"))
        .split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_string)
        .collect()
}

fn props(v: &Value) -> std::collections::BTreeSet<String> {
    v["properties"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect()
}

fn schema(which: &str) -> Value {
    let (code, out, err) = batchx(&["schema", which], "");
    assert_eq!(code, 0, "{err}");
    serde_json::from_str(&out).unwrap_or_else(|e| panic!("schema {which} is not JSON: {e}"))
}

#[test]
fn overlapping_literals_abort_the_entire_transaction() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a", "before");
    write(d.path(), "b", "start aaa 終終終 end");
    for op in [
        json!({"old":"aa", "new":"X"}),
        json!({"old":"aa", "new":"X", "count":2}),
        json!({"from":"aa", "to":"end", "new":"X"}),
        json!({"from":"start", "to":"終終", "lines":1, "new":"X"}),
    ] {
        let (code, v) = apply(json!({"root":root(&d), "edits":[
            {"file":"a", "ops":[{"old":"before", "new":"after"}]},
            {"file":"b", "ops":[op]}
        ]}));
        assert_eq!(code, 2, "{v}");
        assert_eq!(v["errors"][0]["kind"], "overlapping_matches");
        assert_eq!(read(d.path(), "a"), "before");
        assert_eq!(read(d.path(), "b"), "start aaa 終終終 end");
    }
}

#[test]
fn snapshot_rejects_drift_outside_the_read_window_before_any_write() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a", "port=80\r\nflag=0\r\n");
    write(d.path(), "b", "before");
    let probe = json!({"root":root(&d), "reads":[{"file":"a", "start":1, "end":1}]});
    let (code, out, err) = batchx(&["probe"], &probe.to_string());
    assert_eq!(code, 0, "{err}");
    let token = out
        .lines()
        .next()
        .unwrap()
        .split("if_match=")
        .nth(1)
        .unwrap();
    assert_eq!(token, "f895f81f5e0df21c");
    assert!(out.contains("\n1:port=80\n"), "{out}");
    assert!(!out.contains("flag="), "{out}");
    let mut req = json!({"root":root(&d), "edits":[
        {"file":"b", "ops":[{"old":"before", "new":"after"}]},
        {"file":"a", "if_match":token, "ops":[{"old":"port=80", "new":"port=443"}]}
    ]});
    write(d.path(), "a", "port=80\r\nflag=1\r\n");
    let (code, v) = apply(req.clone());
    assert_eq!(code, 2, "{v}");
    assert_eq!(v["errors"][0]["kind"], "stale_file");
    assert_eq!(v["files_written"], 0);
    assert_eq!(read(d.path(), "b"), "before");
    assert_eq!(read(d.path(), "a"), "port=80\r\nflag=1\r\n");
    write(d.path(), "a", "port=80\r\nflag=0\r\n");
    req["edits"][1]["ops"][0]["old"] = "PORT=80".into();
    let (code, v) = apply(req.clone());
    assert_eq!(code, 2, "{v}");
    assert_eq!(v["errors"][0]["kind"], "count_mismatch");
    req["edits"][1]["ops"][0]["old"] = "port=80".into();
    let (code, v) = apply(req);
    assert_eq!(code, 0, "{v}");
    assert_eq!(read(d.path(), "a"), "port=443\r\nflag=0\r\n");
    assert_eq!(read(d.path(), "b"), "after");
}

#[test]
fn invalid_or_conflicting_snapshot_tags_abort_before_writes() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a", "one");
    for (files, kind) in [
        (
            json!([{"file":"a", "if_match":"AAAA", "ops":[{"old":"one", "new":"two"}]}]),
            "invalid_if_match",
        ),
        (
            json!([{"file":"gone", "if_match":"0000000000000000", "ops":[{"old":"one", "new":"two"}]}]),
            "stale_file",
        ),
        (
            json!([{"file":"new", "if_match":"0000000000000000", "create":"two"}]),
            "create_with_if_match",
        ),
        (
            json!([
                {"file":"a", "if_match":"0000000000000000", "ops":[{"old":"one", "new":"two"}]},
                {"file":"./a", "if_match":"1111111111111111", "ops":[{"old":"two", "new":"three"}]}
            ]),
            "conflicting_if_match",
        ),
    ] {
        let (code, v) = apply(json!({"root":root(&d), "edits": files}));
        assert_eq!(code, 2, "{v}");
        assert_eq!(v["errors"][0]["kind"], kind);
        assert_eq!(v["files_written"], 0);
        assert_eq!(read(d.path(), "a"), "one");
        assert!(!d.path().join("new").exists());
    }
}

#[cfg(unix)]
#[test]
fn hardlinked_targets_are_refused_even_when_only_one_alias_is_named() {
    use std::os::unix::fs::MetadataExt;
    let d = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    write(d.path(), "ordinary", "old\n");
    write(d.path(), "original", "before\n");
    fs::hard_link(d.path().join("original"), other.path().join("alias")).unwrap();
    let (code, v) = apply(serde_json::json!({"root":root(&d), "edits":[
        {"file":"ordinary", "ops":[{"old":"old", "new":"new"}]},
        {"file":"original", "ops":[{"old":"before", "new":"after"}]}
    ]}));
    assert_eq!(code, 2, "{v}");
    assert_eq!(v["errors"][0]["kind"], "hardlinked_file");
    assert_eq!(v["files_written"], 0);
    assert_eq!(read(d.path(), "ordinary"), "old\n");
    assert_eq!(read(d.path(), "original"), "before\n");
    assert_eq!(read(other.path(), "alias"), "before\n");
    assert_eq!(
        fs::metadata(d.path().join("original")).unwrap().ino(),
        fs::metadata(other.path().join("alias")).unwrap().ino()
    );
}

#[cfg(unix)]
#[test]
fn verify_locks_published_files_but_allows_an_independent_apply() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "existing", "before\n");
    write(d.path(), "independent", "before\n");
    let overlap = json!({"root":root(&d), "edits":[
        {"file":"existing", "ops":[{"old":"staged", "new":"overwritten"}]},
        {"file":"created", "ops":[{"old":"staged", "new":"overwritten"}]}
    ]});
    let independent = json!({"root":root(&d), "edits":[
        {"file":"independent", "ops":[{"old":"before", "new":"survives"}]}
    ]});
    write(d.path(), "overlap.json", &overlap.to_string());
    write(d.path(), "independent.json", &independent.to_string());
    let bin = format!("'{}'", env!("CARGO_BIN_EXE_batchx").replace('\'', "'\\''"));
    let verify = format!(
        "{bin} apply < overlap.json > overlap.out; rc=$?; test \"$rc\" = 2 || exit 11; \
         {bin} apply < independent.json > independent.out || exit 12; exit 7"
    );
    let (code, v) = apply(json!({"root":root(&d), "edits":[
        {"file":"existing", "ops":[{"old":"before", "new":"staged"}]},
        {"file":"created", "create":"staged\n"}
    ], "verify":[verify], "on_verify_fail":"revert"}));
    assert_eq!(code, 3, "{v}");
    assert_eq!(v["verify"][0]["exit"], 7, "{v}");
    assert_eq!(v["reverted"], 2);
    let overlap: Value = serde_json::from_str(&read(d.path(), "overlap.out")).unwrap();
    assert_eq!(overlap["files_written"], 0);
    let errors = overlap["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 2, "{overlap}");
    assert!(errors.iter().all(|e| e["kind"] == "file_busy"), "{overlap}");
    assert_eq!(read(d.path(), "existing"), "before\n");
    assert!(!d.path().join("created").exists());
    assert_eq!(read(d.path(), "independent"), "survives\n");
}

#[test]
fn mixed_forms_run_in_fixed_order_and_abort_together() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a", "one\n");
    write(d.path(), "b", "before\n");
    let mut req = json!({"root":root(&d),
        "replace":[[".",[["a","two!","three"],["b","missing","after"]]]],
        "each":[{"after":"!", "at":[["a","two"]]}],
        "edits":[
            {"file":"a", "ops":[{"old":"one", "new":"two"}]},
            {"file":"new/sub.txt", "create":"new\n"}
        ]
    });
    let (code, v) = apply(req.clone());
    assert_eq!(code, 2, "{v}");
    assert_eq!(v["errors"][0]["file"], "b");
    assert_eq!(v["errors"][0]["kind"], "count_mismatch");
    assert_eq!(read(d.path(), "a"), "one\n");
    assert_eq!(read(d.path(), "b"), "before\n");
    assert!(!d.path().join("new").exists());
    req["replace"][0][1][1][1] = "before".into();
    let (code, v) = apply(req);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["files_written"], 3);
    assert_eq!(v["replacements"], 4);
    assert_eq!(read(d.path(), "a"), "three\n");
    assert_eq!(read(d.path(), "b"), "after\n");
    assert_eq!(read(d.path(), "new/sub.txt"), "new\n");
}

#[test]
fn grouped_replace_runs_in_order_preserving_bytes_and_supports_revert() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "src/a", "one\r\n二，\r\n");
    write(d.path(), "b", "two");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(d.path().join("src/a"), fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut req = json!({"root":root(&d),"replace":[
        ["src",[["a","one\n","first\n"]]],
        [".",[["b","two","900"]]],
        ["src",[["a","first","新"]]]
    ],"dry_run":true});
    let (code, v) = apply(req.clone());
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["files_written"], 0);
    assert_eq!(read(d.path(), "src/a"), "one\r\n二，\r\n");
    req["dry_run"] = false.into();
    req["verify"] = json!(["exit 7"]);
    req["on_verify_fail"] = "revert".into();
    let (code, v) = apply(req.clone());
    assert_eq!(code, 3, "{v}");
    assert_eq!(v["reverted"], 2);
    assert_eq!(read(d.path(), "src/a"), "one\r\n二，\r\n");
    assert_eq!(read(d.path(), "b"), "two");
    req["verify"] = json!([]);
    let (code, v) = apply(req);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["files_written"], 2);
    assert_eq!(read(d.path(), "src/a"), "新\r\n二，\r\n");
    assert_eq!(read(d.path(), "b"), "900");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(d.path().join("src/a"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o755
        );
    }
}

#[test]
fn grouped_replace_rejects_invalid_paths_and_malformed_requests() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a", "one");
    let valid = json!([[".", [["a", "one", "two"]]]]);
    for mut req in [
        json!({"replace":null}),
        json!({"replace":[]}),
        json!({"replace":valid,"each":null}),
        json!({"replace":valid,"edits":[]}),
        json!({"replace":valid,"each":[]}),
        json!({"replace":[[".",[]]]}),
        json!({"replace":[[".",[["a","one"]]]]}),
        json!({"replace":[[".",[["a","one","two",1]]]]}),
        json!({"replace":[[".",[["a","one",null]]]]}),
        json!({"replace":[[".",[["a","one","two"],["../a","two","bad"]]]]}),
        json!({"replace":[["/",[["a","one","two"]]]]}),
        json!({"replace":[["src/..",[["a","one","two"]]]]}),
        json!({"replace":[[".",[["C:\\a","one","two"]]]]}),
    ] {
        req["root"] = root(&d).into();
        let (code, _, err) = batchx(&["apply"], &req.to_string());
        assert_eq!(code, 1, "{req}: {err}");
        assert_eq!(read(d.path(), "a"), "one");
    }
}

#[test]
fn grouped_replace_aborts_on_bad_targets_before_writing() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a", "one");
    write(d.path(), "b", "aaa three three");
    write(d.path(), ".env", "fixture");
    for (file, old, kind) in [
        ("a", "one", "duplicate_target"),
        ("b", "missing", "count_mismatch"),
        ("b", "three", "count_mismatch"),
        ("b", "aa", "overlapping_matches"),
        (".env", "fixture", "blocked_secret_file"),
        ("new", "one", "file_not_found"),
    ] {
        let (code, v) = apply(json!({"root":root(&d),"replace":[
            [".",[["a","one","one!"]]], [".",[[file,old,"X"]]]
        ]}));
        assert_eq!(code, 2, "{v}");
        assert_eq!(v["errors"][0]["kind"], kind);
        assert_eq!(v["files_written"], 0);
        assert_eq!(read(d.path(), "a"), "one");
        assert_eq!(read(d.path(), "b"), "aaa three three");
        assert!(!d.path().join("new").exists());
    }
}

#[cfg(unix)]
#[test]
fn grouped_replace_checks_canonical_paths() {
    use serde_json::json;
    use std::os::unix::fs::symlink;
    let d = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    write(d.path(), "a", "one");
    write(outside.path(), "b", "one");
    symlink("a", d.path().join("alias")).unwrap();
    symlink(outside.path().join("b"), d.path().join("out")).unwrap();
    for (file, kind) in [("alias", "duplicate_target"), ("out", "outside_root")] {
        let (code, v) = apply(json!({"root":root(&d),"replace":[
            [".",[["a","one","one!"],[file,"one","X"]]]
        ]}));
        assert_eq!(code, 2, "{v}");
        assert_eq!(v["errors"][0]["kind"], kind);
        assert_eq!(read(d.path(), "a"), "one");
        assert_eq!(read(outside.path(), "b"), "one");
    }
}

#[test]
fn each_shares_one_action_across_distinct_anchors() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a", "one\r\ntwo\r\n");
    write(d.path(), "b", "three\n");
    let (code, v) = apply(serde_json::json!({"root":root(&d), "each":[
        {"after":"\nextra", "at":[["a","one"],["b","three"]]},
        {"new":"second", "at":[["a","two"]]}
    ]}));
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["replacements"], 3);
    assert_eq!(v["files_written"], 2);
    assert_eq!(read(d.path(), "a"), "one\r\nextra\r\nsecond\r\n");
    assert_eq!(read(d.path(), "b"), "three\nextra\n");
}

#[test]
fn each_refuses_the_whole_batch_on_a_bad_target() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a", "one\r\ntwo\r\n");
    write(d.path(), "b", "three three\n");
    write(d.path(), ".env", "private\n");
    for (file, old, kind) in [
        ("b", "missing", "count_mismatch"),
        ("b", "three", "count_mismatch"),
        ("./a", "one\r\ntwo", "duplicate_target"),
        (".env", "private", "blocked_secret_file"),
    ] {
        let (code, v) = apply(serde_json::json!({"root":root(&d), "each":[
            {"after":"!", "at":[["a","one\ntwo"]]},
            {"before":"?", "at":[[file,old]]}
        ]}));
        assert_eq!(code, 2, "{v}");
        assert_eq!(v["errors"][0]["kind"], kind, "{v}");
        assert_eq!(read(d.path(), "a"), "one\r\ntwo\r\n");
        assert_eq!(read(d.path(), "b"), "three three\n");
        assert_eq!(read(d.path(), ".env"), "private\n");
    }
}

#[test]
fn each_dry_run_and_revert_keep_original_bytes() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a", "one\n");
    write(d.path(), "b", "two\r\n");
    let mut req = serde_json::json!({"root":root(&d), "dry_run":true,
        "each":[{"before":"extra\n", "at":[["a","one"],["b","two"]]}]});
    let (code, v) = apply(req.clone());
    assert_eq!(code, 0, "{v}");
    assert!(v["diff"].as_str().unwrap().contains("+extra"));
    assert_eq!(read(d.path(), "a"), "one\n");
    assert_eq!(read(d.path(), "b"), "two\r\n");
    req["dry_run"] = false.into();
    req["on_verify_fail"] = "revert".into();
    req["verify"] = serde_json::json!(["exit 7"]);
    let (code, v) = apply(req);
    assert_eq!(code, 3, "{v}");
    assert_eq!(v["reverted"], 2);
    assert_eq!(v["files_written"], 0);
    assert_eq!(read(d.path(), "a"), "one\n");
    assert_eq!(read(d.path(), "b"), "two\r\n");
}

#[test]
fn each_rejects_malformed_requests() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a", "one");
    let valid = json!([{"new":"two", "at":[["a","one"]]}]);
    for mut req in [
        json!({"each":valid, "edits":[]}),
        json!({"each":[{"below":"x", "after":"y", "at":[["a","one"]]}]}),
        json!({"each":[{"below":"x\ny", "at":[["a","one"]]}]}),
        json!({"each":valid, "edits":null}),
        json!({"each":[]}),
        json!({"each":[{"after":"!", "at":[]}]}),
        json!({"each":[{"after":"!", "at":[["a"]]}]}),
        json!({"each":[{"new":"two", "at":[["a","one"]], "count":1}]}),
        json!({"each":[{"new":"two", "after":null, "at":[["a","one"]]}]}),
    ] {
        req["root"] = root(&d).into();
        let (code, _, err) = batchx(&["apply"], &req.to_string());
        assert_eq!(code, 1, "{req}: {err}");
        assert_eq!(read(d.path(), "a"), "one");
    }
}

#[test]
fn each_below_requires_a_whole_line_and_inherits_its_indent() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a", "\tfirst\r\nend\r\n");
    write(d.path(), "b", "  second");
    for bad in ["second", "  sec", "second missing"] {
        let (code, v) = apply(serde_json::json!({"root":root(&d), "each":[
            {"below":"note", "at":[["a","\tfirst"],["b",bad]]}
        ]}));
        assert_eq!(code, 2, "{v}");
        assert_eq!(read(d.path(), "a"), "\tfirst\r\nend\r\n");
        assert_eq!(read(d.path(), "b"), "  second");
    }
    let (code, v) = apply(serde_json::json!({"root":root(&d), "each":[
        {"below":"note", "at":[["a","\tfirst"],["b","  second"]]}
    ]}));
    assert_eq!(code, 0, "{v}");
    assert_eq!(read(d.path(), "a"), "\tfirst\r\n\tnote\r\nend\r\n");
    assert_eq!(read(d.path(), "b"), "  second\n  note");
}

#[cfg(unix)]
#[test]
fn large_batch_preserves_modes_and_restores_original_bytes_on_verify_failure() {
    use std::os::unix::fs::PermissionsExt;

    let d = tempfile::tempdir().unwrap();
    let mut targets = Vec::new();
    for i in 0..40 {
        let file = format!("file-{i}");
        let anchor = format!("original {i}");
        write(d.path(), &file, &format!("{anchor}\r\n"));
        let mode = if i % 2 == 0 { 0o755 } else { 0o640 };
        fs::set_permissions(d.path().join(&file), fs::Permissions::from_mode(mode)).unwrap();
        targets.push([file, anchor]);
    }
    let (code, response) = apply(serde_json::json!({
        "root": root(&d), "each": [{"after":"!", "at":targets}],
        "on_verify_fail":"revert", "verify":["test -x file-0 && exit 7"]
    }));
    assert_eq!(code, 3, "{response}");
    assert_eq!(response["verify"][0]["exit"], 7);
    assert_eq!(response["reverted"], 40);
    assert_eq!(response["files_written"], 0);
    for (i, [file, anchor]) in targets.iter().enumerate() {
        assert_eq!(read(d.path(), file), format!("{anchor}\r\n"));
        let expected = if i % 2 == 0 { 0o755 } else { 0o640 };
        assert_eq!(
            fs::metadata(d.path().join(file))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            expected
        );
    }
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), targets.len());
}

#[test]
fn apply_schema_lists_exactly_the_fields_the_parser_accepts() {
    let s = schema("apply");
    assert_eq!(
        props(&s["$defs"]["shared"]),
        serde_fields("apply", r#"{"root":".","each":[{"at":[],"zzz":1}]}"#)
    );
    assert_eq!(
        props(&s),
        serde_fields("apply", r#"{"root":".","edits":[],"zzz":1}"#)
    );
    assert_eq!(
        props(&s["$defs"]["edit"]),
        serde_fields("apply", r#"{"root":".","edits":[{"file":"a","zzz":1}]}"#)
    );
    assert_eq!(
        props(&s["$defs"]["op"]),
        serde_fields(
            "apply",
            r#"{"root":".","edits":[{"file":"a","ops":[{"zzz":1}]}]}"#
        )
    );
}

#[test]
fn probe_schema_lists_exactly_the_fields_the_parser_accepts() {
    let s = schema("probe");
    assert_eq!(props(&s), serde_fields("probe", r#"{"root":".","zzz":1}"#));
    assert_eq!(
        props(&s["properties"]["reads"]["items"]),
        serde_fields("probe", r#"{"root":".","reads":[{"file":"a","zzz":1}]}"#)
    );
    assert_eq!(
        props(&s["properties"]["searches"]["items"]),
        serde_fields(
            "probe",
            r#"{"root":".","searches":[{"pattern":"a","zzz":1}]}"#
        )
    );
}

#[test]
fn every_example_request_is_accepted_by_its_own_parser() {
    let d = tempfile::tempdir().unwrap();
    write(
        d.path(),
        "src/a.ts",
        "const ready = Boolean(open && record);\nimport { a } from './a';\nexport function useX(\n",
    );
    let (code, out, _) = batchx(&["example", "apply"], "");
    assert_eq!(code, 0);
    let mut req: Value = serde_json::from_str(&out).unwrap();
    req["root"] = root(&d).into();
    req["dry_run"] = true.into();
    // only the file-level shape is under test: the example's anchors need not exist here
    let (code, out, err) = batchx(&["apply"], &req.to_string());
    assert!(
        !format!("{out}{err}").contains("unknown field"),
        "{out}{err}"
    );
    assert!(code == 0 || code == 2, "{out}{err}");
}

#[test]
fn hashline_and_file_listing_round_trip() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "src/a.rs", "same\r\nsame\r\nline\r\nend");
    write(d.path(), "src/b.txt", "ignored");
    write(d.path(), "src/credentials.rs", "must not be listed");
    let (code, out, err) = batchx(
        &["probe", "--format", "json"],
        &json!({"root":root(&d),
        "hashlines":true, "reads":[{"file":"src/a.rs"}], "files":[{"path":"src","glob":"*.rs"}]})
        .to_string(),
    );
    assert_eq!(code, 0, "{err}");
    let json: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(json["truncated"], false);
    let output = json["output"].as_str().unwrap();
    assert!(
        output.starts_with("== files src -> 1 files\nsrc/a.rs\n"),
        "{output}"
    );
    assert!(!output.contains("credentials.rs"), "{output}");
    let lines: Vec<_> = output.lines().collect();
    let snap = lines[2].split_once("if_match=").unwrap().1;
    let tag = |i: usize| lines[i + 2].split_once('|').unwrap().0;
    let mut req = json!({"root":root(&d),"edits":[{"file":"src/a.rs","if_match":snap,"ops":[
        {"from_hash":tag(3),"to_hash":tag(4),"new":"three\nfour"},
        {"at_hash":tag(2),"new":"second"}
    ]}]});
    let good = req.clone();
    req["edits"][0]["ops"][1]["at_hash"] = "2:bad".into();
    let (code, v) = apply(req);
    assert_eq!(code, 2, "{v}");
    assert_eq!(v["errors"][0]["kind"], "hashline_mismatch");
    assert_eq!(read(d.path(), "src/a.rs"), "same\r\nsame\r\nline\r\nend");
    let (code, v) = apply(good);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        read(d.path(), "src/a.rs"),
        "same\r\nsecond\r\nthree\r\nfour"
    );
}

#[test]
fn bounded_regex_is_literal_on_output_and_aborts_when_over_bound() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a", "a1 a2\r\n");
    let mut req = json!({"root":root(&d),"edits":[{"file":"a","ops":[{"regex":true,"old":"a[0-9]","new":"$1","max_matches":1}]}]});
    let (code, v) = apply(req.clone());
    assert_eq!(code, 2, "{v}");
    assert_eq!(v["errors"][0]["kind"], "count_mismatch");
    assert_eq!(read(d.path(), "a"), "a1 a2\r\n");
    req["edits"][0]["ops"][0]["max_matches"] = 2.into();
    let (code, v) = apply(req);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["replacements"], 2);
    assert_eq!(read(d.path(), "a"), "$1 $1\r\n");
}

fn tag_for(d: &tempfile::TempDir, p: &str) -> String {
    let (code, out, err) = batchx(
        &["probe"],
        &serde_json::json!({"root":root(d),"reads":[{"file":p}]}).to_string(),
    );
    assert_eq!(code, 0, "{err}");
    out.lines()
        .next()
        .unwrap()
        .split_once("if_match=")
        .unwrap()
        .1
        .to_string()
}

#[test]
fn lifecycle_and_undo_restore_exact_bytes_and_refuse_drift() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let call = |args: &[&str], req: &str| batchx_with_state(args, req, Some(state.path()));
    write(d.path(), "old", "export old\r\n");
    write(d.path(), "extra", "remove me\n");
    write(d.path(), "import", "from old\n");
    let req = json!({"root":root(&d),"journal":true,"edits":[
        {"file":"old","if_match":tag_for(&d,"old"),"rename":"new/name","ops":[{"old":"export old","new":"export name"}]},
        {"file":"extra","if_match":tag_for(&d,"extra"),"delete":true},
        {"file":"import","ops":[{"old":"from old","new":"from new/name"}]}
    ]});
    let (code, out, err) = call(&["apply"], &req.to_string());
    assert_eq!(code, 0, "{out} {err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    let id = v["tx_id"].as_str().unwrap();
    assert!(!d.path().join("old").exists() && !d.path().join("extra").exists());
    assert_eq!(read(d.path(), "new/name"), "export name\r\n");
    write(d.path(), "extra", "external edit");
    let (code, out, err) = call(&["undo", id], "");
    assert_eq!(code, 2, "{out} {err}");
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap()["not_reverted"],
        json!(["extra"])
    );
    assert_eq!(read(d.path(), "import"), "from new/name\n");
    assert_eq!(read(d.path(), "extra"), "external edit");
    fs::remove_file(d.path().join("extra")).unwrap();
    let (code, out, err) = call(&["undo", id], "");
    assert_eq!(code, 0, "{out} {err}");
    assert_eq!(read(d.path(), "old"), "export old\r\n");
    assert_eq!(read(d.path(), "extra"), "remove me\n");
    assert_eq!(read(d.path(), "import"), "from old\n");
    assert!(!d.path().join("new").exists());
    assert_eq!(call(&["undo", id], "").0, 1);
}

#[test]
fn verify_failure_reverts_rename_and_delete() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "old", "contents");
    write(d.path(), "del", "keep me");
    let req = json!({"root":root(&d),"edits":[
        {"file":"old","if_match":tag_for(&d,"old"),"rename":"sub/next"},
        {"file":"del","if_match":tag_for(&d,"del"),"delete":true}
    ],"verify":["test -f sub/next && test ! -e old && test ! -e del && exit 17"],"on_verify_fail":"revert"});
    let (code, v) = apply(req);
    assert_eq!(code, 3, "{v}");
    assert_eq!(v["verify"][0]["exit"], 17, "{v}");
    assert_eq!(v["reverted"], 3);
    assert_eq!(read(d.path(), "old"), "contents");
    assert_eq!(read(d.path(), "del"), "keep me");
    assert!(!d.path().join("sub").exists());
}

#[test]
fn structured_edits_preserve_neighbouring_comments_and_format() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "tsconfig.json", "{\r\n  // compiler notes\r\n  \"compilerOptions\": {\r\n    \"strict\": false, // keep this\r\n  },\r\n}\r\n");
    write(
        d.path(),
        "Cargo.toml",
        "# header\n[package]\nname   = 'demo' # keep\nversion = '1.0.0'\n\n[other]\nanswer = 42\n",
    );
    write(d.path(), ".github/workflows/ci.yml", "# pipeline\non: push\njobs:\n  test:\n    # runtime\n    runs-on: ubuntu-22.04 # runner\n    steps: [check, lint]\n    obsolete: true\n");
    let (code, v) = apply(json!({"root":root(&d),"edits":[
        {"file":"tsconfig.json","ops":[{"set":"/compilerOptions/strict","value":true}]},
        {"file":"Cargo.toml","ops":[{"set":"/package/version","value":"1.1.0"},{"set":"/other/more/enabled","value":true}]},
        {"file":".github/workflows/ci.yml","ops":[
            {"set":"/jobs/test/runs-on","value":"ubuntu-latest"},
            {"set":"/jobs/test/steps/-","value":"build"},
            {"delete":"/jobs/test/obsolete"}
        ]}
    ]}));
    assert_eq!(code, 0, "{v}");
    assert_eq!(read(d.path(), "tsconfig.json"), "{\r\n  // compiler notes\r\n  \"compilerOptions\": {\r\n    \"strict\": true, // keep this\r\n  },\r\n}\r\n");
    let toml = read(d.path(), "Cargo.toml");
    assert!(
        toml.starts_with("# header\n[package]\nname   = 'demo' # keep\nversion = \"1.1.0\"\n"),
        "{toml}"
    );
    assert!(toml.contains("[other.more]\nenabled = true"), "{toml}");
    assert_eq!(read(d.path(), ".github/workflows/ci.yml"), "# pipeline\non: push\njobs:\n  test:\n    # runtime\n    runs-on: ubuntu-latest # runner\n    steps: [check, lint, build]\n");
}

#[test]
fn mcp_stdout_contains_only_protocol_and_edits_real_files() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a", "before\n");
    write(d.path(), "b", "before\n");
    let packet = |id: u32, method: &str, params: Value| json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
    let call = |id, name, args| packet(id, "tools/call", json!({"name":name,"arguments":args}));
    let frames = [
        packet(1, "initialize", json!({"protocolVersion":"2025-11-25"})),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        packet(2, "tools/list", json!({})),
        call(3, "probe", json!({"reads":[{"file":"a"}]})),
        call(
            4,
            "apply",
            json!({"edits":[{"file":"a","ops":[{"old":"before","new":"after"}]}]}),
        ),
        call(5, "diff_safe", json!({"a":"a","b":"b"})),
        call(
            6,
            "apply",
            json!({"edits":[{"file":"a","ops":[{"old":"after","new":"bad"}]}],"verify":["exit 1"]}),
        ),
        call(7, "probe", json!({"root":"/"})),
    ];
    let raw = frames.iter().map(|v| format!("{v}\n")).collect::<String>();
    let (code, out, err) = batchx(&["mcp", "--root", &root(&d)], &raw);
    assert_eq!(code, 0, "{err}");
    let v: Vec<Value> = out
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(v.len(), 7);
    assert_eq!(v[0]["result"]["protocolVersion"], "2025-11-25");
    let tools = v[1]["result"]["tools"].as_array().unwrap();
    let names: Vec<_> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["probe", "apply", "diff_safe", "undo", "tx_list"]);
    // Strict `--root`: no tool offers a per-call root.
    assert!(tools
        .iter()
        .all(|t| t["inputSchema"]["properties"].get("root").is_none()));
    assert!(v[2]["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("1:before"));
    assert_eq!(v[3]["result"]["structuredContent"]["files_written"], 1);
    assert!(v[4]["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("-after"));
    assert_eq!(v[5]["result"]["isError"], true);
    assert_eq!(v[6]["result"]["isError"], true);
    assert_eq!(read(d.path(), "a"), "after\n");
}

#[test]
fn jsonc_appends_after_inline_comment_and_refuses_invalid_trailing_comma() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    for (comma, result_comma) in [("", ""), (",", ",")] {
        let before = format!("{{\n  \"old\": 1{comma} // belongs to old\n}}\n");
        write(d.path(), "a.jsonc", &before);
        let (code, v) = apply(json!({"root":root(&d), "edits":[{"file":"a.jsonc","ops":[
            {"set":"/new","value":2}
        ]}]}));
        assert_eq!(code, 0, "{v}");
        assert_eq!(
            read(d.path(), "a.jsonc"),
            format!("{{\n  \"old\": 1, // belongs to old\n  \"new\": 2{result_comma}\n}}\n")
        );
    }
    let bad = "{\"a\":1,,}";
    write(d.path(), "a.jsonc", bad);
    let (code, v) = apply(
        json!({"root":root(&d), "edits":[{"file":"a.jsonc","ops":[{"set":"/a","value":2}]}]}),
    );
    assert_eq!(code, 2, "{v}");
    assert_eq!(v["errors"][0]["kind"], "json_parse_error");
    assert_eq!(read(d.path(), "a.jsonc"), bad);
}

#[test]
fn lifecycle_never_clobbers_existing_destination_or_accepts_stale_source() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "old", "before");
    write(d.path(), "existing", "untouched");
    let tag = tag_for(&d, "old");
    let rename =
        |dest| json!({"root":root(&d), "edits":[{"file":"old","if_match":tag,"rename":dest}]});
    for (dest, kind) in [
        ("existing", "already_exists"),
        (".env", "blocked_secret_file"),
        ("../outside", "outside_root"),
    ] {
        let (code, v) = apply(rename(dest));
        assert_eq!(code, 2, "{v}");
        assert_eq!(v["errors"][0]["kind"], kind, "{v}");
    }
    write(d.path(), "old", "concurrent edit");
    let (code, v) = apply(rename("new"));
    assert_eq!(code, 2, "{v}");
    assert_eq!(v["errors"][0]["kind"], "stale_file");
    assert_eq!(read(d.path(), "old"), "concurrent edit");
    assert_eq!(read(d.path(), "existing"), "untouched");
    assert!(!d.path().join("new").exists());
}

fn hashlines(d: &tempfile::TempDir, file: &str) -> (String, Vec<String>) {
    let probe = serde_json::json!({"root": root(d), "hashlines": true, "reads": [{"file": file}]});
    let (code, out, err) = batchx(&["probe"], &probe.to_string());
    assert_eq!(code, 0, "{err}");
    let snap = out
        .lines()
        .next()
        .unwrap()
        .split_once("if_match=")
        .unwrap()
        .1;
    let tags = out
        .lines()
        .filter_map(|l| l.split_once('|'))
        .map(|(tag, _)| tag.to_string())
        .collect();
    (snap.to_string(), tags)
}

#[test]
fn hashline_ops_resolve_on_the_snapshot_in_any_order_with_inserts() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.txt", "one\ntwo\nthree\nfour\nfive\n");
    let (snap, t) = hashlines(&d, "a.txt");
    // Top-down, with a literal op listed first: hashline ops still address the probed lines.
    let (code, v) = apply(
        json!({"root": root(&d), "edits": [{"file": "a.txt", "if_match": snap, "ops": [
            {"old": "three", "new": "3"},
            {"at_hash": t[0], "new": "ONE"},
            {"at_hash": t[1], "insert_after": "two-and-half\n"},
            {"at_hash": t[3], "insert_before": "before-four"},
            {"from_hash": t[3], "to_hash": t[4], "new": "FOURFIVE"}
        ]}]}),
    );
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["replacements"], 5);
    assert_eq!(
        read(d.path(), "a.txt"),
        "ONE\ntwo\ntwo-and-half\n3\nbefore-four\nFOURFIVE\n"
    );
}

#[test]
fn hashline_overlap_aborts_and_a_mismatch_points_at_the_moved_line() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    let body = "one\ntwo\nthree\nfour\nfive\n";
    write(d.path(), "a.txt", body);
    let (snap, t) = hashlines(&d, "a.txt");
    let run = |ops: Value| {
        apply(json!({"root": root(&d), "edits": [{"file": "a.txt", "if_match": snap, "ops": ops}]}))
    };
    let (code, v) = run(json!([
        {"from_hash": t[1], "to_hash": t[2], "new": "x"},
        {"at_hash": t[2], "new": "y"}
    ]));
    assert_eq!(
        (code, v["errors"][0]["kind"].as_str()),
        (2, Some("hashline_overlap")),
        "{v}"
    );
    assert_eq!(v["errors"][0]["op"], 1);
    let (code, v) = run(json!([
        {"from_hash": t[1], "to_hash": t[3], "new": "x"},
        {"at_hash": t[2], "insert_after": "y"}
    ]));
    assert_eq!(
        (code, v["errors"][0]["kind"].as_str()),
        (2, Some("hashline_overlap")),
        "{v}"
    );
    // Right content hash, wrong line number.
    let moved = format!("2:{}", t[3].split_once(':').unwrap().1);
    let (code, v) = run(json!([{"at_hash": moved, "new": "x"}]));
    assert_eq!(
        (code, v["errors"][0]["kind"].as_str()),
        (2, Some("hashline_mismatch")),
        "{v}"
    );
    assert_eq!(v["errors"][0]["matches_at"], json!([4]));
    let hint = v["errors"][0]["hint"].as_str().unwrap();
    assert!(
        hint.contains("line 2 is `two`") && hint.contains(&format!("use `{}`", t[3])),
        "{hint}"
    );
    // No snapshot, no hashline ops.
    let (code, v) = apply(
        json!({"root": root(&d), "edits": [{"file": "a.txt", "ops": [{"at_hash": t[0], "new": "x"}]}]}),
    );
    assert_eq!(
        (code, v["errors"][0]["kind"].as_str()),
        (2, Some("hashline_requires_snapshot")),
        "{v}"
    );
    assert_eq!(read(d.path(), "a.txt"), body);
}

#[test]
fn hashline_insert_after_the_last_unterminated_line_keeps_crlf_and_no_final_newline() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.txt", "a\r\nb");
    let (snap, t) = hashlines(&d, "a.txt");
    let (code, v) = apply(
        json!({"root": root(&d), "edits": [{"file": "a.txt", "if_match": snap, "ops": [
            {"at_hash": t[1], "insert_after": "c\nd"},
            {"at_hash": t[0], "insert_before": "top"}
        ]}]}),
    );
    assert_eq!(code, 0, "{v}");
    assert_eq!(read(d.path(), "a.txt"), "top\r\na\r\nb\r\nc\r\nd");
}

#[test]
fn undo_last_list_dry_run_and_root_scope() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let call = |args: &[&str], req: &str| batchx_with_state(args, req, Some(state.path()));
    let json_out =
        |out: &str| serde_json::from_str::<Value>(out).unwrap_or_else(|_| panic!("{out}"));
    write(d.path(), "a", "one\n");
    write(d.path(), "b", "one\n");
    let mut ids = Vec::new();
    for file in ["a", "b"] {
        let req = json!({"root": root(&d), "journal": true, "edits": [{"file": file, "ops": [{"old": "one", "new": "two"}]}]});
        let (code, out, err) = call(&["apply"], &req.to_string());
        assert_eq!(code, 0, "{out}{err}");
        ids.push(json_out(&out)["tx_id"].as_str().unwrap().to_owned());
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    let (code, out, err) = call(&["undo", "--list"], "");
    assert_eq!(code, 0, "{err}");
    let listed = json_out(&out);
    let txs = listed["transactions"].as_array().unwrap();
    assert_eq!(txs.len(), 2, "{out}");
    assert_eq!(
        (txs[0]["tx_id"].as_str(), txs[1]["tx_id"].as_str()),
        (Some(&*ids[1]), Some(&*ids[0]))
    );
    assert_eq!(txs[0]["files"], json!(["b"]));
    let (_, out, _) = call(&["undo", "--list", "--root", &root(&other)], "");
    assert_eq!(json_out(&out)["transactions"], json!([]));

    let (code, out, _) = call(&["undo", "--last", "--root", &root(&other)], "");
    assert_eq!(code, 1, "{out}");
    let (code, out, err) = call(&["undo", "--last", "--dry-run"], "");
    assert_eq!(code, 0, "{out}{err}");
    let v = json_out(&out);
    assert_eq!(
        (v["status"].as_str(), v["tx_id"].as_str()),
        (Some("undo_dry_run_ok"), Some(&*ids[1])),
        "{out}"
    );
    assert_eq!(v["files"], json!(["b"]));
    assert_eq!(read(d.path(), "b"), "two\n");

    for (file, id) in [("b", &ids[1]), ("a", &ids[0])] {
        let (code, out, err) = call(&["undo", "--last", "--root", &root(&d)], "");
        assert_eq!(code, 0, "{out}{err}");
        assert_eq!(json_out(&out)["tx_id"].as_str(), Some(id.as_str()));
        assert_eq!(read(d.path(), file), "one\n");
    }
    assert_eq!(call(&["undo", "--last"], "").0, 1);
    // Exactly one target is required.
    assert_eq!(call(&["undo"], "").0, 2);
    assert_eq!(call(&["undo", "--last", "--list"], "").0, 2);
    assert_eq!(call(&["undo", &ids[0], "--last"], "").0, 2);
}

#[cfg(unix)]
fn mcp_session(
    args: &[&str],
    frames: &[Value],
    cwd: Option<&Path>,
    env: &[(&str, &Path)],
) -> Vec<Value> {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_batchx"));
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = cwd {
        cmd.current_dir(cwd);
    }
    for (key, value) in env {
        cmd.env(key, value);
    }
    let mut child = cmd.spawn().unwrap();
    let raw: String = frames.iter().map(|v| format!("{v}\n")).collect();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(raw.as_bytes())
        .unwrap();
    let o = child.wait_with_output().unwrap();
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8(o.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn mcp_frame(id: u32, method: &str, params: Value) -> Value {
    serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

fn mcp_call(id: u32, name: &str, args: Value) -> Value {
    mcp_frame(
        id,
        "tools/call",
        serde_json::json!({"name": name, "arguments": args}),
    )
}

fn mcp_init(id: u32, roots: bool) -> Value {
    let capabilities = if roots {
        serde_json::json!({"roots": {}})
    } else {
        serde_json::json!({})
    };
    mcp_frame(
        id,
        "initialize",
        serde_json::json!({"protocolVersion": "2025-11-25", "capabilities": capabilities}),
    )
}

#[cfg(unix)]
fn mcp_initialized() -> Value {
    serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
}

#[cfg(unix)]
fn mcp_roots_reply(n: u32, dirs: &[&str]) -> Value {
    let roots: Vec<_> = dirs
        .iter()
        .map(|d| serde_json::json!({"uri": format!("file://{d}")}))
        .collect();
    serde_json::json!({"jsonrpc": "2.0", "id": format!("batchx-roots-{n}"), "result": {"roots": roots}})
}

fn mcp_text(reply: &Value) -> &str {
    reply["result"]["content"][0]["text"].as_str().unwrap()
}

#[test]
fn mcp_undo_and_tx_list_are_scoped_to_the_root() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    write(d.path(), "a", "before\n");
    write(other.path(), "x", "before\n");
    let req = json!({"root": root(&other), "journal": true, "edits": [{"file": "x", "ops": [{"old": "before", "new": "after"}]}]});
    let (code, out, err) = batchx_with_state(&["apply"], &req.to_string(), Some(state.path()));
    assert_eq!(code, 0, "{out}{err}");
    let foreign = serde_json::from_str::<Value>(&out).unwrap()["tx_id"]
        .as_str()
        .unwrap()
        .to_owned();

    let edit = json!({"journal": true, "edits": [{"file": "a", "ops": [{"old": "before", "new": "after"}]}]});
    let frames = [
        mcp_init(1, false),
        mcp_call(2, "apply", edit),
        mcp_call(3, "tx_list", json!({})),
        mcp_call(4, "undo", json!({"tx_id": foreign})),
        mcp_call(5, "undo", json!({"dry_run": true})),
        mcp_call(6, "undo", json!({})),
        mcp_call(7, "tx_list", json!({})),
        mcp_call(8, "undo", json!({})),
        mcp_call(9, "undo", json!({"root": "/"})),
    ];
    let raw: String = frames.iter().map(|v| format!("{v}\n")).collect();
    let (code, out, err) =
        batchx_with_state(&["mcp", "--root", &root(&d)], &raw, Some(state.path()));
    assert_eq!(code, 0, "{err}");
    let v: Vec<Value> = out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let id = v[1]["result"]["structuredContent"]["tx_id"]
        .as_str()
        .unwrap();
    // The list holds this root's transaction only, not the one made under another root.
    let listed = &v[2]["result"]["structuredContent"]["transactions"];
    assert_eq!(
        (
            listed.as_array().unwrap().len(),
            listed[0]["tx_id"].as_str()
        ),
        (1, Some(id)),
        "{listed}"
    );
    assert_eq!(v[3]["result"]["isError"], true);
    assert!(
        mcp_text(&v[3]).contains("different workspace root"),
        "{}",
        mcp_text(&v[3])
    );
    assert_eq!(
        v[4]["result"]["structuredContent"]["status"],
        "undo_dry_run_ok"
    );
    assert_eq!(v[5]["result"]["structuredContent"]["status"], "undone");
    assert_eq!(
        v[6]["result"]["structuredContent"]["transactions"],
        json!([])
    );
    assert_eq!(v[7]["result"]["isError"], true);
    assert_eq!(v[8]["result"]["isError"], true);
    assert_eq!(read(d.path(), "a"), "before\n");
    assert_eq!(read(other.path(), "x"), "after\n");
}

#[cfg(unix)]
#[test]
fn mcp_uses_client_roots_defers_early_calls_and_refuses_other_directories() {
    use serde_json::json;
    let d1 = tempfile::tempdir().unwrap();
    let d2 = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    write(d1.path(), "a", "alpha\n");
    write(d1.path(), "sub/s", "sub\n");
    write(d2.path(), "b", "beta\n");
    let (r1, r2, out_dir) = (root(&d1), root(&d2), root(&outside));
    let frames = [
        mcp_init(1, true),
        mcp_initialized(),
        // Sent before the client answers roots/list: held until it does.
        mcp_call(2, "probe", json!({"reads": [{"file": "a"}]})),
        mcp_call(3, "probe", json!({"root": r1, "reads": [{"file": "a"}]})),
        mcp_roots_reply(1, &[&r1, &r2]),
        mcp_call(4, "probe", json!({"root": r2, "reads": [{"file": "b"}]})),
        mcp_call(
            5,
            "probe",
            json!({"root": format!("{r1}/sub"), "reads": [{"file": "s"}]}),
        ),
        mcp_call(
            6,
            "probe",
            json!({"root": out_dir, "reads": [{"file": "a"}]}),
        ),
        mcp_call(
            7,
            "probe",
            json!({"root": "relative", "reads": [{"file": "a"}]}),
        ),
        mcp_call(8, "tx_list", json!({})),
    ];
    let v = mcp_session(&["mcp"], &frames, None, &[]);
    assert_eq!(v.len(), 9, "{v:?}");
    assert_eq!(v[1]["method"], "roots/list");
    assert_eq!(v[1]["id"], "batchx-roots-1");
    assert_eq!(
        (v[2]["id"].as_u64(), v[2]["result"]["isError"].as_bool()),
        (Some(2), Some(true))
    );
    assert!(
        mcp_text(&v[2]).contains("several workspace roots"),
        "{}",
        mcp_text(&v[2])
    );
    assert!(mcp_text(&v[3]).contains("1:alpha"), "{}", mcp_text(&v[3]));
    assert!(mcp_text(&v[4]).contains("1:beta"), "{}", mcp_text(&v[4]));
    assert!(mcp_text(&v[5]).contains("1:sub"), "{}", mcp_text(&v[5]));
    assert!(
        mcp_text(&v[6]).contains("outside the workspace roots"),
        "{}",
        mcp_text(&v[6])
    );
    assert!(mcp_text(&v[7]).contains("absolute"), "{}", mcp_text(&v[7]));
    assert_eq!(v[8]["result"]["isError"], false);
    // A client that shares roots sees an optional per-call root in every tool.
    let listed = mcp_session(
        &["mcp"],
        &[mcp_init(1, false), mcp_frame(2, "tools/list", json!({}))],
        Some(d1.path()),
        &[],
    );
    for tool in listed[1]["result"]["tools"].as_array().unwrap() {
        assert!(
            tool["inputSchema"]["properties"]["root"].is_object(),
            "{tool}"
        );
        let required = tool["inputSchema"]["required"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert!(!required.iter().any(|r| r == "root"), "{tool}");
    }
}

#[cfg(unix)]
#[test]
fn mcp_follows_roots_list_changed_and_falls_back_to_the_working_directory() {
    use serde_json::json;
    let d1 = tempfile::tempdir().unwrap();
    let d2 = tempfile::tempdir().unwrap();
    write(d1.path(), "a", "alpha\n");
    write(d2.path(), "b", "beta\n");
    let (r1, r2) = (root(&d1), root(&d2));
    let frames = [
        mcp_init(1, true),
        mcp_initialized(),
        mcp_roots_reply(1, &[&r1]),
        mcp_call(2, "probe", json!({"reads": [{"file": "a"}]})),
        json!({"jsonrpc": "2.0", "method": "notifications/roots/list_changed"}),
        mcp_roots_reply(2, &[&r2]),
        mcp_call(3, "probe", json!({"reads": [{"file": "b"}]})),
    ];
    let v = mcp_session(&["mcp"], &frames, None, &[]);
    assert_eq!(v.len(), 5, "{v:?}");
    assert_eq!(
        (v[1]["method"].as_str(), v[1]["id"].as_str()),
        (Some("roots/list"), Some("batchx-roots-1"))
    );
    assert!(mcp_text(&v[2]).contains("1:alpha"), "{}", mcp_text(&v[2]));
    assert_eq!(v[3]["id"], "batchx-roots-2");
    assert!(mcp_text(&v[4]).contains("1:beta"), "{}", mcp_text(&v[4]));

    // No roots capability: the server's own working directory is the workspace, and nothing else.
    let frames = [
        mcp_init(1, false),
        mcp_initialized(),
        mcp_call(2, "probe", json!({"reads": [{"file": "a"}]})),
        mcp_call(3, "probe", json!({"root": "/", "reads": [{"file": "a"}]})),
    ];
    let v = mcp_session(&["mcp"], &frames, Some(d1.path()), &[]);
    assert_eq!(v.len(), 3, "{v:?}");
    assert!(mcp_text(&v[1]).contains("1:alpha"), "{}", mcp_text(&v[1]));
    assert_eq!(v[2]["result"]["isError"], true);

    // A home directory is too broad to adopt; so is a client whose roots/list fails.
    let frames = [
        mcp_init(1, true),
        mcp_initialized(),
        json!({"jsonrpc": "2.0", "id": "batchx-roots-1", "error": {"code": -32601, "message": "no"}}),
        mcp_call(2, "probe", json!({"reads": [{"file": "a"}]})),
    ];
    let v = mcp_session(&["mcp"], &frames, Some(d1.path()), &[("HOME", d1.path())]);
    assert_eq!(v.len(), 3, "{v:?}");
    assert_eq!(v[2]["result"]["isError"], true);
    assert!(
        mcp_text(&v[2]).contains("no workspace root"),
        "{}",
        mcp_text(&v[2])
    );
}
