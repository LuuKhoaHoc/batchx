//! A synchronous, newline-delimited stdio transport. Tools share the CLI engines.
use crate::{apply, diff_safe, probe, schema};
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DiffArgs {
    a: PathBuf,
    b: PathBuf,
    context: Option<usize>,
    max_bytes: Option<usize>,
}

struct Server {
    root: PathBuf,
    allow_verify: bool,
    initialized: bool,
    listed: Value,
}

impl Server {
    fn new(root: &Path, allow_verify: bool) -> Result<Self> {
        let root = root.canonicalize().context("MCP root does not exist")?;
        anyhow::ensure!(root.is_dir(), "MCP root must be a directory");
        let tools = [
            (
                "probe",
                "Read files, list globs and search the configured workspace",
                schema::PROBE,
                true,
            ),
            (
                "apply",
                "Apply a guarded edit transaction to the configured workspace",
                schema::APPLY,
                false,
            ),
            (
                "diff_safe",
                "Diff two files in the workspace with secret-looking lines redacted",
                schema::DIFF_SAFE,
                true,
            ),
        ];
        let listed = tools.into_iter().map(|(name, description, raw, readonly)| -> Result<_> {
            let mut input: Value = serde_json::from_str(raw)?;
            let props = input["properties"].as_object_mut().unwrap();
            props.remove("root");
            if name == "apply" && !allow_verify { props.remove("verify"); }
            if input["required"] == json!(["root"]) { input.as_object_mut().unwrap().remove("required"); }
            Ok(json!({"name": name, "description": description, "inputSchema": input,
                "annotations": {"readOnlyHint": readonly, "destructiveHint": !readonly, "openWorldHint": !readonly}}))
        }).collect::<Result<Vec<_>>>()?;
        Ok(Self {
            root,
            allow_verify,
            initialized: false,
            listed: json!({"tools":listed}),
        })
    }

    fn call(&self, name: &str, mut args: Value) -> Result<(String, Option<Value>, bool)> {
        match name {
            "probe" | "apply" => {
                let map = args
                    .as_object_mut()
                    .context("arguments must be an object")?;
                if map.contains_key("root") {
                    bail!("root is fixed by the server's --root flag");
                }
                if name == "apply" && !self.allow_verify && map.contains_key("verify") {
                    bail!("MCP shell verification is disabled; enable it only in a trusted workspace with --allow-verify");
                }
                map.insert("root".into(), serde_json::to_value(&self.root)?);
                let raw = serde_json::to_string(&args)?;
                if name == "probe" {
                    let result = probe::collect(&raw)?;
                    return Ok((result.text(), None, false));
                }
                let mut out = Vec::new();
                let code = apply::run(&raw, &mut out)?;
                let text = String::from_utf8(out)?;
                let structured = serde_json::from_str(&text)?;
                Ok((text, Some(structured), code != ExitCode::SUCCESS))
            }
            "diff_safe" => {
                let args: DiffArgs =
                    serde_json::from_value(args).context("invalid diff_safe arguments")?;
                let resolve = |path: &Path| -> Result<PathBuf> {
                    let canonical = crate::guard::resolve_in_root(&self.root, path)
                        .map_err(|kind| anyhow::anyhow!("{}: {kind}", path.display()))?;
                    anyhow::ensure!(
                        !crate::guard::is_secret_path(path)
                            && !crate::guard::is_secret_path(&canonical),
                        "blocked_secret_file"
                    );
                    anyhow::ensure!(
                        !crate::guard::is_git_internal(path)
                            && !crate::guard::is_git_internal(&canonical),
                        "blocked_git_internal"
                    );
                    Ok(canonical)
                };
                let a = resolve(&args.a)?;
                let b = resolve(&args.b)?;
                Ok((
                    diff_safe::collect(
                        &a,
                        &b,
                        args.context.unwrap_or(3),
                        args.max_bytes.unwrap_or(16000).min(1_000_000),
                    )?,
                    None,
                    false,
                ))
            }
            _ => unreachable!("tool name checked by dispatcher"),
        }
    }

    fn handle(&mut self, line: &str) -> Option<Value> {
        let request: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => return Some(error(&Value::Null, -32700, "Parse error")),
        };
        let id = request.get("id");
        let method = request.get("method").and_then(Value::as_str);
        if request["jsonrpc"] != "2.0" || method.is_none() {
            return Some(error(id.unwrap_or(&Value::Null), -32600, "Invalid request"));
        }
        let id = id?; // notifications receive no response
        if !(id.is_string() || id.is_i64() || id.is_u64()) {
            return Some(error(&Value::Null, -32600, "Invalid request id"));
        }
        let params = &request["params"];
        let result = match method.unwrap() {
            "initialize" => {
                let Some(version) = params["protocolVersion"].as_str() else {
                    return Some(error(id, -32602, "protocolVersion is required"));
                };
                self.initialized = true;
                json!({"protocolVersion": if VERSIONS.contains(&version) { version } else { VERSIONS[0] },
                    "capabilities":{"tools":{}}, "serverInfo":{"name":"batchx", "version":env!("CARGO_PKG_VERSION")}})
            }
            "ping" => json!({}),
            "tools/list" if self.initialized => self.listed.clone(),
            "tools/call" if self.initialized => {
                let Some(name @ ("apply" | "probe" | "diff_safe")) = params["name"].as_str() else {
                    return Some(error(id, -32602, "Unknown tool"));
                };
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let (text, structured, failed) = match self.call(name, args) {
                    Ok(v) => v,
                    Err(e) => (format!("{e:#}"), None, true),
                };
                let mut result = json!({"content":[{"type":"text","text":text}],"isError":failed});
                if let Some(value) = structured {
                    result["structuredContent"] = value;
                }
                result
            }
            "tools/list" | "tools/call" => return Some(error(id, -32000, "Initialize first")),
            _ => return Some(error(id, -32601, "Method not found")),
        };
        Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
    }
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

pub fn run(root: &Path, allow_verify: bool) -> Result<ExitCode> {
    let mut server = Server::new(root, allow_verify)?;
    let mut stdout = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        if let Some(response) = server.handle(&line?) {
            serde_json::to_writer(&mut stdout, &response)?;
            stdout.write_all(b"\n")?;
            stdout.flush()?;
        }
    }
    Ok(ExitCode::SUCCESS)
}
