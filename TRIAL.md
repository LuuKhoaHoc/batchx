# batchx trial log

Started 2026-12-12. One line per real use that hit friction: date, command, what happened, what
would have helped. Review after a few weeks to decide what to build next (or to drop the tool).

## Usage limits

- `delete` / `rename` require a probe snapshot. Persistent undo is opt-in via `journal: true`.
- Regex replacement requires an explicit match bound and treats `new` as literal (no capture expansion).
- Undo is bound to the inode batchx wrote, so after `undo` an older transaction that touched the same file reports `undo_aborted` instead of walking back further.

## Log

- 2026-12-12 · apply · typo inside a long markdown line got "nothing is close" → fixed with windowed partial matching.
- 2026-12-12 · apply from execute_code · `batchx` not found: kernel PATH lacks `~/.cargo/bin` → symlinked into `~/.local/bin`.
- 2026-12-13 · apply (hashline) · agents list line edits top to bottom, and `hashline_order` rejected them → ops now resolve together on the probed snapshot in any order; overlaps abort (`hashline_overlap`), `insert_before`/`insert_after` added, mismatch hints name the moved line.
- 2026-12-13 · mcp · `--root` per repo blocked one global config, and `tx_id` had no MCP undo → roots from `roots/list` (cwd fallback), `undo` and `tx_list` tools; CLI `undo --last|--list|--dry-run`.
