# Agentic edit eval

Model `cx/gpt-6-luna`, batchx batchx 0.5.0, vite @ 814120f, 48 tasks x 2 samples x 3 arms = 288 trials, 2026-12-13. Arms: batchx, edit, native; batchx surface `core`. Max 14 model turns per trial. Tokens are API usage summed over every turn (input is re-sent each turn).

| kind | arm | ok | turns | tool calls | tool errors | stale_file | tokens (in + out) | input | output | first-turn input |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| all | batchx | 90/96 | 3.65 | 2.65 | 0.08 | 0 | 5,530 | 5,302 | 228 | 947 |
| all | edit | 91/96 | 3.48 | 2.48 | 0.03 | 0 | 4,392 | 4,181 | 211 | 820 |
| all | native | 93/96 | 4.08 | 3.08 | 0.02 | 0 | 3,623 | 3,388 | 235 | 523 |
| rename | batchx | 24/24 | 3.42 | 2.42 | 0.08 | 0 | 4,440 | 4,304 | 136 | 891 |
| rename | edit | 24/24 | 3.62 | 2.62 | 0.08 | 0 | 4,022 | 3,882 | 140 | 764 |
| rename | native | 24/24 | 3.21 | 2.21 | 0 | 0 | 2,268 | 2,149 | 119 | 467 |
| line-edit | batchx | 24/24 | 4 | 3 | 0.08 | 0 | 4,993 | 4,823 | 170 | 900 |
| line-edit | edit | 24/24 | 3.25 | 2.25 | 0 | 0 | 3,230 | 3,085 | 145 | 774 |
| line-edit | native | 24/24 | 3.75 | 2.75 | 0 | 0 | 2,726 | 2,555 | 171 | 476 |
| block | batchx | 20/24 | 3.83 | 2.83 | 0.08 | 0 | 6,543 | 6,225 | 318 | 1,003 |
| block | edit | 19/24 | 5.04 | 4.04 | 0.04 | 0 | 8,170 | 7,774 | 396 | 876 |
| block | native | 21/24 | 5.38 | 4.38 | 0.08 | 0 | 6,469 | 6,014 | 455 | 579 |
| multi | batchx | 22/24 | 3.33 | 2.33 | 0.08 | 0 | 6,143 | 5,856 | 287 | 993 |
| multi | edit | 24/24 | 2 | 1 | 0 | 0 | 2,146 | 1,985 | 162 | 866 |
| multi | native | 24/24 | 4 | 3 | 0 | 0 | 3,027 | 2,833 | 194 | 569 |

Paired (same task and sample solved by `batchx` and `native`): 88 pairs.
batchx / native, median per pair: turns x1.0, tokens x1.65. Turns: batchx fewer in 33, equal in 36, more in 19; tokens: batchx fewer in 17 of 88.

Paired (same task and sample solved by `edit` and `native`): 89 pairs.
edit / native, median per pair: turns x1.0, tokens x1.34. Turns: edit fewer in 39, equal in 35, more in 15; tokens: edit fewer in 34 of 89.

Failed trials:

- `s11-block-01` native s0: ended done, turns 11, extra files [], missing []
- `s11-block-03` batchx s0: ended done, turns 4, extra files [], missing []
- `s11-block-03` edit s0: ended done, turns 5, extra files [], missing []
- `s11-block-03` native s0: ended done, turns 5, extra files [], missing []
- `s11-block-03` batchx s1: ended done, turns 4, extra files [], missing []
- `s11-block-03` edit s1: ended done, turns 5, extra files [], missing []
- `s11-block-04` edit s0: ended done, turns 5, extra files [], missing []
- `s13-block-01` native s1: ended done, turns 10, extra files [], missing ['packages/vite/src/node/optimizer/scan.ts']
- `s13-block-04` edit s1: ended done, turns 4, extra files [], missing []
- `s13-block-05` edit s0: ended done, turns 4, extra files [], missing []
- `s13-block-06` batchx s0: ended done, turns 4, extra files [], missing []
- `s13-block-06` batchx s1: ended done, turns 4, extra files [], missing []
- `s13-multi-01` batchx s0: ended done, turns 5, extra files [], missing []
- `s13-multi-01` batchx s1: ended done, turns 7, extra files [], missing []
