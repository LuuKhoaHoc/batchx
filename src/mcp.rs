//! A synchronous, newline-delimited stdio transport. Tools share the CLI engines.
//!
//! The workspace is either fixed by `--root` or taken from the client: the roots it grants through
//! `roots/list` plus any `--allow-root`, else the server's working directory. A tool call may name one of those roots (or
//! a directory inside one) with `root`; it can never reach outside them.
use crate::surface::{self, Surface};
use crate::{apply, diff_safe, journal, probe, schema, telemetry};
use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const TX_LIST_DEFAULT: usize = 10;
const TX_LIST_MAX: usize = 32;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DiffArgs {
    a: PathBuf,
    b: PathBuf,
    context: Option<usize>,
    max_bytes: Option<usize>,
    root: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UndoArgs {
    tx_id: Option<String>,
    dry_run: Option<bool>,
    root: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TxListArgs {
    limit: Option<usize>,
    root: Option<String>,
}

struct Server {
    /// `--root`: strict, the only workspace, and a per-call `root` is refused.
    fixed: Option<PathBuf>,
    /// `--allow-root`: workspaces the operator vouches for, for clients that share no roots.
    extra: Vec<PathBuf>,
    allow_verify: bool,
    surface: Surface,
    initialized: bool,
    /// The client advertised the `roots` capability.
    client_roots: bool,
    /// Roots from the last `roots/list` answer; `None` until the first one arrives.
    granted: Option<Vec<PathBuf>>,
    pending_roots: Option<String>,
    roots_changed: bool,
    next_id: u64,
    /// Tool calls that arrived before the first `roots/list` answer.
    deferred: Vec<String>,
    listed: Value,
    /// `mcp:<client name>` from `initialize`, for the call log.
    agent: String,
}

type ToolOutput = (String, Option<Value>, bool);

impl Server {
    fn new(
        root: Option<&Path>,
        allow: &[PathBuf],
        allow_verify: bool,
        surface: Surface,
    ) -> Result<Self> {
        let extra = allow
            .iter()
            .map(|dir| -> Result<_> {
                let dir = dir
                    .canonicalize()
                    .with_context(|| format!("--allow-root {} does not exist", dir.display()))?;
                ensure!(
                    dir.is_dir(),
                    "--allow-root {} is not a directory",
                    dir.display()
                );
                ensure!(
                    dir.parent().is_some(),
                    "--allow-root cannot be the filesystem root"
                );
                Ok(dir)
            })
            .collect::<Result<Vec<_>>>()?;
        let fixed = root
            .map(|root| -> Result<_> {
                let root = root.canonicalize().context("MCP root does not exist")?;
                ensure!(root.is_dir(), "MCP root must be a directory");
                Ok(root)
            })
            .transpose()?;
        let strict = fixed.is_some();
        let tools = [
            (
                "probe",
                "Read files, list globs, search, outline definitions and show the working-tree diff in one call",
                schema::PROBE,
                true,
            ),
            (
                "apply",
                "Apply a guarded edit transaction to the workspace. A success returns after_tags, the next if_match of each written file, so a follow-up edit needs no probe. Set journal:true to get a tx_id that `undo` accepts",
                schema::APPLY,
                false,
            ),
            (
                "diff_safe",
                "Diff two files in the workspace with secret-looking lines redacted",
                schema::DIFF_SAFE,
                true,
            ),
            (
                "undo",
                "Undo a journaled apply (newest one by default) if its files still match the recorded result",
                schema::UNDO,
                false,
            ),
            (
                "tx_list",
                "List recent journaled transactions, newest first",
                schema::TX_LIST,
                true,
            ),
        ];
        let listed = tools.into_iter().filter(|(name, ..)| surface.tools().contains(name)).map(|(name, description, raw, readonly)| -> Result<_> {
            let mut input: Value = serde_json::from_str(raw)?;
            let props = input["properties"].as_object_mut().unwrap();
            if strict {
                props.remove("root");
            } else {
                props.insert("root".into(), json!({"type": "string", "description":
                    "Absolute workspace directory: one of the roots the client shared, or inside one. Optional when exactly one root is shared"}));
            }
            if name == "apply" && !allow_verify { props.remove("verify"); }
            flatten_combinators(&mut input);
            surface::curate(name, surface, allow_verify, &mut input);
            if name == "apply" {
                // Over MCP a failed check puts the files back unless the call says `keep`.
                if let Some(p) = input["properties"]["on_verify_fail"].as_object_mut() {
                    p.insert("default".into(), json!("revert"));
                }
            }
            let description = surface::tool_description(name, surface).unwrap_or(description);
            if input["required"] == json!(["root"]) { input.as_object_mut().unwrap().remove("required"); }
            Ok(json!({"name": name, "description": description, "inputSchema": input,
                "annotations": {"readOnlyHint": readonly, "destructiveHint": !readonly, "openWorldHint": name == "apply"}}))
        }).collect::<Result<Vec<_>>>()?;
        Ok(Self {
            fixed,
            extra,
            allow_verify,
            surface,
            initialized: false,
            client_roots: false,
            granted: None,
            pending_roots: None,
            roots_changed: false,
            next_id: 0,
            deferred: Vec::new(),
            listed: json!({"tools":listed}),
            agent: "mcp".into(),
        })
    }

    /// Roots a call may use: the fixed one, else what the client granted plus `--allow-root`,
    /// else the working directory.
    fn roots(&self) -> Result<Vec<PathBuf>> {
        if let Some(root) = &self.fixed {
            return Ok(vec![root.clone()]);
        }
        let mut roots = self.granted.clone().unwrap_or_default();
        for dir in &self.extra {
            if !roots.contains(dir) {
                roots.push(dir.clone());
            }
        }
        if roots.is_empty() {
            return workspace_from_cwd().map(|cwd| vec![cwd]);
        }
        Ok(roots)
    }

    /// The single workspace a call runs in.
    fn select(&self, requested: Option<&str>) -> Result<PathBuf> {
        if let Some(root) = &self.fixed {
            ensure!(
                requested.is_none(),
                "root is fixed by the server's --root flag"
            );
            return Ok(root.clone());
        }
        let roots = self.roots()?;
        let shown = || {
            roots
                .iter()
                .map(|r| r.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        };
        match requested {
            Some(wanted) => {
                ensure!(
                    Path::new(wanted).is_absolute(),
                    "root must be an absolute path"
                );
                let wanted = Path::new(wanted)
                    .canonicalize()
                    .with_context(|| format!("root not found: {wanted}"))?;
                ensure!(
                    roots.iter().any(|r| wanted.starts_with(r)),
                    "root is outside the workspace roots ({})",
                    shown()
                );
                Ok(wanted)
            }
            None => {
                // --allow-root parents are never a workspace themselves: the call names a
                // directory inside one, unless the client shared exactly one root.
                let own = if self.extra.is_empty() {
                    roots.clone()
                } else {
                    self.granted.clone().unwrap_or_default()
                };
                match own.as_slice() {
                    [only] => Ok(only.clone()),
                    _ => bail!(
                        "several workspace roots are shared: pass `root` as one of {} or a directory inside one",
                        shown()
                    ),
                }
            }
        }
    }

    /// Roots a journal lookup may touch: the one named, or every root available.
    fn scope(&self, requested: Option<&str>) -> Result<Vec<PathBuf>> {
        if requested.is_some() || self.fixed.is_some() {
            self.select(requested).map(|root| vec![root])
        } else {
            self.roots()
        }
    }

    fn call(&self, name: &str, mut args: Value) -> Result<ToolOutput> {
        match name {
            "probe" | "apply" => {
                let map = args
                    .as_object_mut()
                    .context("arguments must be an object")?;
                let requested = take_root(map)?;
                if name == "apply" && map.contains_key("verify") {
                    if !self.allow_verify {
                        bail!("MCP shell verification is turned off (--no-verify); run the check with the host's own shell instead");
                    }
                    map.entry("on_verify_fail")
                        .or_insert_with(|| json!("revert"));
                }
                map.insert(
                    "root".into(),
                    serde_json::to_value(self.select(requested.as_deref())?)?,
                );
                let raw = serde_json::to_string(&args)?;
                if name == "probe" {
                    let tel = telemetry::start("probe", &self.agent, raw.len());
                    return match probe::collect(&raw) {
                        Ok(result) => {
                            let text = result.text();
                            tel.finish(Some(&text), None);
                            Ok((text, None, false))
                        }
                        Err(e) => {
                            tel.finish(None, Some(&format!("{e:#}")));
                            Err(e)
                        }
                    };
                }
                let tel = telemetry::start("apply", &self.agent, raw.len());
                let mut out = Vec::new();
                match apply::run(&raw, &mut out) {
                    Ok(code) => {
                        tel.finish(Some(&String::from_utf8_lossy(&out)), None);
                        json_output(out, code)
                    }
                    Err(e) => {
                        tel.finish(None, Some(&format!("{e:#}")));
                        Err(e)
                    }
                }
            }
            "diff_safe" => {
                let args: DiffArgs =
                    serde_json::from_value(args).context("invalid diff_safe arguments")?;
                let root = self.select(args.root.as_deref())?;
                let resolve = |path: &Path| -> Result<PathBuf> {
                    let canonical = crate::guard::resolve_in_root(&root, path)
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
            "undo" => {
                let args: UndoArgs =
                    serde_json::from_value(args).context("invalid undo arguments")?;
                let scope = self.scope(args.root.as_deref())?;
                let mut out = Vec::new();
                let code = apply::undo(
                    args.tx_id.as_deref(),
                    args.dry_run.unwrap_or(false),
                    Some(&scope),
                    &mut out,
                )?;
                json_output(out, code)
            }
            "tx_list" => {
                let args: TxListArgs =
                    serde_json::from_value(args).context("invalid tx_list arguments")?;
                let scope = self.scope(args.root.as_deref())?;
                let limit = args.limit.unwrap_or(TX_LIST_DEFAULT).clamp(1, TX_LIST_MAX);
                let listed = json!({"transactions": journal::recent(Some(&scope), limit)?});
                Ok((listed.to_string(), Some(listed), false))
            }
            _ => unreachable!("tool name checked by dispatcher"),
        }
    }

    fn handle(&mut self, line: &str) -> Vec<Value> {
        let request: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => return vec![error(&Value::Null, -32700, "Parse error")],
        };
        let id = request.get("id");
        let method = request.get("method").and_then(Value::as_str);
        if method.is_none()
            && id.is_some()
            && (request.get("result").is_some() || request.get("error").is_some())
        {
            return self.on_response(&request);
        }
        if request["jsonrpc"] != "2.0" || method.is_none() {
            return vec![error(id.unwrap_or(&Value::Null), -32600, "Invalid request")];
        }
        let method = method.unwrap();
        let Some(id) = id else {
            return self.on_notification(method); // notifications receive no response
        };
        if !(id.is_string() || id.is_i64() || id.is_u64()) {
            return vec![error(&Value::Null, -32600, "Invalid request id")];
        }
        let params = &request["params"];
        let result = match method {
            "initialize" => {
                let Some(version) = params["protocolVersion"].as_str() else {
                    return vec![error(id, -32602, "protocolVersion is required")];
                };
                self.initialized = true;
                self.client_roots = params["capabilities"]["roots"].is_object();
                if let Some(name) = params["clientInfo"]["name"].as_str() {
                    let name: String = name
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c))
                        .take(40)
                        .collect();
                    if !name.is_empty() {
                        self.agent = format!("mcp:{name}");
                    }
                }
                json!({"protocolVersion": if VERSIONS.contains(&version) { version } else { VERSIONS[0] },
                    "capabilities":{"tools":{}}, "serverInfo":{"name":"batchx", "version":env!("CARGO_PKG_VERSION")}})
            }
            "ping" => json!({}),
            "tools/list" if self.initialized => self.listed.clone(),
            "tools/call" if self.initialized => {
                let Some(name) = params["name"]
                    .as_str()
                    .filter(|name| self.surface.tools().contains(name))
                else {
                    return vec![error(id, -32602, "Unknown tool")];
                };
                if self.fixed.is_none() && self.granted.is_none() && self.pending_roots.is_some() {
                    self.deferred.push(line.to_owned());
                    return Vec::new();
                }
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
            "tools/list" | "tools/call" => return vec![error(id, -32000, "Initialize first")],
            _ => return vec![error(id, -32601, "Method not found")],
        };
        vec![json!({"jsonrpc":"2.0","id":id,"result":result})]
    }

    fn on_notification(&mut self, method: &str) -> Vec<Value> {
        if self.fixed.is_some() || !self.client_roots {
            return Vec::new();
        }
        match method {
            "notifications/initialized" | "notifications/roots/list_changed" => {
                self.request_roots()
            }
            _ => Vec::new(),
        }
    }

    fn request_roots(&mut self) -> Vec<Value> {
        if self.pending_roots.is_some() {
            self.roots_changed = true;
            return Vec::new();
        }
        self.next_id += 1;
        let id = format!("batchx-roots-{}", self.next_id);
        self.pending_roots = Some(id.clone());
        vec![json!({"jsonrpc":"2.0","id":id,"method":"roots/list"})]
    }

    /// The only requests this server sends are `roots/list`; anything else is ignored.
    fn on_response(&mut self, response: &Value) -> Vec<Value> {
        if self.pending_roots.is_none() || response["id"].as_str() != self.pending_roots.as_deref()
        {
            return Vec::new();
        }
        self.pending_roots = None;
        // An error or an empty list means "no roots": calls fall back to the working directory.
        self.granted = Some(
            response["result"]["roots"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| root_path(r["uri"].as_str()?))
                .filter_map(|p| p.canonicalize().ok())
                .filter(|p| p.is_dir())
                .collect(),
        );
        let mut out = Vec::new();
        if std::mem::take(&mut self.roots_changed) {
            out.extend(self.request_roots());
        }
        for line in std::mem::take(&mut self.deferred) {
            out.extend(self.handle(&line));
        }
        out
    }
}

/// Some clients (Codex) turn `anyOf`/`oneOf`/`allOf` on an object schema into untyped objects, so
/// the model loses every field name and guesses. Drop those rules from objects that list their
/// `properties` (the server still validates each request and explains a refusal); type unions on
/// a plain value, such as `value` or `glob`, stay.
fn flatten_combinators(schema: &mut Value) {
    match schema {
        Value::Object(map) => {
            if map.contains_key("properties") {
                for key in ["anyOf", "oneOf", "allOf", "if", "then", "else", "not"] {
                    map.remove(key);
                }
            }
            map.values_mut().for_each(flatten_combinators);
        }
        Value::Array(items) => items.iter_mut().for_each(flatten_combinators),
        _ => {}
    }
}

fn take_root(map: &mut serde_json::Map<String, Value>) -> Result<Option<String>> {
    map.remove("root")
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .context("root must be a string")
        })
        .transpose()
}

fn json_output(out: Vec<u8>, code: ExitCode) -> Result<ToolOutput> {
    let text = String::from_utf8(out)?;
    let structured = serde_json::from_str(&text)?;
    Ok((text, Some(structured), code != ExitCode::SUCCESS))
}

/// Working directory as the workspace for a client that shares no roots. A home directory or a
/// filesystem root would hand the model far more than one project.
fn workspace_from_cwd() -> Result<PathBuf> {
    let cwd = std::env::current_dir()?.canonicalize()?;
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .and_then(|h| PathBuf::from(h).canonicalize().ok());
    ensure!(
        cwd.parent().is_some() && home.as_ref() != Some(&cwd),
        "no workspace root: the client shared no roots and the server runs in {}; start it with `--root <dir>` or `--allow-root <parent>`",
        cwd.display()
    );
    Ok(cwd)
}

/// `file:///a/b%20c` -> `/a/b c`. A remote host is refused.
fn root_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path = if rest.starts_with('/') {
        rest
    } else {
        let (host, _) = rest.split_once('/')?;
        if host != "localhost" {
            return None;
        }
        &rest[host.len()..]
    };
    let mut bytes = Vec::with_capacity(path.len());
    let raw = path.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' {
            let hex = std::str::from_utf8(raw.get(i + 1..i + 3)?).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            bytes.push(raw[i]);
            i += 1;
        }
    }
    let decoded = String::from_utf8(bytes).ok()?;
    // `file:///C:/work` is the Windows path `C:/work`.
    let decoded = match decoded.as_bytes() {
        [b'/', drive, b':', ..] if cfg!(windows) && drive.is_ascii_alphabetic() => {
            decoded[1..].to_owned()
        }
        _ => decoded,
    };
    Some(PathBuf::from(decoded))
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

pub fn run(
    root: Option<&Path>,
    allow: &[PathBuf],
    allow_verify: bool,
    surface: Surface,
) -> Result<ExitCode> {
    let mut server = Server::new(root, allow, allow_verify, surface)?;
    let mut stdout = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        for message in server.handle(&line?) {
            serde_json::to_writer(&mut stdout, &message)?;
            stdout.write_all(b"\n")?;
            stdout.flush()?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_uris_decode_to_paths() {
        assert_eq!(root_path("file:///home/a/b"), Some("/home/a/b".into()));
        assert_eq!(
            root_path("file:///home/a%20b/%C3%A9"),
            Some("/home/a b/é".into())
        );
        assert_eq!(root_path("file://localhost/x"), Some("/x".into()));
        assert_eq!(root_path("file://remote/x"), None);
        assert_eq!(root_path("https://example.com/x"), None);
        assert_eq!(root_path("file:///bad%2"), None);
        assert_eq!(root_path("file:///bad%zz"), None);
        assert_eq!(root_path("file:///bad%ff"), None);
    }

    #[cfg(windows)]
    #[test]
    fn drive_letter_uris_drop_the_leading_slash() {
        assert_eq!(
            root_path("file:///C:/work%20dir"),
            Some("C:/work dir".into())
        );
    }
}
