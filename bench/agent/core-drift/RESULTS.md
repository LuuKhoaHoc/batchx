# Agentic edit eval

Model `cx/gpt-6-luna`, batchx batchx 0.5.0, vite @ 814120f, 18 tasks x 2 samples x 3 arms = 108 trials, 2026-12-13. Arms: batchx, edit, native; batchx surface `core`. Max 14 model turns per trial. Tokens are API usage summed over every turn (input is re-sent each turn).

| kind | arm | ok | turns | tool calls | tool errors | stale_file | tokens (in + out) | input | output | first-turn input |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| all | batchx | 35/36 | 4.72 | 3.72 | 0.42 | 0.39 | 6,857 | 6,644 | 213 | 943 |
| all | edit | 35/36 | 3.11 | 2.11 | 0 | 0 | 3,200 | 3,058 | 142 | 816 |
| all | native | 36/36 | 3.36 | 2.36 | 0.03 | 0 | 2,355 | 2,202 | 152 | 477 |
| drift | batchx | 35/36 | 4.72 | 3.72 | 0.42 | 0.39 | 6,857 | 6,644 | 213 | 943 |
| drift | edit | 35/36 | 3.11 | 2.11 | 0 | 0 | 3,200 | 3,058 | 142 | 816 |
| drift | native | 36/36 | 3.36 | 2.36 | 0.03 | 0 | 2,355 | 2,202 | 152 | 477 |

Paired (same task and sample solved by `batchx` and `native`): 35 pairs.
batchx / native, median per pair: turns x1.0, tokens x1.8. Turns: batchx fewer in 3, equal in 16, more in 16; tokens: batchx fewer in 2 of 35.

Paired (same task and sample solved by `edit` and `native`): 35 pairs.
edit / native, median per pair: turns x1.0, tokens x1.53. Turns: edit fewer in 5, equal in 30, more in 0; tokens: edit fewer in 3 of 35.

Failed trials:

- `s22-drift-04` batchx s0: ended done, turns 7, extra files [], missing []
- `s22-drift-04` edit s0: ended done, turns 4, extra files [], missing []
