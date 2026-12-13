---
title: 'feat: shared edits on explicit targets'
type: feat
status: completed
date: 2026-12-13
---

## Summary
Reduce repetition when applying the same change to many different anchors. Keep exact checks and measure the resulting work, not a weak encoding of the alternative.

## Requirements
- For S3, S4, I1 and I2 aim for at least 30% lower emitted tokens and 30% lower median command time per case against equivalent patchloom tx, including verify. Show misses. Use a second seed and a genuine replacement control.
- Keep exact bytes, abort before writing on stale/duplicate targets, and preserve file guards, modes, CRLF, dry run and rollback. Treat model accuracy separately.

## Scope Boundaries
No regex, implicit file discovery, weakening of guards, publication, or changes to existing task oracles. No automatic retries on rejected edits.

## Context & Research
`bench/bench.py` generates two-line S anchors with a suffix on line one. Both tools can insert on the same unique first line. `src/apply.rs` stages by canonical path and prepares temporary files serially. Existing Vite measurements and snapshots are the baseline.

## Key Technical Decisions
Use a shared action with explicit file/anchor pairs, not positional line references or a hidden cache. Reuse the normal staging and verification path. Test parallel temporary file preparation separately; keep rename and recovery ordered. Use only isolated git fixtures. No automatic commits.

## Implementation Units
- U1: `src/apply.rs`, `src/schema.rs`, `tests/cli.rs`: shared edits. Verification: CLI tests, schema drift, dry run, stale and duplicate guards.
- U2: `bench/each_bench.py`: compare equivalent commands, default and strict, exact bytes, fixed seeds, warmups and interleaved runs. Verification: quick run and two quiet runs, 15 repetitions per row.
- U3: `src/apply.rs`: test prepared writes if timing warrants it. Verification: A/B against initial binary, format, lint, tests, controlled failure.
- U4: `bench/report.py`, README files: generate claims only from recorded results; keep negative cases. Verification: rerender and check output stability.

## Results

The primary cases passed both gates across both seeds and runs. See [the generated tables](../../bench/README.md#shared-edits-each-against-patchloom-tx) for exact bytes, controls, load and the X1/X2 token misses. The release and installed binary were not changed as part of this step.
