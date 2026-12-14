# Agentic edit eval

Model `cx/gpt-6-luna`, batchx batchx 0.5.3 sha256 f693025636b37c3b, patchloom 0.37.12 sha256 7bd5b7deb8c14ce9, vite @ 814120f, 6 tasks x 2 samples x 1 arms = 12 trials, 2026-12-14. Arms: batchx-cli-root; batchx surface `core`. Max 14 model turns per trial. Tokens are API usage summed over every turn (input is re-sent each turn).

| kind | arm | ok | turns | tool calls | tool errors | stale_file | tokens (in + out) | input | output | first-turn input |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| all | batchx-cli-root | 12/12 | 3.67 | 2.67 | 0 | 0 | 5,508 | 5,300 | 209 | 1,216 |
| drift | batchx-cli-root | 12/12 | 3.67 | 2.67 | 0 | 0 | 5,508 | 5,300 | 209 | 1,216 |

Paired (same task and sample solved by `batchx-cli-root` and `native`): 0 pairs.

Drift trials where the model's first write was recognised (the file was appended to before it): batchx-cli-root 12/12.

