# Batchx: what should be batched, and what must stay ordered?

2026-12-13, 12:46 ICT · [Plan](../2026-12-13-002-feat-grouped-replacements-plan.md) · [Measurements](../../../bench/README.md#grouped-replacements)

**Decision:** group requests for the agent, not independent writes to the same file. Use one ordered edit plan per file, validate the batch before writing, and run verification after publication. Prioritize lost updates over adding another edit syntax.

## How Hermes batches tools

Source read at `689d8e2` (2026-12-09). A bridge `tool_call` accepts up to ten entries per dispatch. Hermes expands local entries before persisting the new turn to retain ordinary per-tool handling. Connector-only batches keep their dispatcher.[1][2]

The planner preserves order across barriers. Two readers may overlap. A conflicting write closes the current parallel segment; an independent path-scoped write need not serialize every other operation. Interactive or otherwise unsafe calls stay sequential.[3]

For dependent steps, local `execute_code` keeps a Python kernel per owner. The model can filter intermediate results instead of reading every tool response.[4]

Local check: `tests/agent/test_tool_batch_segmentation.py` and `tests/agent/test_local_tool_batches.py` in a temporary home: 37 passed, one Windows-only skip on Linux. This tests dispatch, not crash recovery or cross-process locking. A Hermes batch is not evidence of an all-or-nothing file transaction. The benchmark's warm Python row is a template, not an end-to-end Hermes run.

## What developers reported

GitHub API snapshot: 198 distinct issue hits across 13 selected projects, 25 picked for edit relevance. Returned issues were created from 2026-09-14 through 2026-12-12 UTC. We checked issue titles and body excerpts, plus selected follow-up comments, not every full thread. Reports are leads, not verified current defects or a frequency survey. Stars indicate reach within this sample, not a global ranking or a measure of reliability. Patchloom is a direct comparison even though its repository is small.

| Project | Stars | Search hits reviewed at metadata level |
| --- | ---: | ---: |
| NousResearch/hermes-agent[30] | 271,223 | 30 |
| anomalyco/opencode[31] | 232,691 | 30 |
| openai/codex[32] | 138,131 | 30 |
| earendil-works/pi[33] | 126,923 | 23 |
| google-gemini/gemini-cli[34] | 109,936 | 3 |
| modelcontextprotocol/servers[41] | 92,799 | 9 |
| cline/cline[35] | 72,212 | 13 |
| Aider-AI/aider[36] | 50,458 | 7 |
| can1357/oh-my-pi[42] | 41,067 | 19 |
| ast-grep/ast-grep[39] | 17,111 | 1 |
| mikefarah/yq[40] | 16,505 | 1 |
| wonderwhy-er/DesktopCommanderMCP[37] | 10,598 | 2 |
| patchloom/patchloom[38] | 21 | 30 |

| Report or request (GitHub issue excerpts) | Implication for batchx (our interpretation) |
| --- | --- |
| Pi reported overlapping matches; Hermes reported escape correction choosing a different line.[10][5] | Reject ambiguity even when the first match looks exact. Suggestions must never become writes. |
| Cline reported two successes but one surviving edit; Pi reported hard-link aliases. MCP distinguished one process from two.[17][13][27] | Test two processes, hard links and a late writer separately. Scheduling by path alone cannot prove isolation. |
| Pi asked for a file-changed vs text-mismatch distinction and an explicit unchanged result. Aider reported success after a failed write.[11][14][19] | Return the actual write state, not just a success flag. A mismatch alone cannot prove a concurrent edit. |
| Codex users asked for duplicate-path and ordering docs. Pi asked for deliberate replace-all. Aider proposed preview before bulk provider requests.[8][12][18] | Document per-file order, use explicit counts, retain dry-run. Provider batching is a different job. |
| OpenCode reports concern indentation in reads and numeric replacements. Gemini CLI reports mention blank lines from fallback matching.[6][7][16] | Round-trip the exact anchor, including indentation; exercise numeric strings and final newlines. |
| Pi reported punctuation changes, Gemini CLI legacy encodings and ast-grep template-literal indentation.[9][15][23] | Compare bytes outside the target and refuse unsupported encodings rather than transcoding silently. |
| yq and MCP reports describe mixed line endings. Another MCP report describes truncation on a full disk.[24][26][25] | Test mixed endings separately from CRLF. Inject errors during temp preparation and publication. |
| Patchloom received reports about unknown fields and restore paths. A thread update marks the unknown-fields report resolved.[21][22] | Exercise rejection of misspelled fields and recheck path identity on restore. These are historical reports, not benchmark findings about the pinned binary. |
| Desktop Commander reported Windows write errors. Oh My Pi reports mention trimmed braces and stale line numbers.[20][28][29] | Add a Windows fixture before a portability claim. Do not remove repeated delimiters or trust line numbers without content checks. |

## Tested locally

Before this change the control rewrote `aaa` to `Xa` for `old: aa, new: X`. There are two starts, not one. The new CLI returns `overlapping_matches`, exit 2, unchanged bytes. The regression covers `old`, `from` and `to`. The new `replace` syntax groups ordered triples by directory and reuses staging, checks, verification and optional rollback. See `src/apply.rs`, `tests/cli.rs` and the linked generated tables for both Patchloom settings, warm Python and sparse-path controls.

## What to test next

1. **Lost updates.** A [two-process stress fixture](../../../bench/README.md#concurrent-writers) now reproduces two successful exits with a missing edit, in both default and durable modes. Serialize overlapping applies for now. A fix must preserve both disjoint edits or report an explicit conflict; test hard links and independent files separately.
2. **Failure reporting.** Inject prepare, rename and rollback failures. Compare every file with its original, staged or externally modified bytes; the response must match the state on disk. Keep diagnostics bounded and redacted.
3. **Repair and fidelity.** Distinguish a known changed snapshot from an absent anchor. Test mixed LF/CRLF, BOM, non-UTF-8, CJK punctuation, final newline, indentation and duplicate braces. Measure unnecessary rereads and wrong suggestions separately.
4. **Agent integration.** Benchmark one compact probe, one ordered apply and one bounded result against independent calls. Preserve stable operation ids in errors. Do not introduce a general Python execution service or a second scheduler without evidence.

Open questions: how often do agents generate valid tuples on the first attempt? Does compression hold on a second corpus with unrelated target paths? The current byte and token checks cannot answer either question.

## Sources

[1] https://github.com/NousResearch/hermes-agent/blob/689d8e262499766a5281af9cc439ee0163a8c3e4/agent/tool_call_batches.py
[2] https://github.com/NousResearch/hermes-agent/blob/689d8e262499766a5281af9cc439ee0163a8c3e4/tools/connectors/gateway/config.py
[3] https://github.com/NousResearch/hermes-agent/blob/689d8e262499766a5281af9cc439ee0163a8c3e4/agent/tool_dispatch_helpers.py
[4] https://github.com/NousResearch/hermes-agent/blob/689d8e262499766a5281af9cc439ee0163a8c3e4/tools/code_execution_tool.py
[5] https://github.com/NousResearch/hermes-agent/issues/137428
[6] https://github.com/anomalyco/opencode/issues/54400
[7] https://github.com/anomalyco/opencode/issues/53011
[8] https://github.com/openai/codex/issues/50549
[9] https://github.com/earendil-works/pi/issues/10655
[10] https://github.com/earendil-works/pi/issues/9697
[11] https://github.com/earendil-works/pi/issues/11943
[12] https://github.com/earendil-works/pi/issues/10214
[13] https://github.com/earendil-works/pi/issues/11244
[14] https://github.com/earendil-works/pi/issues/10854
[15] https://github.com/google-gemini/gemini-cli/issues/29751
[16] https://github.com/google-gemini/gemini-cli/issues/30606
[17] https://github.com/cline/cline/issues/15417
[18] https://github.com/Aider-AI/aider/issues/5889
[19] https://github.com/Aider-AI/aider/issues/5879
[20] https://github.com/wonderwhy-er/DesktopCommanderMCP/issues/956
[21] https://github.com/patchloom/patchloom/issues/2486
[22] https://github.com/patchloom/patchloom/issues/2467
[23] https://github.com/ast-grep/ast-grep/issues/3077
[24] https://github.com/mikefarah/yq/issues/2991
[25] https://github.com/modelcontextprotocol/servers/issues/5905
[26] https://github.com/modelcontextprotocol/servers/issues/5829
[27] https://github.com/modelcontextprotocol/servers/issues/5903
[28] https://github.com/can1357/oh-my-pi/issues/16799
[29] https://github.com/can1357/oh-my-pi/issues/15035
[30] https://github.com/NousResearch/hermes-agent
[31] https://github.com/anomalyco/opencode
[32] https://github.com/openai/codex
[33] https://github.com/earendil-works/pi
[34] https://github.com/google-gemini/gemini-cli
[35] https://github.com/cline/cline
[36] https://github.com/Aider-AI/aider
[37] https://github.com/wonderwhy-er/DesktopCommanderMCP
[38] https://github.com/patchloom/patchloom
[39] https://github.com/ast-grep/ast-grep
[40] https://github.com/mikefarah/yq
[41] https://github.com/modelcontextprotocol/servers
[42] https://github.com/can1357/oh-my-pi
