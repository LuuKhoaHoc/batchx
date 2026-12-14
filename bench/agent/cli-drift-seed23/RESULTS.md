# Agentic edit eval

Model `cx/gpt-6-luna`, batchx batchx 0.5.3 sha256 f693025636b37c3b, patchloom 0.37.12 sha256 7bd5b7deb8c14ce9, vite @ 814120f, 6 tasks x 2 samples x 6 arms = 72 trials, 2026-12-14. Arms: batchx, edit, batchx-cli, patchloom-mcp, patchloom-cli, native; batchx surface `core`. Max 14 model turns per trial. Tokens are API usage summed over every turn (input is re-sent each turn).

| kind | arm | ok | turns | tool calls | tool errors | stale_file | tokens (in + out) | input | output | first-turn input |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| all | batchx | 12/12 | 5.67 | 4.67 | 0.67 | 0.67 | 10,743 | 10,472 | 270 | 1,110 |
| all | edit | 12/12 | 3.08 | 2.08 | 0 | 0 | 3,634 | 3,486 | 148 | 983 |
| all | batchx-cli | 12/12 | 3.83 | 2.83 | 0 | 0 | 5,625 | 5,401 | 223 | 1,201 |
| all | patchloom-mcp | 12/12 | 5.08 | 4.08 | 1 | 0 | 27,127 | 26,641 | 486 | 4,665 |
| all | patchloom-cli | 12/12 | 3.17 | 2.17 | 0 | 0 | 9,733 | 9,556 | 177 | 2,885 |
| all | native | 12/12 | 3.17 | 2.17 | 0 | 0 | 2,140 | 1,990 | 150 | 482 |
| drift | batchx | 12/12 | 5.67 | 4.67 | 0.67 | 0.67 | 10,743 | 10,472 | 270 | 1,110 |
| drift | edit | 12/12 | 3.08 | 2.08 | 0 | 0 | 3,634 | 3,486 | 148 | 983 |
| drift | batchx-cli | 12/12 | 3.83 | 2.83 | 0 | 0 | 5,625 | 5,401 | 223 | 1,201 |
| drift | patchloom-mcp | 12/12 | 5.08 | 4.08 | 1 | 0 | 27,127 | 26,641 | 486 | 4,665 |
| drift | patchloom-cli | 12/12 | 3.17 | 2.17 | 0 | 0 | 9,733 | 9,556 | 177 | 2,885 |
| drift | native | 12/12 | 3.17 | 2.17 | 0 | 0 | 2,140 | 1,990 | 150 | 482 |

Paired (same task and sample solved by `batchx` and `native`): 12 pairs.
batchx / native, median per pair: turns x2.04, tokens x5.99. Turns: batchx fewer in 0, equal in 4, more in 8; tokens: batchx fewer in 0 of 12.

Paired (same task and sample solved by `edit` and `native`): 12 pairs.
edit / native, median per pair: turns x1.0, tokens x1.75. Turns: edit fewer in 2, equal in 9, more in 1; tokens: edit fewer in 0 of 12.

Paired (same task and sample solved by `batchx-cli` and `native`): 12 pairs.
batchx-cli / native, median per pair: turns x1.17, tokens x2.45. Turns: batchx-cli fewer in 0, equal in 6, more in 6; tokens: batchx-cli fewer in 0 of 12.

Paired (same task and sample solved by `patchloom-mcp` and `native`): 12 pairs.
patchloom-mcp / native, median per pair: turns x1.5, tokens x11.22. Turns: patchloom-mcp fewer in 0, equal in 2, more in 10; tokens: patchloom-mcp fewer in 0 of 12.

Paired (same task and sample solved by `patchloom-cli` and `native`): 12 pairs.
patchloom-cli / native, median per pair: turns x1.0, tokens x4.53. Turns: patchloom-cli fewer in 2, equal in 9, more in 1; tokens: patchloom-cli fewer in 0 of 12.

Paired `batchx-cli` vs `edit` (both solved): 12 pairs, batchx-cli / edit median per pair: turns x1.33, tokens x1.65.

Paired `patchloom-mcp` vs `batchx` (both solved): 12 pairs, patchloom-mcp / batchx median per pair: turns x0.93, tokens x2.57.

Paired `patchloom-cli` vs `batchx-cli` (both solved): 12 pairs, patchloom-cli / batchx-cli median per pair: turns x0.75, tokens x1.57.

Paired `patchloom-mcp` vs `edit` (both solved): 12 pairs, patchloom-mcp / edit median per pair: turns x1.67, tokens x7.21.

Drift trials where the model's first write was recognised (the file was appended to before it): batchx 12/12, edit 12/12, batchx-cli 12/12, patchloom-mcp 12/12, patchloom-cli 12/12, native 12/12.

