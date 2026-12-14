# Agentic edit eval

Model `cx/gpt-6-luna`, batchx batchx 0.5.3 sha256 f693025636b37c3b, patchloom 0.37.12 sha256 7bd5b7deb8c14ce9, vite @ 814120f, 24 tasks x 2 samples x 2 arms = 96 trials, 2026-12-14. Arms: patchloom-mcp-lean, patchloom-cli-lean; batchx surface `core`. Max 14 model turns per trial. Tokens are API usage summed over every turn (input is re-sent each turn).

| kind | arm | ok | turns | tool calls | tool errors | stale_file | tokens (in + out) | input | output | first-turn input |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| all | patchloom-mcp-lean | 47/48 | 7.83 | 6.9 | 0.75 | 0 | 35,755 | 34,787 | 968 | 3,188 |
| all | patchloom-cli-lean | 48/48 | 2.65 | 1.65 | 0.02 | 0 | 4,763 | 4,391 | 372 | 1,481 |
| bulk | patchloom-mcp-lean | 12/12 | 12.42 | 11.67 | 1.25 | 0 | 65,182 | 63,414 | 1,768 | 3,474 |
| bulk | patchloom-cli-lean | 12/12 | 2.08 | 1.08 | 0 | 0 | 5,165 | 4,468 | 697 | 1,775 |
| verify | patchloom-mcp-lean | 12/12 | 11.17 | 10.17 | 1.33 | 0 | 50,790 | 49,460 | 1,330 | 3,218 |
| verify | patchloom-cli-lean | 12/12 | 2.42 | 1.42 | 0 | 0 | 4,540 | 4,117 | 423 | 1,489 |
| config | patchloom-mcp-lean | 12/12 | 4 | 3 | 0 | 0 | 14,069 | 13,667 | 402 | 3,033 |
| config | patchloom-cli-lean | 12/12 | 3 | 2 | 0 | 0 | 4,614 | 4,413 | 201 | 1,334 |
| drift | patchloom-mcp-lean | 11/12 | 3.75 | 2.75 | 0.42 | 0 | 12,978 | 12,607 | 372 | 3,026 |
| drift | patchloom-cli-lean | 12/12 | 3.08 | 2.08 | 0.08 | 0 | 4,733 | 4,564 | 168 | 1,328 |

Paired (same task and sample solved by `patchloom-mcp-lean` and `native`): 0 pairs.

Paired (same task and sample solved by `patchloom-cli-lean` and `native`): 0 pairs.

Drift trials where the model's first write was recognised (the file was appended to before it): patchloom-mcp-lean 12/12, patchloom-cli-lean 12/12.

Failed trials:

- `drift-04` patchloom-mcp-lean s1: ended done, turns 7, extra files [], missing []
