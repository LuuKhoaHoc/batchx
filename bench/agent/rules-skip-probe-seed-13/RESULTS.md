# Agentic edit eval

Model `cx/gpt-6-luna`, batchx 0.5.0 with an experimental agent-rules text that tells the model to skip the probe when it holds the exact text (reverted), vite @ 814120f, 24 tasks x 2 samples x 2 arms = 96 trials, 2026-12-13. Max 14 model turns per trial. Tokens are API usage summed over every turn (input is re-sent each turn).

| kind | arm | ok | turns | tool calls | tool errors | tokens (in + out) | input | output | first-turn input |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| all | batchx | 43/48 | 5.06 | 4.06 | 1.58 | 15,869 | 15,496 | 373 | 2,533 |
| all | native | 45/48 | 3.85 | 2.85 | 0 | 3,193 | 2,979 | 214 | 522 |
| rename | batchx | 12/12 | 5.58 | 4.58 | 2 | 16,745 | 16,459 | 286 | 2,478 |
| rename | native | 12/12 | 3.5 | 2.5 | 0 | 2,611 | 2,481 | 130 | 467 |
| line-edit | batchx | 12/12 | 5.92 | 4.92 | 2.17 | 17,254 | 16,936 | 318 | 2,489 |
| line-edit | native | 11/12 | 3.33 | 2.33 | 0 | 2,229 | 2,082 | 147 | 478 |
| block | batchx | 10/12 | 4.5 | 3.5 | 0.5 | 15,935 | 15,485 | 450 | 2,587 |
| block | native | 10/12 | 4.58 | 3.58 | 0 | 4,932 | 4,547 | 385 | 576 |
| multi | batchx | 9/12 | 4.25 | 3.25 | 1.67 | 13,541 | 13,104 | 437 | 2,577 |
| multi | native | 12/12 | 4 | 3 | 0 | 3,001 | 2,806 | 195 | 566 |

Paired (same task and sample solved by both arms): 40 pairs.
batchx / native, median per pair: turns x1.33, tokens x5.51. Turns: batchx fewer in 5, equal in 9, more in 26; tokens: batchx fewer in 0 of 40.

Failed trials:

- `block-04` native s0: ended done, turns 5, extra files [], missing ['packages/vite/src/node/plugins/asset.ts']
- `block-04` native s1: ended done, turns 5, extra files [], missing []
- `block-05` batchx s0: ended done, turns 5, extra files [], missing []
- `block-06` batchx s0: ended done, turns 4, extra files [], missing []
- `line-edit-01` native s1: ended done, turns 4, extra files [], missing ['packages/vite/src/node/utils.ts']
- `multi-01` batchx s0: ended done, turns 2, extra files [], missing []
- `multi-02` batchx s1: ended done, turns 7, extra files [], missing ['packages/vite/src/node/optimizer/esbuildDepPlugin.ts', 'packages/vite/src/node/plugins/dynamicImportVars.ts', 'packages/vite/src/node/plugins/resolve.ts']
- `multi-05` batchx s0: ended done, turns 4, extra files [], missing []
