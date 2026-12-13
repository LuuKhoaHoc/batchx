# batchx trial log

Started 2026-12-12. One line per real use that hit friction: date, command, what happened, what
would have helped. Review after a few weeks to decide what to build next (or to drop the tool).

## Usage limits

- `delete` / `rename` require a probe snapshot. Persistent undo is opt-in via `journal: true`.
- Regex replacement requires an explicit match bound and treats `new` as literal (no capture expansion).

## Log

- 2026-12-12 · apply · typo inside a long markdown line got "nothing is close" → fixed with windowed partial matching.
- 2026-12-12 · apply from execute_code · `batchx` not found: kernel PATH lacks `~/.cargo/bin` → symlinked into `~/.local/bin`.
