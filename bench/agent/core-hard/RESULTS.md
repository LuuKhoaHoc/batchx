# Agentic edit eval

Model `cx/gpt-6-luna`, batchx batchx 0.5.0, vite @ 814120f, 48 tasks x 2 samples x 3 arms = 288 trials, 2026-12-13. Arms: batchx, edit, native; batchx surface `core`. Max 14 model turns per trial. Tokens are API usage summed over every turn (input is re-sent each turn).

| kind | arm | ok | turns | tool calls | tool errors | stale_file | tokens (in + out) | input | output | first-turn input |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| all | batchx | 94/96 | 3.44 | 2.44 | 0.28 | 0 | 8,025 | 7,629 | 396 | 1,102 |
| all | edit | 96/96 | 2.68 | 1.68 | 0.27 | 0 | 3,330 | 3,053 | 277 | 983 |
| all | native | 96/96 | 6.44 | 5.44 | 0.01 | 0 | 7,859 | 7,466 | 394 | 636 |
| bulk | batchx | 23/24 | 3.12 | 2.12 | 0.04 | 0 | 8,529 | 7,704 | 825 | 1,387 |
| bulk | edit | 24/24 | 2 | 1 | 0 | 0 | 3,629 | 3,090 | 540 | 1,260 |
| bulk | native | 24/24 | 13.04 | 12.04 | 0 | 0 | 20,198 | 19,446 | 752 | 921 |
| verify | batchx | 23/24 | 3.92 | 2.92 | 1.08 | 0 | 15,318 | 14,868 | 449 | 1,133 |
| verify | edit | 24/24 | 2.46 | 1.46 | 1 | 0 | 3,252 | 2,979 | 273 | 1,036 |
| verify | native | 24/24 | 5.58 | 4.58 | 0 | 0 | 6,272 | 5,773 | 499 | 668 |
| config | batchx | 24/24 | 3 | 2 | 0 | 0 | 3,490 | 3,333 | 156 | 947 |
| config | edit | 24/24 | 3.04 | 2.04 | 0.04 | 0 | 3,145 | 2,992 | 153 | 820 |
| config | native | 24/24 | 3.71 | 2.71 | 0 | 0 | 2,617 | 2,446 | 171 | 481 |
| drift | batchx | 24/24 | 3.71 | 2.71 | 0 | 0 | 4,763 | 4,608 | 154 | 941 |
| drift | edit | 24/24 | 3.21 | 2.21 | 0.04 | 0 | 3,296 | 3,153 | 143 | 814 |
| drift | native | 24/24 | 3.42 | 2.42 | 0.04 | 0 | 2,350 | 2,196 | 153 | 475 |

Paired (same task and sample solved by `batchx` and `native`): 94 pairs.
batchx / native, median per pair: turns x0.75, tokens x1.27. Turns: batchx fewer in 54, equal in 25, more in 15; tokens: batchx fewer in 30 of 94.

Paired (same task and sample solved by `edit` and `native`): 96 pairs.
edit / native, median per pair: turns x0.75, tokens x1.08. Turns: edit fewer in 62, equal in 31, more in 3; tokens: edit fewer in 45 of 96.

Failed trials:

- `s21-verify-05` batchx s0: ended done, turns 6, extra files ['packages/vite/src/node/index.ts', 'packages/vite/src/node/plugins/resolve.ts', 'packages/vite/src/node/server/middlewares/static.ts', 'packages/vite/src/node/server/sourcemap.ts'], missing []
- `s22-bulk-05` batchx s0: ended done, turns 3, extra files [], missing []
