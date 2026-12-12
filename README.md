# batchx

[![CI](https://github.com/LuuKhoaHoc/batchx/actions/workflows/ci.yml/badge.svg)](https://github.com/LuuKhoaHoc/batchx/actions/workflows/ci.yml)

Transactional probe/edit engine for coding agents. The agent sends one JSON request on stdin;
the safety rules (path sandbox, secret guard, all-or-nothing writes, output caps) live in the
binary instead of being re-typed in every ad-hoc Python or shell script.

Why: agents that batch work into scripts keep hitting the same failures. One file gets written
before another file's anchor turns out to be stale, `open(p, "w")` truncates before reading,
CRLF gets flattened, a typo in an anchor costs a whole re-read turn, a `cat` of a config leaks a
token into context. `batchx` makes each of those impossible or loud.

| Subcommand | In | Out | Guarantees |
| --- | --- | --- | --- |
| `probe` | JSON | capped text | git status / diff stat, `ls`, line windows, ripgrep-style searches (`.gitignore` aware); per-line and total byte caps; secret files redacted or skipped; paths sandboxed to `root` |
| `apply` | JSON | JSON | every anchor in every file asserted in memory before any write; all mismatches reported at once with `matches_at` / `missing_line` / `nearest`; refuses if a file changed on disk meanwhile; temp file + rename (mode kept, fsync); CRLF kept; fail-fast `verify` with `{touched}` |
| `diff-safe A B` | args | unified diff | secret-looking lines and token shapes redacted; a missing file prints nothing |

`batchx example apply` / `batchx example probe` print request templates.

## Install

```bash
cargo install --git https://github.com/LuuKhoaHoc/batchx --locked
```

Requires Rust 1.88+. Some agent sandboxes (for example a Python tool kernel) run with a PATH that
omits `~/.cargo/bin`; link the binary somewhere they do see, such as `~/.local/bin`.

## Usage

Edit two files, then run the checker on exactly the touched files:

```bash
batchx apply <<'EOF'
{
  "root": "/path/to/repo",
  "edits": [
    { "file": "src/a.ts", "ops": [
      { "old": "const ready = Boolean(open && record);",
        "new": "const ready = Boolean(open && record && !loading);" }
    ] },
    { "file": "src/b.ts", "ops": [ { "old": "export function useX(", "new": "export function useX(\n  // ...\n" } ] }
  ],
  "verify": ["npx prettier --check {touched}", "git diff --stat"]
}
EOF
```

From an agent, build the request in code (`json.dumps` in Python) rather than hand-escaping
multi-line anchors into JSON.

When an anchor drifted, nothing is written and the error says where to look:

```json
{
  "status": "aborted",
  "files_written": 0,
  "errors": [
    {
      "file": "SKILL.md", "op": 0, "kind": "count_mismatch", "expected": 1, "actual": 0,
      "missing_line": "The unit of work is the **question set**, not teh file.",
      "nearest": { "line": 15, "text": "The unit of work is the **question set**, not the file. Before each …", "ratio": 0.88 },
      "hint": "this anchor line is not in the file; `nearest` is the closest real line (line numbers are after earlier ops)"
    }
  ]
}
```

Answer a whole question set in one call:

```bash
batchx probe <<'EOF'
{"root": "/path/to/repo", "git_status": true, "ls": ["src/utils"],
 "reads": [{"file": "src/hooks/useTimesheet.ts", "start": 120, "end": 160}],
 "searches": [{"pattern": "buildQueryParams(", "path": "src", "glob": "*.tsx", "context": 2, "limit": 20},
              {"pattern": "format(Money|Date)", "literal": false, "files_only": true}]}
EOF
```

Diff two configs without printing their secrets:

```bash
batchx diff-safe ~/.config/tool/config.toml ./config.example.toml
```

## Exit codes

`0` ok · `1` bad request or IO · `2` aborted before any write · `3` verify failed (files were written)

## apply semantics

- Ops run in order per file; several entries for the same file merge into one buffer.
- `count` (default 1) must equal the exact number of matches.
- LF anchors on a pure-CRLF file are converted so the file keeps CRLF.
- Blocked: paths outside `root`, `.git/` internals, secret files (`.env*` except `.example/.sample/.template/.dist`, private keys, credentials, agent configs), binary and non-UTF-8 files.
- Unknown JSON fields are rejected, so a typo (`n` for `count`) fails loudly.
- `verify` runs with `sh` in `root`, `pipefail` on, stderr merged, last 40 lines returned. Skipped on `dry_run`.
- `dry_run: true` or `diff: true` adds a unified diff (12 KB cap).

## probe defaults

200 chars per line, 16 KB total, 150 lines per read without `end`, 30 matches per search.
`pattern` is literal unless `"literal": false`; `glob` takes a string or a list; hidden files need
`"hidden": true`. Section headers (`== ...`) are never truncated.

## Limits

No file creation or deletion, no regex replacement in `apply`. Use your agent's write tool or a
script for those. Status: early, used daily by its author; friction notes live in `TRIAL.md`.

## Develop

```bash
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

## License

MIT
