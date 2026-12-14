//! `batchx init --claude|--codex|--cursor|--opencode|--antigravity|--omp|--zed`: put the MCP entry and the editing rules where
//! each agent reads them, in one command. Safe to re-run: an entry that already matches is left
//! alone, one the user customised is kept (`--force` replaces it), and the rules live between
//! markers so a re-run only rewrites batchx's own block. Nothing is written until every file is
//! planned, and a file's content is never printed (a Codex config can hold tokens).

use crate::json_edit::{self, JsonOp};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use toml_edit::{value, Array, DocumentMut, Item, Table};

const RULES: &str = include_str!("agent-rules.md");

/// The rules with LF endings. A Windows checkout with `core.autocrlf` stores the file as CRLF, and
/// `include_str!` embeds it as is, so every use goes through here before choosing a line ending.
pub fn rules_text() -> String {
    RULES.replace("\r\n", "\n")
}
const START: &str = "<!-- batchx:start -->";
const END: &str = "<!-- batchx:end -->";
const CURSOR_HEADER: &str = "---\ndescription: Read and edit files in batches with batchx probe/apply\nalwaysApply: true\n---\n\n";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Agent {
    Claude,
    Codex,
    Cursor,
    OpenCode,
    Antigravity,
    Omp,
    Zed,
}

pub struct Options {
    pub agents: Vec<Agent>,
    pub global: bool,
    pub dir: PathBuf,
    pub dry_run: bool,
    /// Replace a `batchx` entry that differs from the default.
    pub force: bool,
    /// Write this binary's absolute path as the server command instead of `batchx`.
    pub absolute: bool,
    /// Workspace parents for Antigravity, which shares no MCP roots (default: the home directory).
    pub allow_roots: Vec<PathBuf>,
}

/// Where user-level files live.
struct Env {
    home: PathBuf,
    codex_home: PathBuf,
    xdg_config: PathBuf,
}

impl Env {
    fn detect() -> Result<Self> {
        let var = |name: &str| {
            std::env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let home = var(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .context("cannot find the home directory (HOME is not set)")?;
        Ok(Self {
            codex_home: var("CODEX_HOME").unwrap_or_else(|| home.join(".codex")),
            xdg_config: var("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")),
            home,
        })
    }
}

/// Files planned so far. A second agent that targets the same file (Codex and OpenCode both read
/// `AGENTS.md`) builds on the first one's text instead of the disk.
#[derive(Default)]
struct Plan {
    files: BTreeMap<PathBuf, (Option<String>, String)>,
    order: Vec<PathBuf>,
    notes: Vec<String>,
}

impl Plan {
    fn current(&self, path: &Path) -> Result<Option<String>> {
        if let Some((_, text)) = self.files.get(path) {
            return Ok(Some(text.clone()));
        }
        match fs::read(path) {
            Ok(bytes) => {
                Ok(Some(String::from_utf8(bytes).map_err(|_| {
                    anyhow::anyhow!("{} is not UTF-8 text", path.display())
                })?))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    fn stage(&mut self, path: &Path, before: Option<String>, text: String) {
        match self.files.get_mut(path) {
            Some((_, current)) => *current = text,
            None => {
                self.order.push(path.to_path_buf());
                self.files.insert(path.to_path_buf(), (before, text));
            }
        }
    }
}

pub fn run(opts: &Options, out: &mut dyn Write) -> Result<()> {
    let env = Env::detect()?;
    let dir = opts
        .dir
        .canonicalize()
        .with_context(|| format!("--dir not found: {}", opts.dir.display()))?;
    if !opts.global {
        let home = env.home.canonicalize().ok();
        if dir.parent().is_none() || home.as_ref() == Some(&dir) {
            bail!(
                "{} is not a project directory: run init inside one, or add --global for the user-level files",
                dir.display()
            );
        }
    }
    let command = if opts.absolute {
        std::env::current_exe()
            .and_then(|p| p.canonicalize())
            .context("cannot resolve this binary's path")?
            .to_string_lossy()
            .into_owned()
    } else {
        "batchx".into()
    };

    let mut plan = Plan::default();
    for agent in &opts.agents {
        let t = targets(*agent, opts.global, &dir, &env);
        let args = server_args(*agent, &opts.allow_roots, &env)?;
        for path in &t.mcp {
            wire_mcp(*agent, path, &command, &args, opts.force, &mut plan)?;
        }
        if let Some(path) = &t.rules {
            wire_rules(path, *agent == Agent::Cursor && !opts.global, &mut plan)?;
        }
        plan.notes.extend(t.notes);
    }

    let shown = |p: &Path| -> String {
        if let Ok(r) = p.strip_prefix(&dir) {
            r.display().to_string()
        } else if let Ok(r) = p.strip_prefix(&env.home) {
            format!("~/{}", r.display())
        } else {
            p.display().to_string()
        }
    };
    for path in &plan.order {
        let (before, text) = &plan.files[path];
        let verb = match before {
            None => "create",
            Some(b) if b != text => "update",
            Some(_) => {
                writeln!(out, "unchanged {}", shown(path))?;
                continue;
            }
        };
        if opts.dry_run {
            writeln!(out, "would {verb} {}", shown(path))?;
        } else {
            write_file(path, text)?;
            writeln!(out, "{verb}d {}", shown(path))?;
        }
    }
    for note in &plan.notes {
        writeln!(out, "{note}")?;
    }
    Ok(())
}

struct Targets {
    mcp: Vec<PathBuf>,
    rules: Option<PathBuf>,
    notes: Vec<String>,
}

fn targets(agent: Agent, global: bool, dir: &Path, env: &Env) -> Targets {
    let mut notes = Vec::new();
    let one = |p: PathBuf| vec![p];
    let (mcp, rules) = match (agent, global) {
        (Agent::Claude, false) => {
            notes.push("claude: Claude Code asks you to approve a project MCP server the first time it starts".into());
            (one(dir.join(".mcp.json")), Some(dir.join("CLAUDE.md")))
        }
        (Agent::Claude, true) => {
            notes.push("claude: user-level servers live in ~/.claude.json, which batchx never edits; run `claude mcp add --scope user batchx -- batchx mcp`".into());
            (vec![], Some(env.home.join(".claude/CLAUDE.md")))
        }
        (Agent::Codex, false) => {
            notes.push("codex: Codex reads a project .codex/config.toml only in a trusted project; use --global to cover every project".into());
            (
                one(dir.join(".codex/config.toml")),
                Some(dir.join("AGENTS.md")),
            )
        }
        (Agent::Codex, true) => (
            one(env.codex_home.join("config.toml")),
            Some(env.codex_home.join("AGENTS.md")),
        ),
        (Agent::Cursor, false) => (
            one(dir.join(".cursor/mcp.json")),
            Some(dir.join(".cursor/rules/batchx.mdc")),
        ),
        (Agent::Cursor, true) => {
            notes.push("cursor: user rules are set in Cursor Settings; paste the output of `batchx init` there".into());
            (one(env.home.join(".cursor/mcp.json")), None)
        }
        (Agent::OpenCode, false) => (one(opencode_file(dir)), Some(dir.join("AGENTS.md"))),
        (Agent::OpenCode, true) => {
            let base = env.xdg_config.join("opencode");
            (one(opencode_file(&base)), Some(base.join("AGENTS.md")))
        }
        (Agent::Antigravity, false) => {
            notes.push("antigravity: its MCP servers are user-level only; add --global to write ~/.gemini/*/mcp_config.json".into());
            (vec![], Some(dir.join("AGENTS.md")))
        }
        (Agent::Antigravity, true) => (
            vec![
                env.home.join(".gemini/antigravity-ide/mcp_config.json"),
                env.home.join(".gemini/config/mcp_config.json"),
            ],
            Some(env.home.join(".gemini/GEMINI.md")),
        ),
        (Agent::Omp, false) => (one(dir.join(".omp/mcp.json")), Some(dir.join("AGENTS.md"))),
        (Agent::Omp, true) => {
            let base = env.home.join(".omp/agent");
            (one(base.join("mcp.json")), Some(base.join("AGENTS.md")))
        }
        (Agent::Zed, false) => (
            one(dir.join(".zed/settings.json")),
            Some(dir.join("AGENTS.md")),
        ),
        (Agent::Zed, true) => {
            notes.push("zed: user rules live in the Rules Library; paste the output of `batchx init` there".into());
            (one(env.xdg_config.join("zed/settings.json")), None)
        }
    };
    Targets { mcp, rules, notes }
}

/// The arguments of the server entry. Antigravity shares no MCP roots and starts the server in
/// the home directory, so it needs `--allow-root`; Zed has its own read tools, so it lists `apply`
/// only.
fn server_args(agent: Agent, allow_roots: &[PathBuf], env: &Env) -> Result<Vec<String>> {
    let mut args = vec!["mcp".to_string()];
    match agent {
        Agent::Antigravity => {
            let roots = if allow_roots.is_empty() {
                vec![env.home.clone()]
            } else {
                allow_roots.to_vec()
            };
            for root in roots {
                anyhow::ensure!(
                    root.is_absolute() && root.parent().is_some(),
                    "--allow-root must be an absolute path below `/`: {}",
                    root.display()
                );
                args.push("--allow-root".into());
                args.push(root.to_string_lossy().into_owned());
            }
        }
        Agent::Zed => args.extend(["--surface".to_string(), "edit".to_string()]),
        _ => {}
    }
    Ok(args)
}

/// `opencode.jsonc` when that is the file in use, else `opencode.json`.
fn opencode_file(dir: &Path) -> PathBuf {
    let jsonc = dir.join("opencode.jsonc");
    if jsonc.is_file() && !dir.join("opencode.json").exists() {
        jsonc
    } else {
        dir.join("opencode.json")
    }
}

fn wire_mcp(
    agent: Agent,
    path: &Path,
    command: &str,
    args: &[String],
    force: bool,
    plan: &mut Plan,
) -> Result<()> {
    let existing = plan.current(path)?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let text = if agent == Agent::Codex {
        toml_entry(
            existing.as_deref().unwrap_or(""),
            command,
            force,
            plan,
            path,
        )?
    } else {
        let (ptr, entry, schema) = match agent {
            Agent::OpenCode => (
                "/mcp/batchx",
                json!({"type": "local", "command": [command, "mcp"], "enabled": true}),
                Some("https://opencode.ai/config.json"),
            ),
            Agent::Zed => (
                "/context_servers/batchx",
                json!({"command": command, "args": args}),
                None,
            ),
            _ => (
                "/mcpServers/batchx",
                json!({"command": command, "args": args}),
                None,
            ),
        };
        json_entry(existing.as_deref(), ptr, &entry, schema, force, plan, name)?
    };
    match text {
        Some(text) => plan.stage(path, existing, text),
        // already right, or deliberately kept: still listed, as unchanged
        None => {
            if let Some(current) = existing {
                plan.stage(path, Some(current.clone()), current);
            }
        }
    }
    Ok(())
}

/// The new text of a JSON(C) config with the entry set, or `None` to leave the file alone. A new
/// file starts with `schema` when the agent has one.
fn json_entry(
    existing: Option<&str>,
    ptr: &str,
    entry: &Value,
    schema: Option<&str>,
    force: bool,
    plan: &mut Plan,
    name: &str,
) -> Result<Option<String>> {
    let set = |text: &str, ptr: &str, value: Value| {
        let op = JsonOp::Set {
            ptr: ptr.into(),
            value,
        };
        json_edit::apply_jsonc(text, text.contains("\r\n"), &op)
            .map_err(|e| anyhow::anyhow!("cannot add the entry to {name}: {}", e.hint))
    };
    let Some(text) = existing.filter(|t| !t.trim().is_empty()) else {
        let mut fresh = "{}\n".to_string();
        if let Some(schema) = schema {
            fresh = set(&fresh, "/$schema", json!(schema))?;
        }
        return set(&fresh, ptr, entry.clone()).map(Some);
    };
    let doc = json_edit::jsonc_value(text)
        .map_err(|e| anyhow::anyhow!("{name} is not valid JSON: {}", e.hint))?;
    anyhow::ensure!(doc.is_object(), "{name} must hold a JSON object");
    match doc.pointer(ptr) {
        Some(current) if current == entry => return Ok(None),
        Some(_) if !force => {
            plan.notes.push(format!(
                "kept {name}: its batchx entry differs from the default (--force replaces it)"
            ));
            return Ok(None);
        }
        _ => {}
    }
    set(text, ptr, entry.clone()).map(Some)
}

/// `[mcp_servers.batchx]` in a Codex config, edited in place so comments and order survive.
fn toml_entry(
    text: &str,
    command: &str,
    force: bool,
    plan: &mut Plan,
    path: &Path,
) -> Result<Option<String>> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config.toml");
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|e| anyhow::anyhow!("{name} is not valid TOML: {e}"))?;
    let args: Array = ["mcp"].into_iter().collect();
    if let Some(current) = doc.get("mcp_servers").and_then(|s| s.get("batchx")) {
        let same = current.get("command").and_then(Item::as_str) == Some(command)
            && current
                .get("args")
                .and_then(Item::as_array)
                .is_some_and(|a| a.iter().map(|v| v.as_str()).eq([Some("mcp")]));
        if same {
            return Ok(None);
        }
        if !force {
            plan.notes.push(format!(
                "kept {name}: its batchx entry differs from the default (--force replaces it)"
            ));
            return Ok(None);
        }
    }
    let servers = doc
        .entry("mcp_servers")
        .or_insert_with(|| {
            let mut t = Table::new();
            t.set_implicit(true);
            Item::Table(t)
        })
        .as_table_mut()
        .with_context(|| format!("`mcp_servers` in {name} is not a table"))?;
    let mut entry = Table::new();
    entry["command"] = value(command);
    entry["args"] = value(args);
    servers.insert("batchx", Item::Table(entry));
    let mut out = doc.to_string();
    if text.contains("\r\n") {
        out = out.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    Ok(Some(out))
}

fn wire_rules(path: &Path, owned_file: bool, plan: &mut Plan) -> Result<()> {
    let existing = plan.current(path)?;
    let block = format!("{START}\n{}\n{END}\n", rules_text().trim_end());
    let header = if owned_file { CURSOR_HEADER } else { "" };
    let crlf = existing.as_deref().is_some_and(|t| t.contains("\r\n"));
    let block = if crlf {
        block.replace('\n', "\r\n")
    } else {
        block
    };
    let text = match existing.as_deref() {
        None => format!("{header}{block}"),
        Some(text) => match (text.find(START), text.find(END)) {
            (Some(s), Some(e)) if s < e => {
                let end = e + END.len();
                let end = text[end..]
                    .strip_prefix("\r\n")
                    .map(|_| end + 2)
                    .or_else(|| text[end..].strip_prefix('\n').map(|_| end + 1))
                    .unwrap_or(end);
                format!("{}{block}{}", &text[..s], &text[end..])
            }
            (None, None) => {
                let nl = if crlf { "\r\n" } else { "\n" };
                let sep = if text.is_empty() || text.ends_with("\n\n") {
                    ""
                } else if text.ends_with('\n') {
                    nl
                } else {
                    &format!("{nl}{nl}")
                };
                format!("{text}{sep}{block}")
            }
            _ => bail!(
                "{} has an unbalanced {START} / {END} pair: fix or remove it, then run init again",
                path.display()
            ),
        },
    };
    plan.stage(path, existing, text);
    Ok(())
}

/// Replace `path` atomically. A symlinked config (dotfiles) is written through, not replaced, and
/// the file keeps its permissions.
fn write_file(path: &Path, text: &str) -> Result<()> {
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let parent = target.parent().context("path has no parent directory")?;
    fs::create_dir_all(parent).with_context(|| format!("cannot create {}", parent.display()))?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)
        .with_context(|| format!("cannot write in {}", parent.display()))?;
    tmp.write_all(text.as_bytes())?;
    if let Ok(meta) = fs::metadata(&target) {
        fs::set_permissions(tmp.path(), meta.permissions())?;
    } else {
        new_file_mode(tmp.path())?;
    }
    tmp.persist(&target)
        .map_err(|e| e.error)
        .with_context(|| format!("cannot replace {}", target.display()))?;
    Ok(())
}

/// Config files are readable by the owner and the group like most dotfiles: tempfile's 0600 would
/// surprise a project file checked into git.
#[cfg(unix)]
fn new_file_mode(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o644))
}

#[cfg(not(unix))]
fn new_file_mode(_: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules_block(existing: Option<&str>) -> String {
        let mut plan = Plan::default();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("AGENTS.md");
        if let Some(text) = existing {
            fs::write(&path, text).unwrap();
        }
        wire_rules(&path, false, &mut plan).unwrap();
        plan.files
            .get(&path)
            .map(|(_, t)| t.clone())
            .unwrap_or_else(|| existing.unwrap().to_string())
    }

    #[test]
    fn rules_text_is_lf_even_when_the_source_file_was_checked_out_as_crlf() {
        assert!(!rules_text().contains('\r'));
    }

    #[test]
    fn rules_are_appended_replaced_in_place_and_stable() {
        let fresh = rules_block(None);
        assert!(
            fresh.starts_with(START) && fresh.trim_end().ends_with(END),
            "{fresh}"
        );

        let appended = rules_block(Some("# Mine\n\nkeep this"));
        assert!(
            appended.starts_with("# Mine\n\nkeep this\n\n<!-- batchx:start -->"),
            "{appended}"
        );

        // a second run, and an outdated block, both end at the same text with the user's text intact
        assert_eq!(rules_block(Some(&appended)), appended);
        let stale = appended.replace("Editing with batchx", "OLD TITLE");
        let fixed = rules_block(Some(&format!("{stale}after the block\n")));
        assert!(fixed.starts_with("# Mine\n\nkeep this\n\n"), "{fixed}");
        assert!(
            fixed.contains("## Editing with batchx") && !fixed.contains("OLD TITLE"),
            "{fixed}"
        );
        assert!(
            fixed.ends_with(&format!("{END}\nafter the block\n")),
            "{fixed}"
        );

        let crlf = rules_block(Some("# Mine\r\n"));
        assert!(
            crlf.contains("\r\n") && !crlf.replace("\r\n", "").contains('\n'),
            "{crlf:?}"
        );
    }

    #[test]
    fn json_entry_is_added_kept_or_forced() {
        let entry = json!({"command": "batchx", "args": ["mcp"]});
        let fresh = json!({"mcpServers": {"batchx": entry}});
        let run = |text: Option<&str>, force| {
            let mut plan = Plan::default();
            let out = json_entry(
                text,
                "/mcpServers/batchx",
                &entry,
                None,
                force,
                &mut plan,
                "x.json",
            );
            (out, plan.notes)
        };
        let (new, _) = run(None, false);
        let new = new.unwrap().unwrap();
        assert_eq!(
            new,
            "{\n  \"mcpServers\": {\n    \"batchx\": {\n      \"command\": \"batchx\",\n      \"args\": [\"mcp\"]\n    }\n  }\n}\n"
        );

        let (out, _) = run(Some("{\n  // keep me\n  \"mcpServers\": {\n    \"other\": {\"command\": \"x\"}\n  }\n}\n"), false);
        let out = out.unwrap().unwrap();
        assert!(
            out.contains("// keep me") && out.contains("\"other\"") && out.contains("\"batchx\""),
            "{out}"
        );

        let same = serde_json::to_string_pretty(&fresh).unwrap();
        assert_eq!(run(Some(&same), false).0.unwrap(), None);

        let custom =
            r#"{"mcpServers":{"batchx":{"command":"batchx","args":["mcp","--allow-verify"]}}}"#;
        let (out, notes) = run(Some(custom), false);
        assert_eq!(out.unwrap(), None);
        assert!(notes[0].contains("differs"), "{notes:?}");
        let forced = run(Some(custom), true).0.unwrap().unwrap();
        assert!(!forced.contains("--allow-verify"), "{forced}");

        assert!(run(Some("[1]"), false).0.is_err());
        assert!(run(Some("{oops"), false).0.is_err());
    }

    #[test]
    fn toml_entry_is_a_standard_table_and_keeps_the_rest() {
        let run = |text: &str, force| {
            let mut plan = Plan::default();
            let out = toml_entry(text, "batchx", force, &mut plan, Path::new("config.toml"));
            (out, plan.notes)
        };
        let (out, _) = run(
            "# my comment\nmodel = \"x\"\n\n[mcp_servers.other]\ncommand = \"o\"\n",
            false,
        );
        let out = out.unwrap().unwrap();
        assert!(out.starts_with("# my comment\nmodel = \"x\""), "{out}");
        assert!(
            out.contains("[mcp_servers.batchx]\ncommand = \"batchx\"\nargs = [\"mcp\"]"),
            "{out}"
        );
        assert!(out.contains("[mcp_servers.other]"), "{out}");

        assert!(run(&out, false).0.unwrap().is_none());
        let (custom, notes) = run(
            "[mcp_servers.batchx]\ncommand = \"batchx\"\nargs = [\"mcp\", \"--root\", \"/w\"]\n",
            false,
        );
        assert!(
            custom.unwrap().is_none() && notes[0].contains("differs"),
            "{notes:?}"
        );

        let (empty, _) = run("", false);
        assert_eq!(
            empty.unwrap().unwrap(),
            "[mcp_servers.batchx]\ncommand = \"batchx\"\nargs = [\"mcp\"]\n"
        );
        assert!(run("model = ", false).0.is_err());
    }
}
