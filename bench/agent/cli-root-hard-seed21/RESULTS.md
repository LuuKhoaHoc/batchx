# Agentic edit eval

Model `cx/gpt-6-luna`, batchx batchx 0.5.3 sha256 f693025636b37c3b, patchloom 0.37.12 sha256 7bd5b7deb8c14ce9, vite @ 814120f, 24 tasks x 2 samples x 1 arms = 48 trials, 2026-12-14. Arms: batchx-cli-root; batchx surface `core`. Max 14 model turns per trial. Tokens are API usage summed over every turn (input is re-sent each turn).

| kind | arm | ok | turns | tool calls | tool errors | stale_file | tokens (in + out) | input | output | first-turn input |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| all | batchx-cli-root | 48/48 | 3.38 | 2.38 | 0 | 0 | 5,893 | 5,507 | 386 | 1,363 |
| bulk | batchx-cli-root | 12/12 | 2.42 | 1.42 | 0 | 0 | 5,807 | 5,112 | 695 | 1,655 |
| verify | batchx-cli-root | 12/12 | 2.83 | 1.83 | 0 | 0 | 5,146 | 4,764 | 382 | 1,374 |
| config | batchx-cli-root | 12/12 | 4.08 | 3.08 | 0 | 0 | 6,210 | 5,961 | 249 | 1,215 |
| drift | batchx-cli-root | 12/12 | 4.17 | 3.17 | 0 | 0 | 6,410 | 6,191 | 218 | 1,210 |

Paired (same task and sample solved by `batchx-cli-root` and `native`): 0 pairs.

Drift trials where the model's first write was recognised (the file was appended to before it): batchx-cli-root 12/12.

