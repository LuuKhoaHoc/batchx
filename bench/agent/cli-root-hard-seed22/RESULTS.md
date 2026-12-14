# Agentic edit eval

Model `cx/gpt-6-luna`, batchx batchx 0.5.3 sha256 f693025636b37c3b, patchloom 0.37.12 sha256 7bd5b7deb8c14ce9, vite @ 814120f, 24 tasks x 2 samples x 1 arms = 48 trials, 2026-12-14. Arms: batchx-cli-root; batchx surface `core`. Max 14 model turns per trial. Tokens are API usage summed over every turn (input is re-sent each turn).

| kind | arm | ok | turns | tool calls | tool errors | stale_file | tokens (in + out) | input | output | first-turn input |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| all | batchx-cli-root | 48/48 | 3.96 | 2.96 | 0 | 0 | 7,832 | 7,286 | 546 | 1,362 |
| bulk | batchx-cli-root | 12/12 | 5 | 4 | 0 | 0 | 14,368 | 13,013 | 1,355 | 1,656 |
| verify | batchx-cli-root | 12/12 | 3.17 | 2.17 | 0 | 0 | 5,600 | 5,209 | 390 | 1,370 |
| config | batchx-cli-root | 12/12 | 4.25 | 3.25 | 0 | 0 | 6,404 | 6,147 | 258 | 1,215 |
| drift | batchx-cli-root | 12/12 | 3.42 | 2.42 | 0 | 0 | 4,957 | 4,774 | 183 | 1,208 |

Paired (same task and sample solved by `batchx-cli-root` and `native`): 0 pairs.

Drift trials where the model's first write was recognised (the file was appended to before it): batchx-cli-root 12/12.

