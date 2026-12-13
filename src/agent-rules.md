## Editing with batchx

- Probe the affected files as a group. On a large source file `outline: true` lists only its definitions, so you read just the block you need; `git_diff: true` re-checks your own changes in the same call. Use `hashlines: true` for line edits.
- Copy each file's `if_match` tag into the apply request. Hashline ops (`at_hash`, `from_hash` + `to_hash`, `insert_before`, `insert_after`) address the probed lines in any order; ops that touch the same lines abort the batch. Use literal anchors for small sub-line changes.
- A successful `apply` returns `after_tags`, the new `if_match` of each written file, so a follow-up edit or a fix after a failed `verify` needs no probe. `return_hashlines: true` also returns the tagged lines around what changed.
- Combine related file changes in one `apply`. Never retry `stale_file`, `file_busy` or `changed_on_disk` without probing again.
- Check the diff and run targeted tests. Do not treat an aborted batch as a successful edit.
