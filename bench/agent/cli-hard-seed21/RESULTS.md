# Agentic edit eval

Model `cx/gpt-6-luna`, batchx batchx 0.5.3 sha256 f693025636b37c3b, patchloom 0.37.12 sha256 7bd5b7deb8c14ce9, vite @ 814120f, 24 tasks x 2 samples x 6 arms = 288 trials, 2026-12-14. Arms: batchx, edit, batchx-cli, patchloom-mcp, patchloom-cli, native; batchx surface `core`. Max 14 model turns per trial. Tokens are API usage summed over every turn (input is re-sent each turn).

| kind | arm | ok | turns | tool calls | tool errors | stale_file | tokens (in + out) | input | output | first-turn input |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| all | batchx | 47/48 | 3.75 | 2.75 | 0.38 | 0.08 | 7,822 | 7,392 | 431 | 1,257 |
| all | edit | 48/48 | 2.71 | 1.71 | 0.25 | 0 | 3,792 | 3,512 | 281 | 1,138 |
| all | batchx-cli | 47/48 | 3.46 | 2.46 | 0 | 0 | 6,089 | 5,625 | 463 | 1,348 |
| all | patchloom-mcp | 45/48 | 6.92 | 6 | 0.79 | 0 | 41,892 | 40,992 | 899 | 4,820 |
| all | patchloom-cli | 47/48 | 3.02 | 2.02 | 0 | 0 | 10,194 | 9,800 | 393 | 3,032 |
| all | native | 48/48 | 6.9 | 5.9 | 0.02 | 0 | 8,337 | 7,933 | 405 | 637 |
| bulk | batchx | 12/12 | 3.08 | 2.08 | 0 | 0 | 7,505 | 6,701 | 804 | 1,549 |
| bulk | edit | 12/12 | 2 | 1 | 0 | 0 | 3,958 | 3,415 | 542 | 1,422 |
| bulk | batchx-cli | 12/12 | 2.5 | 1.5 | 0 | 0 | 6,093 | 5,267 | 826 | 1,640 |
| bulk | patchloom-mcp | 10/12 | 8.08 | 7.42 | 1.58 | 0 | 55,499 | 54,052 | 1,446 | 5,104 |
| bulk | patchloom-cli | 12/12 | 2 | 1 | 0 | 0 | 7,979 | 7,318 | 661 | 3,324 |
| bulk | native | 12/12 | 13 | 12 | 0 | 0 | 19,776 | 19,031 | 745 | 921 |
| verify | batchx | 11/12 | 4.42 | 3.42 | 1.17 | 0 | 13,237 | 12,673 | 564 | 1,268 |
| verify | edit | 12/12 | 2.25 | 1.25 | 0.92 | 0 | 3,242 | 2,973 | 270 | 1,171 |
| verify | batchx-cli | 12/12 | 3.42 | 2.42 | 0 | 0 | 6,412 | 5,852 | 560 | 1,359 |
| verify | patchloom-mcp | 11/12 | 10.67 | 9.67 | 1 | 0 | 65,457 | 64,203 | 1,254 | 4,853 |
| verify | patchloom-cli | 12/12 | 3.5 | 2.5 | 0 | 0 | 12,240 | 11,718 | 522 | 3,043 |
| verify | native | 12/12 | 7.08 | 6.08 | 0 | 0 | 8,169 | 7,649 | 520 | 670 |
| config | batchx | 12/12 | 3 | 2 | 0 | 0 | 3,979 | 3,821 | 158 | 1,109 |
| config | edit | 12/12 | 3 | 2 | 0 | 0 | 3,571 | 3,423 | 148 | 982 |
| config | batchx-cli | 12/12 | 4.5 | 3.5 | 0 | 0 | 6,836 | 6,554 | 282 | 1,200 |
| config | patchloom-mcp | 12/12 | 4.25 | 3.25 | 0.25 | 0 | 21,901 | 21,485 | 416 | 4,664 |
| config | patchloom-cli | 12/12 | 3 | 2 | 0 | 0 | 9,268 | 9,068 | 200 | 2,884 |
| config | native | 12/12 | 3.67 | 2.67 | 0 | 0 | 2,586 | 2,414 | 172 | 481 |
| drift | batchx | 12/12 | 4.5 | 3.5 | 0.33 | 0.33 | 6,568 | 6,371 | 197 | 1,104 |
| drift | edit | 12/12 | 3.58 | 2.58 | 0.08 | 0 | 4,399 | 4,236 | 163 | 977 |
| drift | batchx-cli | 11/12 | 3.42 | 2.42 | 0 | 0 | 5,013 | 4,827 | 186 | 1,195 |
| drift | patchloom-mcp | 12/12 | 4.67 | 3.67 | 0.33 | 0 | 24,710 | 24,230 | 480 | 4,659 |
| drift | patchloom-cli | 11/12 | 3.58 | 2.58 | 0 | 0 | 11,287 | 11,097 | 190 | 2,879 |
| drift | native | 12/12 | 3.83 | 2.83 | 0.08 | 0 | 2,819 | 2,638 | 181 | 476 |

Paired (same task and sample solved by `batchx` and `native`): 47 pairs.
batchx / native, median per pair: turns x0.75, tokens x1.4. Turns: batchx fewer in 30, equal in 9, more in 8; tokens: batchx fewer in 17 of 47.

Paired (same task and sample solved by `edit` and `native`): 48 pairs.
edit / native, median per pair: turns x0.75, tokens x1.23. Turns: edit fewer in 33, equal in 14, more in 1; tokens: edit fewer in 22 of 48.

Paired (same task and sample solved by `batchx-cli` and `native`): 47 pairs.
batchx-cli / native, median per pair: turns x0.75, tokens x1.6. Turns: batchx-cli fewer in 25, equal in 15, more in 7; tokens: batchx-cli fewer in 20 of 47.

Paired (same task and sample solved by `patchloom-mcp` and `native`): 45 pairs.
patchloom-mcp / native, median per pair: turns x1.08, tokens x7.29. Turns: patchloom-mcp fewer in 10, equal in 11, more in 24; tokens: patchloom-mcp fewer in 2 of 45.

Paired (same task and sample solved by `patchloom-cli` and `native`): 47 pairs.
patchloom-cli / native, median per pair: turns x0.75, tokens x3.26. Turns: patchloom-cli fewer in 31, equal in 14, more in 2; tokens: patchloom-cli fewer in 16 of 47.

Paired `batchx-cli` vs `edit` (both solved): 47 pairs, batchx-cli / edit median per pair: turns x1.33, tokens x1.67.

Paired `patchloom-mcp` vs `batchx` (both solved): 44 pairs, patchloom-mcp / batchx median per pair: turns x1.33, tokens x5.18.

Paired `patchloom-cli` vs `batchx-cli` (both solved): 46 pairs, patchloom-cli / batchx-cli median per pair: turns x1.0, tokens x1.82.

Paired `patchloom-mcp` vs `edit` (both solved): 45 pairs, patchloom-mcp / edit median per pair: turns x1.67, tokens x6.02.

Drift trials where the model's first write was recognised (the file was appended to before it): batchx 12/12, edit 12/12, batchx-cli 11/12, patchloom-mcp 12/12, patchloom-cli 11/12, native 12/12.

Failed trials:

- `bulk-01` patchloom-mcp s1: ended turn_cap, turns 14, extra files [], missing ['packages/vite/src/node/constants.ts']
- `bulk-05` patchloom-mcp s1: ended turn_cap, turns 14, extra files [], missing ['packages/vite/src/node/server/middlewares/static.ts', 'packages/vite/src/node/ssr/runtime/serverModuleRunner.ts']
- `drift-01` batchx-cli s0: ended done, turns 3, extra files [], missing []
- `drift-02` patchloom-cli s1: ended done, turns 7, extra files [], missing []
- `verify-01` patchloom-mcp s0: ended done, turns 8, extra files ['packages/vite/src/node/build.ts', 'packages/vite/src/node/plugins/workerImportMetaUrl.ts', 'packages/vite/src/node/server/middlewares/indexHtml.ts', 'packages/vite/src/node/server/ws.ts'], missing []
- `verify-05` batchx s0: ended done, turns 7, extra files ['packages/vite/src/node/index.ts', 'packages/vite/src/node/plugins/resolve.ts', 'packages/vite/src/node/server/middlewares/static.ts', 'packages/vite/src/node/server/sourcemap.ts'], missing []
