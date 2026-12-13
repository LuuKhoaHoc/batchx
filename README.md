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
| `apply` | JSON | one line of JSON | every anchor in every file asserted in memory before any write; all mismatches reported at once with `matches_at` / `missing_line` / `nearest`; refuses if a file changed on disk meanwhile; temp file + rename (mode kept; `durable` adds fsync); CRLF kept; fail-fast `verify` with `{touched}`, and `on_verify_fail: "revert"` puts every file back when it fails |
| `diff-safe A B` | args | unified diff | secret-looking lines and token shapes redacted; a missing file prints nothing |

`batchx example apply|probe` print request templates; `batchx schema apply|probe` prints the request as JSON Schema (a model that reads it writes a valid request the first time).

## Install

```bash
cargo install --git https://github.com/LuuKhoaHoc/batchx --locked
```

Requires Rust 1.88+. Prebuilt binaries for Linux (x86_64, aarch64) and macOS (Apple silicon, Intel)
are attached to each [release](https://github.com/LuuKhoaHoc/batchx/releases) once a `v*` tag is
pushed, with a `.sha256` next to each archive:

```bash
v=v0.3.0; t=x86_64-unknown-linux-gnu     # or aarch64-unknown-linux-gnu, aarch64-apple-darwin, x86_64-apple-darwin
curl -fsSL "https://github.com/LuuKhoaHoc/batchx/releases/download/$v/batchx-$v-$t.tar.gz" | tar -xz --strip-components=1 -C ~/.local/bin "batchx-$v-$t/batchx"
```

Windows is not supported: `verify` commands run through `sh -c`. Some agent sandboxes (for example a Python tool kernel) run with a PATH that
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

`from` must match exactly once; the range runs to a `to` after it, inclusive. Every `to` after
`from` is a candidate end, and `lines` (how many lines the block covers) picks the one that spans
that many lines, so a closer like `}` that also occurs earlier no longer ends the range early and a
count that fits none is refused (measured in `bench/`, F8). `lines` can be left out when `to`
occurs exactly once after `from` and the block is at most 40 lines; an ambiguous `to`, or a longer
span, is refused with the candidate end lines listed, so a miscount or an overrun never edits
silently.

### JSON edits, new files and rollback

Three more things an entry can do, all inside the same all-or-nothing transaction:

```json
{ "file": "package.json", "ops": [
  { "set": "/scripts/lint", "value": "eslint ." },
  { "delete": "/scripts/old" },
  { "set": "/files/-", "value": "lib" } ] }
{ "file": "src/new.ts", "create": "export const x = 1;\n" }
```

- **JSON ops** (`set` + `value`, `delete`) address a member by JSON Pointer (RFC 6901, so keys that
  contain dots work: `/a.b`, and `~1` stands for `/`). Only that member's bytes change: the rest of
  the file keeps its formatting, key order and line endings, so the diff is one line where
  `json.load`/`json.dump` rewrites the file. Missing parents are created, `/-` appends to an
  array, `"value": null` is a value. Every edit is re-parsed and compared with the same edit on
  the parsed document before it is accepted. JSON only (no comments, YAML or TOML).
- **`create`** writes a new file (parent directories included, mode 0644); it refuses a path that
  exists, escapes `root`, is a secret file or has NUL bytes.
- **`on_verify_fail: "revert"`** restores every file and deletes the created ones (and the
  directories batchx made) when a verify command fails, so a failing check leaves the tree as it
  was. A file that no longer holds what batchx wrote, because `prettier --write` or another agent
  changed it, is left alone and listed in `not_reverted`. The default `keep` leaves the edit for a
  fix-forward. A write that fails halfway is rolled back the same way.

A success is one short line:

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

### Reuse one action across files

Use `each` instead of `edits` when the same action applies to several known anchors:

```json
{
  "root": "/path/to/repo",
  "each": [
    { "after": " // checked", "at": [["src/a.ts", "const a = read();"], ["src/b.ts", "const b = read();"]] },
    { "below": "// Keep in sync.", "at": [["src/a.ts", "  const ready = true;"]] }
  ],
  "verify": ["git diff --stat"]
}
```

Each group takes one of `new`, `before`, `after`, or `below`. `below` inserts one line with the same indentation as its anchor; copy the whole line, without its newline. Targets must match once, in order per file. A repeated file/anchor pair (even under an alias such as `./src/a.ts`), a missing or ambiguous anchor, or a partial line with `below` aborts before any write. Use `edits` when you need JSON pointers, ranges, new files, or a match count other than one.

### Probe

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

Measured with real execution on a vite v6.0.0 checkout (batchx 0.3.0 @ 16971ad-dirty), against parallel tool calls, a naive Python script and the asserted-transaction Python template agents use today. Every suite below runs real commands on real files; only the "model in the loop" one has an LLM in it. Tokens are GPT-tokenizer counts. Method, every table and the caveats: [bench/README.md](bench/README.md); reproduce with `uv run --with tiktoken python bench/bench.py`.

- **Safety.** With 2 of 3 anchors stale, batchx left 0 files modified; parallel edit calls and a naive script left 1. A naive script replaced an ambiguous anchor in 2 places; batchx replaced 0. An LF anchor on a CRLF file changed 2 lines with batchx and 276 (the whole file) with a naive script.
- **Repair hints.** On a drifted anchor: prose fragment, batchx 146 right, 2 listed, 2 none of 150 vs 78 right, 66 none, 6 wrong of 150 for the template's difflib hint; two-line anchor with the typo in line 2, batchx 149 right, 1 listed of 150 vs 0 right, 150 wrong of 150. patchloom's `did you mean` text, whole line: 84 right, 66 none of 150 (an indented anchor with a typo got none where the same line unindented got a suggestion, checked by hand on one line; not classified for all 66); fragment: 0 right, 149 none, 1 wrong of 150; two-line: 5 right, 123 none, 22 wrong of 150.
- **Apply cost.** 100 files: 44 ms by default (490 ms with `durable: true`), 54 ms for the template in a cold Python process, 27 ms in a warm kernel. Result read back: 720 tokens (mostly the `git diff --stat` verify output; 24 with `verify_output: "on_fail"`) vs 1615 for the template.
- **Probe.** One call instead of 8; 26 ms vs 37 ms (shell chain) and 67 ms (cold Python); 3766 tokens read vs 8315 for an uncapped chain.
- **Block edits.** Naming a 20-line block by its first and last line: 2251 tokens vs 5854 when it shrinks to 3 lines, 6184 vs 9787 when it is rewritten at the same length. A `to` that also occurs earlier must not cut the range short: `lines` picks the `to` that spans that many lines, and without it an ambiguous `to` is refused (measured, F8).
- **Versus patchloom 0.37.11** (default settings unless noted). 2 of 3 anchors stale: patchloom modified 1 file(s) and reported 0 errors; with `require_change` + `unique` on every op it modified 0 and stopped at the first failure. Ambiguous anchor: replaced in 2 places by default, 0 with `unique`. `../` path and `.env` edits succeed by default; `--contain` refuses the path. CRLF is handled. Tokens written, 100 edits: 7051 vs batchx 7111; apply, 100 files: 66 ms vs 44 ms. It also does structured JSON/YAML/TOML, markdown and AST edits, `undo` and MCP, which batchx does not.
- **Shared edits.** `each` with `below` used 32.4% to 48.2% fewer request tokens and took 32.7% to 43.4% less median wall time on the suffix and line-insertion fixtures. [Method, timings and limits](bench/README.md#shared-edits-each-against-patchloom-tx).
- **Rollback.** A verify command failed after 3 files were edited: batchx `keep` left 3 modified, `revert` left 0 in 1 call; patchloom left 3 modified and needed `undo --apply` (2 calls) to get back, with its backup written into the working tree as 5 untracked files until then. ([details](bench/README.md#rollback-after-a-failed-verify-on_verify_fail)).
- **JSON by key.** One-key edit on 287 real JSON files: 1343 changed lines in total with batchx (right in 287/287), 1518 with a `json.load`/`json.dump` script (24 files rewritten beyond the edit, worst +18 lines), 1516 with patchloom `doc.set` (right in 285/287). 24 edits on a synthetic i18n catalog: 458 tokens written vs 875 for the script and 653 for patchloom, which ran in 6.5 ms vs 8.8 ms for batchx. Keys that contain dots (flat i18n catalogs): patchloom's dot selectors produced a **wrong** file with exit 0; batchx addresses them as `/a.b`. ([details](bench/README.md#json-edits-by-key)).
- **Model in the loop** (same tasks and file excerpts, each tool's own docs, up to 2 attempts, 90 trials per approach; intervals and per-kind table in [bench/README.md](bench/README.md#model-in-the-loop)). `cx/gpt-6-luna`: batchx right after repair 84/90 (81 on the first try, 6 wrong but accepted); python-skill 81/90, patchloom 84/90, native-edit 82/90; `cx/gpt-5.6-luna`: batchx right after repair 87/90 (86 on the first try, 3 wrong but accepted); python-skill 81/90, patchloom 83/90, native-edit 85/90. Differences of a few trials are inside the intervals. Block edits by `from`/`to` are where first-try results differ most between tools (see Not a win).
- **Not a win.** Request size grows with the edit text, not the tool: 100 replace edits cost 7111 tokens vs 6896 (naive script) and 7630 (template); the `after` op cuts 100 insertions to 4247 tokens (replace form 5528, template 6051). With a model in the loop, `cx/gpt-6-luna` got block edits right first try 10/15 with batchx vs 12/15 with patchloom; `cx/gpt-5.6-luna` got block edits right first try 13/15 with batchx vs 12/15 with patchloom (the `lines` count is still the guard). Letting `lines` pick among several `to` matches moved batchx block first-try from 21/30 to 23/30 over the two models, which is inside run-to-run noise: patchloom's own block row moved from 27/30 to 24/30 between the same two runs. Echoing the diff back after a successful apply was probed and dropped: shown only the diff, a model flagged 41 of 51 wrong edits but also 255 of 667 right ones (14% of its flags were correct). A warm Python kernel is still 38% faster than batchx at 100 files. Model latency is not measured.
- **Since batchx 0.2.0 @ 6e29ae3-dirty.** 100-file apply 46 ms to 44 ms, result read back 720 to 720 tokens ([details](bench/README.md#change-since-the-previous-release)).
<!-- bench:end -->

## Exit codes

`0` ok · `1` bad request or IO · `2` aborted before any write · `3` verify failed (files stay written; with `on_verify_fail: "revert"` they are restored, see `reverted` in the result)

## apply semantics

- Ops run in order per file; several entries for the same file merge into one buffer.
- `count` (default 1) must equal the exact number of matches.
- LF anchors on a pure-CRLF file are converted so the file keeps CRLF.
- Blocked: paths outside `root`, `.git/` internals, secret files (`.env*` except `.example/.sample/.template/.dist`, private keys, credentials, agent configs), binary and non-UTF-8 files.
- Unknown JSON fields are rejected, so a typo (`n` for `count`) fails loudly.
- An op needs `old` plus exactly one of `new`, `before`, `after`, or `from` + `to` + `new` (+ `lines`); the forms cannot be mixed. `after`/`before` and ranges work on CRLF files too. Range errors: `range_to_not_found`, `range_to_ambiguous` and `range_needs_lines` (no `lines` given), `range_lines_mismatch` (reports where each candidate span ends).
- JSON ops: `set`/`delete` take a JSON Pointer; errors are `json_parse_error` (with line and column), `json_bad_pointer`, `json_path_missing`, `json_path_blocked`, `json_duplicate_key` (the pointer hits a key that appears twice; use a text op) and `empty_or_noop`. New objects and arrays are written multi-line with the file's own indent; a new array of short scalars stays on one line. A JSON op and a text op can share one file's `ops`.
- `create`: `already_exists`, `create_with_ops`, `binary_content`, `duplicate_file`, `parent_not_a_directory`, `outside_root`, `blocked_secret_file`.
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

No file deletion or rename, no regex replacement, no YAML/TOML edits in `apply`. Use your agent's
tools or a script for those. For AST-aware edits, structured YAML/TOML and an `undo` history,
look at [patchloom](https://github.com/patchloom/patchloom); batchx is the narrow, guarded text-and-JSON transaction (compared in `bench/`). Status: early, used daily by its author; friction notes live in `TRIAL.md`.

## Develop

```bash
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

## License

MIT
