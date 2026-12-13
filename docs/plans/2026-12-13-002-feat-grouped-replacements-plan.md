---
title: 'feat: grouped exact replacements'
type: feat
status: completed
date: 2026-12-13
---

## Summary
Reduce the bytes an agent repeats when replacement text varies from file to file.

## Requirements
Keep exact unique matches, atomic aborts, CRLF, path guards and rollback. Target at least 30% fewer request tokens and 30% less median elapsed time than the best equivalent Patchloom tx on X1 and X2. Publish missed gates too.

## Scope Boundaries
No regex, implicit file discovery, weakening of anchors, external model calls, installation or new release.

## Context & Research
At e688798, each saves about 9% on X2. A Vite token probe on seeds 20261213 through 20261216 found grouping directory names and using ordered triples more compact than flat triples. Expansion through the existing CLI preserved bytes. This does not measure native support or speed.

## Key Technical Decisions
An ordered replace array of [directory, [[filename, old, new], ...]] avoids duplicate JSON keys. Each tuple addresses one literal occurrence. Reject ambiguous paths and excessive expansion before staging; reuse the same apply pipeline. Keep each and edits for readable or mixed actions.

## Implementation Units
- U1: src/apply.rs, src/schema.rs, tests/cli.rs. Verification: stale, alias, malformed, secret, mode, CRLF, revert; fmt, clippy and cargo test.
- U2: bench/each_bench.py and report renderer. Verification: interleaved CLI runs on Vite 814120f, identical bytes, two seeds and two runs, 15 measurements each with warmups, tx default/strict and warm Python. Include unrelated replacements and sparse paths as a limitation. Run below load 3 and discard above 6.

## Results

Both X1/X2 passed the token and median-time gates across both seeds and both measured runs. See the [generated benchmark](../../bench/README.md#grouped-replacements) and the [community research](research/261213-1246-agent-batching.md). The warm Python baseline is faster on these fixtures but leaves writes on duplicate and overlapping targets. Two-process write conflicts are outside this slice and remain unverified.
