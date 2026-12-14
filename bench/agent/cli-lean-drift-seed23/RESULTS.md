# Agentic edit eval

Model `cx/gpt-6-luna`, batchx batchx 0.5.3 sha256 f693025636b37c3b, patchloom 0.37.12 sha256 7bd5b7deb8c14ce9, vite @ 814120f, 6 tasks x 2 samples x 2 arms = 24 trials, 2026-12-14. Arms: patchloom-mcp-lean, patchloom-cli-lean; batchx surface `core`. Max 14 model turns per trial. Tokens are API usage summed over every turn (input is re-sent each turn).

| kind | arm | ok | turns | tool calls | tool errors | stale_file | tokens (in + out) | input | output | first-turn input |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| all | patchloom-mcp-lean | 12/12 | 4.75 | 3.75 | 0.92 | 0 | 17,367 | 16,893 | 474 | 3,034 |
| all | patchloom-cli-lean | 12/12 | 3 | 2 | 0 | 0 | 4,566 | 4,396 | 171 | 1,335 |
| drift | patchloom-mcp-lean | 12/12 | 4.75 | 3.75 | 0.92 | 0 | 17,367 | 16,893 | 474 | 3,034 |
| drift | patchloom-cli-lean | 12/12 | 3 | 2 | 0 | 0 | 4,566 | 4,396 | 171 | 1,335 |

Paired (same task and sample solved by `patchloom-mcp-lean` and `native`): 0 pairs.

Paired (same task and sample solved by `patchloom-cli-lean` and `native`): 0 pairs.

Drift trials where the model's first write was recognised (the file was appended to before it): patchloom-mcp-lean 12/12, patchloom-cli-lean 12/12.

