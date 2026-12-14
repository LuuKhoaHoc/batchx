## Editing with batchx

- Read and edit through batchx by default: `probe` reads many files, line ranges and searches in one call, and `apply` writes every edit in one transaction. Your own single-file edit tool is only for one small change in one file.
- Put related changes in one `apply`: every op is checked before any file is written, and a miss aborts the whole batch, so a failed `apply` changed nothing.
- `if_match` is optional. Use only a tag you were given (a probe read or the last `apply`'s `after_tags`), never one you made up. After `stale_file`, `file_busy` or `changed_on_disk`, read the file again before retrying.
- Prefer exact `old` text; add `count` when it repeats, or `from`/`to` for a block.
- To check the result and undo it on failure, put the command in the same `apply`: `verify` plus `on_verify_fail: "revert"`. Do not apply first and verify later.
- No batchx MCP tools, or a server error such as `no workspace root`? Run the CLI with the same JSON on stdin: `batchx probe` / `batchx apply`; `root` defaults to the current directory. The CLI defaults to `on_verify_fail: "keep"`, so set `"revert"` yourself.
