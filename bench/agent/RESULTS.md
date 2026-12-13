# Agentic edit eval

Model `cx/gpt-6-luna`, batchx 0.5.0 (binary built from the release tree before the version bump), vite @ 814120f, 48 tasks x 2 samples x 2 arms = 192 trials, 2026-12-13. Max 14 model turns per trial. Tokens are API usage summed over every turn (input is re-sent each turn).

| kind | arm | ok | turns | tool calls | tool errors | tokens (in + out) | input | output | first-turn input |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| all | batchx | 92/96 | 4.93 | 3.93 | 0.7 | 17,808 | 17,433 | 375 | 2,468 |
| all | native | 92/96 | 3.94 | 2.94 | 0.02 | 3,555 | 3,327 | 229 | 523 |
| rename | batchx | 24/24 | 4.5 | 3.5 | 0.33 | 15,290 | 15,076 | 214 | 2,412 |
| rename | native | 24/24 | 3.42 | 2.42 | 0 | 2,799 | 2,669 | 130 | 467 |
| line-edit | batchx | 24/24 | 4.83 | 3.83 | 0.5 | 14,939 | 14,687 | 252 | 2,422 |
| line-edit | native | 24/24 | 3.58 | 2.58 | 0.04 | 2,594 | 2,429 | 165 | 476 |
| block | batchx | 22/24 | 4.79 | 3.79 | 0.79 | 17,249 | 16,820 | 429 | 2,524 |
| block | native | 20/24 | 4.75 | 3.75 | 0.04 | 5,799 | 5,375 | 424 | 579 |
| multi | batchx | 22/24 | 5.58 | 4.58 | 1.17 | 23,752 | 23,148 | 604 | 2,514 |
| multi | native | 24/24 | 4 | 3 | 0 | 3,030 | 2,834 | 195 | 569 |

Paired (same task and sample solved by both arms): 89 pairs.
batchx / native, median per pair: turns x1.33, tokens x5.75. Turns: batchx fewer in 15, equal in 16, more in 58; tokens: batchx fewer in 1 of 89.

Failed trials:

- `s11-block-03` native s0: ended done, turns 6, extra files [], missing []
- `s11-block-05` native s1: ended done, turns 3, extra files [], missing ['packages/vite/src/node/plugins/resolve.ts']
- `s11-block-06` batchx s1: ended done, turns 4, extra files [], missing []
- `s13-block-04` native s1: ended done, turns 4, extra files [], missing []
- `s13-block-06` batchx s0: ended done, turns 5, extra files [], missing []
- `s13-block-06` native s0: ended done, turns 3, extra files [], missing ['packages/vite/src/node/utils.ts']
- `s13-multi-01` batchx s1: ended done, turns 7, extra files [], missing []
- `s13-multi-06` batchx s1: ended done, turns 4, extra files [], missing []
