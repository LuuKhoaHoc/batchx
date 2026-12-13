# Agentic edit eval

Model `cx/gpt-6-luna`, batchx batchx 0.5.0, vite @ 814120f, 24 tasks x 2 samples x 3 arms = 144 trials, 2026-12-13. Arms: batchx, edit, native; batchx surface `core`. Max 14 model turns per trial. Tokens are API usage summed over every turn (input is re-sent each turn).

| kind | arm | ok | turns | tool calls | tool errors | stale_file | tokens (in + out) | input | output | first-turn input |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| all | batchx | 44/48 | 3.71 | 2.71 | 0.44 | 0 | 9,146 | 8,726 | 420 | 1,061 |
| all | edit | 47/48 | 3.4 | 2.4 | 0.06 | 0 | 4,483 | 4,146 | 336 | 941 |
| all | native | 48/48 | 6.56 | 5.56 | 0.02 | 0 | 7,872 | 7,481 | 391 | 637 |
| bulk | batchx | 12/12 | 3.08 | 2.08 | 0 | 0 | 7,524 | 6,730 | 794 | 1,345 |
| bulk | edit | 11/12 | 2 | 1 | 0 | 0 | 3,540 | 3,003 | 537 | 1,218 |
| bulk | native | 12/12 | 13 | 12 | 0 | 0 | 19,772 | 19,031 | 741 | 921 |
| verify | batchx | 8/12 | 4.92 | 3.92 | 1.75 | 0 | 20,927 | 20,359 | 568 | 1,093 |
| verify | edit | 12/12 | 4.58 | 3.58 | 0.17 | 0 | 6,931 | 6,450 | 480 | 996 |
| verify | native | 12/12 | 5.75 | 4.75 | 0 | 0 | 6,405 | 5,929 | 476 | 670 |
| config | batchx | 12/12 | 3 | 2 | 0 | 0 | 3,367 | 3,208 | 158 | 905 |
| config | edit | 12/12 | 3 | 2 | 0 | 0 | 2,955 | 2,810 | 145 | 778 |
| config | native | 12/12 | 3.67 | 2.67 | 0 | 0 | 2,583 | 2,413 | 170 | 481 |
| drift | batchx | 12/12 | 3.83 | 2.83 | 0 | 0 | 4,765 | 4,605 | 160 | 900 |
| drift | edit | 12/12 | 4 | 3 | 0.08 | 0 | 4,505 | 4,323 | 183 | 773 |
| drift | native | 12/12 | 3.83 | 2.83 | 0.08 | 0 | 2,730 | 2,553 | 178 | 476 |

Paired (same task and sample solved by `batchx` and `native`): 44 pairs.
batchx / native, median per pair: turns x0.75, tokens x1.19. Turns: batchx fewer in 30, equal in 9, more in 5; tokens: batchx fewer in 15 of 44.

Paired (same task and sample solved by `edit` and `native`): 47 pairs.
edit / native, median per pair: turns x0.75, tokens x1.04. Turns: edit fewer in 28, equal in 14, more in 5; tokens: edit fewer in 17 of 47.

Failed trials:

- `bulk-01` edit s1: ended done, turns 2, extra files [], missing []
- `verify-01` batchx s1: ended done, turns 7, extra files ['packages/vite/src/node/build.ts', 'packages/vite/src/node/plugins/workerImportMetaUrl.ts', 'packages/vite/src/node/server/middlewares/indexHtml.ts', 'packages/vite/src/node/server/ws.ts'], missing []
- `verify-02` batchx s0: ended done, turns 8, extra files ['packages/vite/src/node/cli.ts', 'packages/vite/src/node/plugins/clientInjections.ts', 'packages/vite/src/node/plugins/workerImportMetaUrl.ts', 'packages/vite/src/node/server/openBrowser.ts'], missing []
- `verify-05` batchx s0: ended done, turns 8, extra files ['packages/vite/src/node/index.ts', 'packages/vite/src/node/plugins/resolve.ts', 'packages/vite/src/node/server/middlewares/static.ts', 'packages/vite/src/node/server/sourcemap.ts'], missing []
- `verify-06` batchx s1: ended done, turns 6, extra files ['packages/vite/src/node/optimizer/optimizer.ts', 'packages/vite/src/node/plugins/assetImportMetaUrl.ts', 'packages/vite/src/node/server/middlewares/transform.ts', 'packages/vite/src/node/ssr/ssrManifestPlugin.ts'], missing []
