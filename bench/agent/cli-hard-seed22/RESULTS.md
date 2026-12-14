# Agentic edit eval

Model `cx/gpt-6-luna`, batchx batchx 0.5.3 sha256 f693025636b37c3b, patchloom 0.37.12 sha256 7bd5b7deb8c14ce9, vite @ 814120f, 24 tasks x 2 samples x 6 arms = 288 trials, 2026-12-14. Arms: batchx, edit, batchx-cli, patchloom-mcp, patchloom-cli, native; batchx surface `core`. Max 14 model turns per trial. Tokens are API usage summed over every turn (input is re-sent each turn).

| kind | arm | ok | turns | tool calls | tool errors | stale_file | tokens (in + out) | input | output | first-turn input |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| all | batchx | 48/48 | 3.29 | 2.29 | 0.27 | 0.02 | 6,857 | 6,465 | 392 | 1,256 |
| all | edit | 48/48 | 2.71 | 1.71 | 0.19 | 0 | 3,821 | 3,534 | 287 | 1,137 |
| all | batchx-cli | 48/48 | 3.48 | 2.48 | 0 | 0 | 6,224 | 5,741 | 483 | 1,347 |
| all | patchloom-mcp | 46/48 | 6.77 | 5.85 | 0.77 | 0 | 41,077 | 40,223 | 855 | 4,819 |
| all | patchloom-cli | 47/48 | 2.77 | 1.77 | 0 | 0 | 9,280 | 8,909 | 370 | 3,031 |
| all | native | 48/48 | 6.58 | 5.58 | 0 | 0 | 8,116 | 7,718 | 398 | 636 |
| bulk | batchx | 12/12 | 3.25 | 2.25 | 0 | 0 | 9,295 | 8,433 | 862 | 1,550 |
| bulk | edit | 12/12 | 2 | 1 | 0 | 0 | 3,961 | 3,418 | 543 | 1,423 |
| bulk | batchx-cli | 12/12 | 2.83 | 1.83 | 0 | 0 | 7,082 | 6,144 | 937 | 1,641 |
| bulk | patchloom-mcp | 10/12 | 8.25 | 7.5 | 1.42 | 0 | 56,351 | 55,004 | 1,348 | 5,105 |
| bulk | patchloom-cli | 11/12 | 2 | 1 | 0 | 0 | 7,981 | 7,319 | 662 | 3,325 |
| bulk | native | 12/12 | 13.08 | 12.08 | 0 | 0 | 20,545 | 19,784 | 761 | 922 |
| verify | batchx | 12/12 | 3.67 | 2.67 | 1 | 0 | 9,895 | 9,483 | 412 | 1,264 |
| verify | edit | 12/12 | 2.67 | 1.67 | 0.75 | 0 | 3,993 | 3,672 | 321 | 1,167 |
| verify | batchx-cli | 12/12 | 3.17 | 2.17 | 0 | 0 | 5,737 | 5,216 | 521 | 1,355 |
| verify | patchloom-mcp | 12/12 | 11.08 | 10.17 | 1.17 | 0 | 68,447 | 67,107 | 1,340 | 4,849 |
| verify | patchloom-cli | 12/12 | 2.83 | 1.83 | 0 | 0 | 9,724 | 9,281 | 443 | 3,039 |
| verify | native | 12/12 | 6.25 | 5.25 | 0 | 0 | 7,140 | 6,622 | 518 | 666 |
| config | batchx | 12/12 | 3 | 2 | 0 | 0 | 3,978 | 3,819 | 158 | 1,109 |
| config | edit | 12/12 | 3 | 2 | 0 | 0 | 3,572 | 3,423 | 148 | 982 |
| config | batchx-cli | 12/12 | 4 | 3 | 0 | 0 | 6,095 | 5,827 | 267 | 1,200 |
| config | patchloom-mcp | 12/12 | 4.25 | 3.25 | 0.33 | 0 | 21,825 | 21,430 | 395 | 4,664 |
| config | patchloom-cli | 12/12 | 3.08 | 2.08 | 0 | 0 | 9,542 | 9,335 | 207 | 2,884 |
| config | native | 12/12 | 3.75 | 2.75 | 0 | 0 | 2,652 | 2,480 | 172 | 481 |
| drift | batchx | 12/12 | 3.25 | 2.25 | 0.08 | 0.08 | 4,259 | 4,125 | 135 | 1,102 |
| drift | edit | 12/12 | 3.17 | 2.17 | 0 | 0 | 3,758 | 3,622 | 136 | 976 |
| drift | batchx-cli | 12/12 | 3.92 | 2.92 | 0 | 0 | 5,984 | 5,777 | 207 | 1,194 |
| drift | patchloom-mcp | 12/12 | 3.5 | 2.5 | 0.17 | 0 | 17,685 | 17,350 | 336 | 4,658 |
| drift | patchloom-cli | 12/12 | 3.17 | 2.17 | 0 | 0 | 9,872 | 9,702 | 170 | 2,878 |
| drift | native | 12/12 | 3.25 | 2.25 | 0 | 0 | 2,128 | 1,986 | 143 | 474 |

Paired (same task and sample solved by `batchx` and `native`): 48 pairs.
batchx / native, median per pair: turns x0.75, tokens x1.4. Turns: batchx fewer in 31, equal in 13, more in 4; tokens: batchx fewer in 16 of 48.

Paired (same task and sample solved by `edit` and `native`): 48 pairs.
edit / native, median per pair: turns x0.75, tokens x1.25. Turns: edit fewer in 33, equal in 14, more in 1; tokens: edit fewer in 22 of 48.

Paired (same task and sample solved by `batchx-cli` and `native`): 48 pairs.
batchx-cli / native, median per pair: turns x0.75, tokens x1.48. Turns: batchx-cli fewer in 28, equal in 9, more in 11; tokens: batchx-cli fewer in 19 of 48.

Paired (same task and sample solved by `patchloom-mcp` and `native`): 46 pairs.
patchloom-mcp / native, median per pair: turns x1.0, tokens x7.49. Turns: patchloom-mcp fewer in 11, equal in 13, more in 22; tokens: patchloom-mcp fewer in 2 of 46.

Paired (same task and sample solved by `patchloom-cli` and `native`): 47 pairs.
patchloom-cli / native, median per pair: turns x0.75, tokens x3.25. Turns: patchloom-cli fewer in 31, equal in 13, more in 3; tokens: patchloom-cli fewer in 15 of 47.

Paired `batchx-cli` vs `edit` (both solved): 48 pairs, batchx-cli / edit median per pair: turns x1.17, tokens x1.42.

Paired `patchloom-mcp` vs `batchx` (both solved): 46 pairs, patchloom-mcp / batchx median per pair: turns x1.5, tokens x5.19.

Paired `patchloom-cli` vs `batchx-cli` (both solved): 47 pairs, patchloom-cli / batchx-cli median per pair: turns x0.8, tokens x1.64.

Paired `patchloom-mcp` vs `edit` (both solved): 46 pairs, patchloom-mcp / edit median per pair: turns x1.67, tokens x6.34.

Drift trials where the model's first write was recognised (the file was appended to before it): batchx 12/12, edit 12/12, batchx-cli 12/12, patchloom-mcp 12/12, patchloom-cli 12/12, native 12/12.

Failed trials:

- `bulk-01` patchloom-mcp s0: ended turn_cap, turns 14, extra files [], missing ['packages/vite/src/node/ssr/ssrTransform.ts']
- `bulk-03` patchloom-mcp s1: ended turn_cap, turns 14, extra files [], missing ['packages/vite/src/node/ssr/ssrModuleLoader.ts']
- `bulk-05` patchloom-cli s0: ended done, turns 2, extra files [], missing []
