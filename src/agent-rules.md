## Editing with batchx

- Read and edit through batchx by default: `probe` reads many files, line ranges and searches in one call, and `apply` writes every edit in one transaction (every op is checked first; a miss aborts with 0 files written). Your own single-file edit tool is only for one small change in one file.
- One request shape, as MCP arguments or as JSON on stdin for the CLI:
  `{"edits":[{"file":"src/a.ts","ops":[{"old":"foo(","new":"bar("},{"old":"oldName","new":"newName","count":"all","word":true},{"from":"function f() {","to":"\n}\n","new":"function f() {}\n"}]}],"verify":["pnpm tsc --noEmit"],"on_verify_fail":"revert"}`
  `ops` and `old` live inside an entry of `edits`, never at the top level; `file` (not `path`); `verify` is a list.
- Ops: exact `old` to `new`; add `count: N` when `old` repeats, `count: "all"` for every occurrence, `word: true` for an identifier rename. `before`/`after` insert next to `old`. `from`..`to` replaces a block named by its first and last line (`lines` only when `to` repeats). `if_match` is optional: use a tag you were given (a probe read, the last `after_tags`), never one you made up.
- Check in the same call: `verify` plus `on_verify_fail: "revert"`. Do not apply first and verify later.
- A failed call returns `retry` and, per error, `at` (the pointer of the op). Fix it with `{"resume":"<retry>","patch":[{"set":"/edits/0/ops/1/count","value":3}]}` instead of resending the payload; `patch` may also set `/verify` or append to an `ops` list with `/-`. After `stale_file`, `file_busy` or `changed_on_disk`, probe the file again first. `partial: true` writes the files that check out and lists the rest in `skipped`.
- No batchx MCP tools, or a server error such as `no workspace root`? Run the CLI with the same JSON on stdin: `batchx probe` / `batchx apply`; `root` defaults to the current directory. The CLI defaults to `on_verify_fail: "keep"`, so set `"revert"` yourself.
