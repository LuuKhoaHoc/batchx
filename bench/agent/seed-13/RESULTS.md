# Agentic edit eval

Model `cx/gpt-6-luna`, batchx 0.5.0 (binary built from the release tree before the version bump), vite @ 814120f, 24 tasks x 2 samples x 2 arms = 96 trials, 2026-12-13. Max 14 model turns per trial. Tokens are API usage summed over every turn (input is re-sent each turn).

| kind | arm | ok | turns | tool calls | tool errors | tokens (in + out) | input | output | first-turn input |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| all | batchx | 45/48 | 4.79 | 3.79 | 0.56 | 17,605 | 17,237 | 368 | 2,467 |
| all | native | 46/48 | 3.75 | 2.75 | 0 | 3,068 | 2,859 | 209 | 522 |
| rename | batchx | 12/12 | 4.25 | 3.25 | 0.17 | 14,297 | 14,105 | 192 | 2,412 |
| rename | native | 12/12 | 3.42 | 2.42 | 0 | 2,425 | 2,297 | 128 | 467 |
| line-edit | batchx | 12/12 | 4.42 | 3.42 | 0.25 | 13,013 | 12,794 | 220 | 2,423 |
| line-edit | native | 12/12 | 3.5 | 2.5 | 0 | 2,437 | 2,280 | 157 | 478 |
| block | batchx | 11/12 | 4.58 | 3.58 | 0.58 | 16,321 | 15,927 | 394 | 2,521 |
| block | native | 10/12 | 4.08 | 3.08 | 0 | 4,410 | 4,052 | 358 | 576 |
| multi | batchx | 10/12 | 5.92 | 4.92 | 1.25 | 26,790 | 26,122 | 668 | 2,511 |
| multi | native | 12/12 | 4 | 3 | 0 | 3,001 | 2,807 | 194 | 566 |

Paired (same task and sample solved by both arms): 44 pairs.
batchx / native, median per pair: turns x1.25, tokens x5.47. Turns: batchx fewer in 5, equal in 11, more in 28; tokens: batchx fewer in 0 of 44.

Failed trials:

- `block-04` native s1: ended done, turns 4, extra files [], missing []
- `block-06` batchx s0: ended done, turns 5, extra files [], missing []
- `block-06` native s0: ended done, turns 3, extra files [], missing ['packages/vite/src/node/utils.ts']
- `multi-01` batchx s1: ended done, turns 7, extra files [], missing []
- `multi-06` batchx s1: ended done, turns 4, extra files [], missing []
