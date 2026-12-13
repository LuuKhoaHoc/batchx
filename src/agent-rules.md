## Editing with batchx

- Probe the affected files as a group; use `hashlines: true` for line edits.
- Copy each file's `if_match` tag into the apply request. Put non-overlapping hashline edits first, bottom to top. Use literal anchors for small sub-line changes.
- Combine related file changes in one `apply`. Never retry `stale_file`, `file_busy` or `changed_on_disk` without probing again.
- Check the diff and run targeted tests. Do not treat an aborted batch as a successful edit.
