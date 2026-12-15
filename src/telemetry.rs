//! One JSON line per call in `<state>/batchx/calls.jsonl`, and `batchx stats` to read it back.
//!
//! The point is to see what agents actually do with the tool: how often an `apply` lands on the
//! first try, which error kinds cost them a rewrite, how many bytes they re-send after a failure.
//! Only metadata is logged: the tool, who called it, timings, sizes, status and error kinds. No
//! paths, file contents or request text. `BATCHX_TELEMETRY=0` turns it off.

use crate::journal;
use serde_json::{json, Map, Value};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const FILE: &str = "calls.jsonl";
const ROTATE_BYTES: u64 = 4 * 1024 * 1024;

thread_local! {
    static EXTRA: RefCell<Map<String, Value>> = RefCell::new(Map::new());
}

fn enabled() -> bool {
    std::env::var("BATCHX_TELEMETRY").map_or(true, |v| !matches!(v.trim(), "0" | "off" | "false"))
}

/// Attach a field to the call being recorded on this thread (no-op when none is open).
pub fn note(key: &str, value: impl Into<Value>) {
    EXTRA.with(|e| {
        e.borrow_mut().insert(key.to_owned(), value.into());
    });
}

/// Who is calling the CLI: `BATCHX_AGENT`, else a harness marker in the environment.
pub fn cli_agent() -> String {
    if let Ok(name) = std::env::var("BATCHX_AGENT") {
        if !name.trim().is_empty() {
            return format!("cli:{}", name.trim());
        }
    }
    if std::env::var_os("CLAUDECODE").is_some() {
        return "cli:claude-code".into();
    }
    "cli".into()
}

pub struct Call {
    tool: &'static str,
    agent: String,
    bytes_in: usize,
    start: Instant,
}

pub fn start(tool: &'static str, agent: &str, bytes_in: usize) -> Call {
    EXTRA.with(|e| e.borrow_mut().clear());
    Call {
        tool,
        agent: agent.to_owned(),
        bytes_in,
        start: Instant::now(),
    }
}

fn path() -> Option<PathBuf> {
    Some(journal::state_root().ok()?.join(FILE))
}

impl Call {
    /// Record the call. `output` is what the tool returned; `error` replaces it when the call failed
    /// before producing a result.
    pub fn finish(self, output: Option<&str>, error: Option<&str>) {
        if !enabled() {
            return;
        }
        let mut line = Map::new();
        line.insert(
            "ts".into(),
            json!(SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs())),
        );
        line.insert("tool".into(), json!(self.tool));
        line.insert("agent".into(), json!(self.agent));
        line.insert("ms".into(), json!(self.start.elapsed().as_millis() as u64));
        line.insert("in".into(), json!(self.bytes_in));
        line.insert("out".into(), json!(output.map_or(0, str::len)));
        let mut status = "ok".to_owned();
        if let Some(e) = error {
            status = "error".into();
            line.insert(
                "error".into(),
                json!(e.chars().take(120).collect::<String>()),
            );
        } else if let Some(out) = output.filter(|o| self.tool != "probe" && o.starts_with('{')) {
            if let Ok(v) = serde_json::from_str::<Value>(out.lines().next().unwrap_or("")) {
                if let Some(s) = v["status"].as_str() {
                    status = s.to_owned();
                }
                let kinds: Vec<&str> = v["errors"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .chain(v["skipped"].as_array().into_iter().flatten())
                    .filter_map(|e| e["kind"].as_str())
                    .collect();
                if !kinds.is_empty() {
                    line.insert("kinds".into(), json!(kinds));
                }
                for key in ["files_written", "replacements"] {
                    if let Some(n) = v[key].as_u64() {
                        line.insert(key.into(), json!(n));
                    }
                }
            }
        }
        line.insert("status".into(), json!(status));
        EXTRA.with(|e| line.extend(std::mem::take(&mut *e.borrow_mut())));
        let Some(path) = path() else {
            return;
        };
        let _ = write_line(&path, &Value::Object(line));
    }
}

fn write_line(path: &PathBuf, line: &Value) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    if fs::metadata(path).is_ok_and(|m| m.len() > ROTATE_BYTES) {
        let _ = fs::rename(path, path.with_extension("jsonl.1"));
    }
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    // One write per line keeps concurrent MCP calls from interleaving.
    let mut text = line.to_string();
    text.push('\n');
    file.write_all(text.as_bytes())
}

fn load(days: u64) -> Vec<Value> {
    let Some(path) = path() else {
        return Vec::new();
    };
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
        .saturating_sub(days * 86_400);
    [path.with_extension("jsonl.1"), path]
        .iter()
        .filter_map(|p| fs::read_to_string(p).ok())
        .flat_map(|t| t.lines().map(str::to_owned).collect::<Vec<_>>())
        .filter_map(|l| serde_json::from_str::<Value>(&l).ok())
        .filter(|v| v["ts"].as_u64().unwrap_or(0) >= since)
        .collect()
}

fn percentile(sorted: &[u64], p: f64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    sorted[(((sorted.len() - 1) as f64) * p).round() as usize]
}

fn kb(bytes: u64) -> String {
    if bytes >= 1024 {
        format!("{:.1}KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes}B")
    }
}

fn pct(part: usize, whole: usize) -> String {
    (part * 100)
        .checked_div(whole)
        .map_or_else(|| "-".into(), |p| format!("{p}%"))
}

fn is_failure(status: &str) -> bool {
    matches!(
        status,
        "aborted" | "verify_failed" | "error" | "write_failed"
    )
}

/// The report as JSON, for `batchx stats --json` and the tests.
pub fn summarize(calls: &[Value]) -> Value {
    let mut by_agent: BTreeMap<(String, String), Vec<&Value>> = BTreeMap::new();
    for c in calls {
        by_agent
            .entry((
                c["agent"].as_str().unwrap_or("?").to_owned(),
                c["tool"].as_str().unwrap_or("?").to_owned(),
            ))
            .or_default()
            .push(c);
    }
    let rows: Vec<Value> = by_agent
        .iter()
        .map(|((agent, tool), cs)| {
            let mut ms: Vec<u64> = cs.iter().filter_map(|c| c["ms"].as_u64()).collect();
            let mut bytes: Vec<u64> = cs.iter().filter_map(|c| c["in"].as_u64()).collect();
            ms.sort_unstable();
            bytes.sort_unstable();
            let failed = cs
                .iter()
                .filter(|c| is_failure(c["status"].as_str().unwrap_or("")))
                .count();
            json!({"agent": agent, "tool": tool, "calls": cs.len(), "failed": failed,
                "ms_p50": percentile(&ms, 0.5), "ms_p95": percentile(&ms, 0.95),
                "in_p50": percentile(&bytes, 0.5)})
        })
        .collect();

    let applies: Vec<&Value> = calls.iter().filter(|c| c["tool"] == "apply").collect();
    let mut outcomes: BTreeMap<String, usize> = BTreeMap::new();
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let mut wasted = 0u64;
    let mut ok_in = Vec::new();
    let mut fail_in = Vec::new();
    for c in &applies {
        let status = c["status"].as_str().unwrap_or("?");
        *outcomes.entry(status.to_owned()).or_default() += 1;
        for k in c["kinds"].as_array().into_iter().flatten() {
            if let Some(k) = k.as_str() {
                *kinds.entry(k.to_owned()).or_default() += 1;
            }
        }
        let size = c["in"].as_u64().unwrap_or(0);
        if is_failure(status) {
            wasted += size;
            fail_in.push(size);
        } else {
            ok_in.push(size);
        }
        if status == "error" {
            if let Some(e) = c["error"].as_str() {
                let key = e.split(['`', ':']).next().unwrap_or(e).trim();
                *kinds.entry(format!("request: {key}")).or_default() += 1;
            }
        }
    }
    ok_in.sort_unstable();
    fail_in.sort_unstable();
    let mut kinds: Vec<(String, usize)> = kinds.into_iter().collect();
    kinds.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let flag = |key: &str| applies.iter().filter(|c| !c[key].is_null()).count();
    json!({
        "calls": calls.len(),
        "by_agent": rows,
        "apply": {
            "calls": applies.len(),
            "outcomes": outcomes,
            "error_kinds": kinds.iter().take(8).map(|(k, n)| json!({"kind": k, "n": n})).collect::<Vec<_>>(),
            "normalized": flag("normalized"),
            "resumed": flag("resumed"),
            "bytes_resent_after_failure": wasted,
            "in_p50_ok": percentile(&ok_in, 0.5),
            "in_p50_failed": percentile(&fail_in, 0.5),
        }
    })
}

pub fn report(days: u64, json_out: bool, out: &mut dyn Write) -> anyhow::Result<()> {
    let calls = load(days);
    let s = summarize(&calls);
    if json_out {
        writeln!(out, "{s}")?;
        return Ok(());
    }
    if calls.is_empty() {
        writeln!(
            out,
            "No calls logged in the last {days} days (log: {}).",
            path().map_or("?".into(), |p| p.display().to_string())
        )?;
        return Ok(());
    }
    writeln!(out, "batchx calls, last {days} days: {}", calls.len())?;
    writeln!(
        out,
        "{:<22} {:<6} {:>6} {:>7} {:>7} {:>7} {:>9}",
        "agent", "tool", "calls", "failed", "p50 ms", "p95 ms", "in p50"
    )?;
    for r in s["by_agent"].as_array().into_iter().flatten() {
        writeln!(
            out,
            "{:<22} {:<6} {:>6} {:>7} {:>7} {:>7} {:>9}",
            r["agent"].as_str().unwrap_or("?"),
            r["tool"].as_str().unwrap_or("?"),
            r["calls"].to_string(),
            r["failed"].to_string(),
            r["ms_p50"].to_string(),
            r["ms_p95"].to_string(),
            kb(r["in_p50"].as_u64().unwrap_or(0)),
        )?;
    }
    let a = &s["apply"];
    let n = a["calls"].as_u64().unwrap_or(0) as usize;
    if n > 0 {
        let outcomes: Vec<String> = a["outcomes"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| format!("{k} {} ({})", v, pct(v.as_u64().unwrap_or(0) as usize, n)))
            .collect();
        writeln!(out, "\napply outcomes: {}", outcomes.join(", "))?;
        let kinds: Vec<String> = a["error_kinds"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|k| format!("{} {}", k["kind"].as_str().unwrap_or("?"), k["n"]))
            .collect();
        if !kinds.is_empty() {
            writeln!(out, "top error kinds: {}", kinds.join(", "))?;
        }
        writeln!(
            out,
            "sloppy request shapes read leniently: {} · resumed retries: {}",
            a["normalized"], a["resumed"]
        )?;
        writeln!(
            out,
            "payload re-sent after a failed apply: {} (median payload ok {} vs failed {})",
            kb(a["bytes_resent_after_failure"].as_u64().unwrap_or(0)),
            kb(a["in_p50_ok"].as_u64().unwrap_or(0)),
            kb(a["in_p50_failed"].as_u64().unwrap_or(0)),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_counts_outcomes_kinds_and_wasted_bytes() {
        let calls = vec![
            json!({"ts":1,"tool":"apply","agent":"cli","ms":3,"in":1000,"status":"aborted","kinds":["count_mismatch"]}),
            json!({"ts":2,"tool":"apply","agent":"cli","ms":4,"in":200,"status":"applied","resumed":true}),
            json!({"ts":3,"tool":"probe","agent":"cli","ms":1,"in":50,"status":"ok"}),
        ];
        let s = summarize(&calls);
        assert_eq!(s["apply"]["outcomes"]["aborted"], 1);
        assert_eq!(s["apply"]["error_kinds"][0]["kind"], "count_mismatch");
        assert_eq!(s["apply"]["bytes_resent_after_failure"], 1000);
        assert_eq!(s["apply"]["resumed"], 1);
    }
}
