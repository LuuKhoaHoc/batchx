# Agentic edit eval

Model `cx/gpt-6-luna`, batchx 0.5.0 (binary built from the release tree before the version bump), vite @ 814120f, 24 tasks x 2 samples x 2 arms = 96 trials, 2026-12-13. Max 14 model turns per trial. Tokens are API usage summed over every turn (input is re-sent each turn).

| kind | arm | ok | turns | tool calls | tool errors | tokens (in + out) | input | output | first-turn input |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| all | batchx | 47/48 | 5.06 | 4.06 | 0.83 | 18,010 | 17,629 | 382 | 2,469 |
| all | native | 46/48 | 4.12 | 3.12 | 0.04 | 4,043 | 3,795 | 248 | 524 |
| rename | batchx | 12/12 | 4.75 | 3.75 | 0.5 | 16,283 | 16,047 | 236 | 2,413 |
| rename | native | 12/12 | 3.42 | 2.42 | 0 | 3,173 | 3,040 | 132 | 468 |
| line-edit | batchx | 12/12 | 5.25 | 4.25 | 0.75 | 16,865 | 16,580 | 285 | 2,420 |
| line-edit | native | 12/12 | 3.67 | 2.67 | 0.08 | 2,751 | 2,578 | 173 | 475 |
| block | batchx | 11/12 | 5 | 4 | 1 | 18,178 | 17,713 | 465 | 2,526 |
| block | native | 10/12 | 5.42 | 4.42 | 0.08 | 7,188 | 6,699 | 490 | 582 |
| multi | batchx | 12/12 | 5.25 | 4.25 | 1.08 | 20,715 | 20,174 | 541 | 2,517 |
| multi | native | 12/12 | 4 | 3 | 0 | 3,058 | 2,862 | 197 | 572 |

Paired (same task and sample solved by both arms): 45 pairs.
batchx / native, median per pair: turns x1.33, tokens x6.25. Turns: batchx fewer in 10, equal in 5, more in 30; tokens: batchx fewer in 1 of 45.

Failed trials:

- `block-03` native s0: ended done, turns 6, extra files [], missing []
- `block-05` native s1: ended done, turns 3, extra files [], missing ['packages/vite/src/node/plugins/resolve.ts']
- `block-06` batchx s1: ended done, turns 4, extra files [], missing []
