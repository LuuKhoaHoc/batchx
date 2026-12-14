# Agentic edit eval

Model `cx/gpt-6-luna`, batchx batchx 0.5.3 sha256 f693025636b37c3b, patchloom 0.37.12 sha256 7bd5b7deb8c14ce9, vite @ 814120f, 24 tasks x 2 samples x 2 arms = 96 trials, 2026-12-14. Arms: patchloom-mcp-lean, patchloom-cli-lean; batchx surface `core`. Max 14 model turns per trial. Tokens are API usage summed over every turn (input is re-sent each turn).

| kind | arm | ok | turns | tool calls | tool errors | stale_file | tokens (in + out) | input | output | first-turn input |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| all | patchloom-mcp-lean | 46/48 | 7.94 | 7.1 | 0.85 | 0 | 37,412 | 36,344 | 1,068 | 3,189 |
| all | patchloom-cli-lean | 48/48 | 2.81 | 1.81 | 0 | 0 | 5,128 | 4,750 | 378 | 1,482 |
| bulk | patchloom-mcp-lean | 10/12 | 14 | 13.67 | 1.67 | 0 | 78,161 | 75,962 | 2,198 | 3,473 |
| bulk | patchloom-cli-lean | 12/12 | 2.08 | 1.08 | 0 | 0 | 5,255 | 4,564 | 691 | 1,774 |
| verify | patchloom-mcp-lean | 12/12 | 9.5 | 8.5 | 1.08 | 0 | 42,329 | 41,093 | 1,236 | 3,222 |
| verify | patchloom-cli-lean | 12/12 | 2.67 | 1.67 | 0 | 0 | 5,074 | 4,640 | 434 | 1,493 |
| config | patchloom-mcp-lean | 12/12 | 4 | 3 | 0 | 0 | 14,040 | 13,646 | 395 | 3,033 |
| config | patchloom-cli-lean | 12/12 | 3 | 2 | 0 | 0 | 4,627 | 4,429 | 199 | 1,334 |
| drift | patchloom-mcp-lean | 12/12 | 4.25 | 3.25 | 0.67 | 0 | 15,118 | 14,676 | 442 | 3,028 |
| drift | patchloom-cli-lean | 12/12 | 3.5 | 2.5 | 0 | 0 | 5,554 | 5,368 | 187 | 1,329 |

Paired (same task and sample solved by `patchloom-mcp-lean` and `native`): 0 pairs.

Paired (same task and sample solved by `patchloom-cli-lean` and `native`): 0 pairs.

Drift trials where the model's first write was recognised (the file was appended to before it): patchloom-mcp-lean 12/12, patchloom-cli-lean 12/12.

Failed trials:

- `bulk-04` patchloom-mcp-lean s1: ended turn_cap, turns 14, extra files [], missing ['packages/vite/src/node/plugins/optimizedDeps.ts']
- `bulk-05` patchloom-mcp-lean s1: ended turn_cap, turns 14, extra files [], missing ['packages/vite/src/node/server/middlewares/static.ts']
