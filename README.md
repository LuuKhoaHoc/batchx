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
| `apply` | JSON | one line of JSON | every anchor in every file asserted in memory before any write; all mismatches reported at once with `matches_at` / `missing_line` / `nearest`; refuses if a file changed on disk meanwhile; temp file + rename (mode kept; `durable` adds fsync); CRLF kept; fail-fast `verify` with `{touched}` |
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
        "new": "const ready = Boolean(open && record && !loading);" },
      { "old": "import { a } from './a';", "after": "\nimport { b } from './b';" }
    ] },
    { "file": "src/b.ts", "ops": [ { "old": "export function useX(", "new": "export function useX(\n  // ...\n" } ] }
  ],
  "verify": ["npx prettier --check {touched}", "git diff --stat"]
}
EOF
```

From an agent, build the request in code (`json.dumps` in Python) rather than hand-escaping
multi-line anchors into JSON.

An op takes exactly one of `new` (replace the anchor), `after` or `before` (insert next to it;
the anchor stays byte-identical and is not written a second time). Or it is a range op that
names a long block by its first and last line instead of retyping it:

```json
{ "from": "export function old() {", "to": "\n}\n", "new": "export function old() {\n  return 1;\n}\n", "lines": 12 }
```

`from` must match exactly once; the range runs to the first `to` after it, inclusive. `lines`
is required and must equal how many lines that span covers: a `to` that also occurs earlier
would otherwise end the range early and leave the rest of the old block behind, so it is
refused instead (measured in `bench/`, F8). The price is that the model has to count the
block's lines. A success is one short line:

```json
{"status":"applied","files_written":2,"replacements":3,"verify":[{"exit":0,"tail":"npx output..."}]}
```

When an anchor drifted, nothing is written and the error says where to look:

```json
{
  "status": "aborted",
  "files_written": 0,
  "errors": [
    {
      "file": "SKILL.md", "op": 0, "kind": "count_mismatch", "expected": 1, "actual": 0,
      "missing_line": "The unit of work is the **question set**, not teh file.",
      "nearest": { "line": 2, "text": "The unit of work is the **question set**, not the file. Before each call, list every fact.", "ratio": 0.74 },
      "hint": "anchor line not found: see `nearest` (line numbers follow earlier ops in this file)"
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

<!-- bench:start -->
## Benchmarks

Measured with real execution on a vite v6.0.0 checkout (batchx 0.2.0 @ 6e29ae3-dirty), against parallel tool calls, a naive Python script and the asserted-transaction Python template agents use today. No LLM in the loop; tokens are GPT-tokenizer counts. Method, every table and the caveats: [bench/README.md](bench/README.md); reproduce with `uv run --with tiktoken python bench/bench.py`.

- **Safety.** With 2 of 3 anchors stale, batchx left 0 files modified; parallel edit calls and a naive script left 1. A naive script replaced an ambiguous anchor in 2 places; batchx replaced 0. An LF anchor on a CRLF file changed 2 lines with batchx and 276 (the whole file) with a naive script.
- **Repair hints.** On a drifted anchor: prose fragment, batchx 146 right, 2 listed, 2 none of 150 vs 78 right, 66 none, 6 wrong of 150 for the template's difflib hint; two-line anchor with the typo in line 2, batchx 149 right, 1 listed of 150 vs 0 right, 150 wrong of 150. patchloom's `did you mean` text, whole line: 84 right, 66 none of 150 (an indented anchor with a typo got none where the same line unindented got a suggestion, checked by hand on one line; not classified for all 66); fragment: 0 right, 149 none, 1 wrong of 150; two-line: 5 right, 123 none, 22 wrong of 150.
- **Apply cost.** 100 files: 46 ms by default (467 ms with `durable: true`), 56 ms for the template in a cold Python process, 27 ms in a warm kernel. Result read back: 720 tokens (mostly the `git diff --stat` verify output; 24 with `verify_output: "on_fail"`) vs 1615 for the template.
- **Probe.** One call instead of 8; 30 ms vs 40 ms (shell chain) and 75 ms (cold Python); 3766 tokens read vs 8315 for an uncapped chain.
- **Block edits.** Naming a 20-line block by its first and last line: 2251 tokens vs 5854 when it shrinks to 3 lines, 6184 vs 9787 when it is rewritten at the same length. A `to` that also occurs earlier would cut the range short; `lines` is required and makes that a refusal (measured, F8), at the price of the model counting the block.
- **Versus patchloom 0.37.11** (default settings unless noted). 2 of 3 anchors stale: patchloom modified 1 file(s) and reported 0 errors; with `require_change` + `unique` on every op it modified 0 and stopped at the first failure. Ambiguous anchor: replaced in 2 places by default, 0 with `unique`. `../` path and `.env` edits succeed by default; `--contain` refuses the path. CRLF is handled. Tokens written, 100 edits: 7051 vs batchx 7111; apply, 100 files: 68 ms vs 46 ms. It also does structured JSON/YAML/TOML, markdown and AST edits, `undo` and MCP, which batchx does not.
- **Not a win.** Request size grows with the edit text, not the tool: 100 replace edits cost 7111 tokens vs 6896 (naive script) and 7630 (template); the `after` op cuts 100 insertions to 4247 tokens (replace form 5528, template 6051). A warm Python kernel is still 42% faster than batchx at 100 files. Model latency is not measured.
- **Since batchx 0.1.0 @ 6e29ae3.** 100-file apply 443 ms to 46 ms, result read back 6149 to 720 tokens ([details](bench/README.md#change-since-the-previous-release)).
<!-- bench:end -->

## Exit codes

`0` ok · `1` bad request or IO · `2` aborted before any write · `3` verify failed (files were written)

## apply semantics

- Ops run in order per file; several entries for the same file merge into one buffer.
- `count` (default 1) must equal the exact number of matches.
- LF anchors on a pure-CRLF file are converted so the file keeps CRLF.
- Blocked: paths outside `root`, `.git/` internals, secret files (`.env*` except `.example/.sample/.template/.dist`, private keys, credentials, agent configs), binary and non-UTF-8 files.
- Unknown JSON fields are rejected, so a typo (`n` for `count`) fails loudly.
- An op needs `old` plus exactly one of `new`, `before`, `after`, or `from` + `to` + `new` + `lines`; the forms cannot be mixed. `after`/`before` and ranges work on CRLF files too. Range errors: `range_to_not_found`, `range_lines_mismatch` (reports where the span actually runs).
- `verify_output: "on_fail"` returns a verify command's output only when it failed (default `always`).
- `verify` runs with `sh` in `root`, `pipefail` on, stderr merged, last 40 lines returned; a command is echoed only when it fails. Skipped on `dry_run`.
- `dry_run: true` returns the per-file listing and a unified diff (12 KB cap); `diff: true` adds the diff to a real apply. A plain success has neither.
- Files are written by temp file + rename without fsync, so a power cut can lose the whole batch but never half of one file. Set `"durable": true` to fsync every file and its directory first (roughly 10x slower at 100 files, see `bench/`).
- The `nearest` hint compares whitespace-collapsed text, scores a fragment of a long line against its best window, prefers the candidate whose neighbouring lines match the anchor's, lists tied lines in `also_at`, and is omitted when the anchor line has under 10 non-space characters (a wrong guess costs more than none).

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
