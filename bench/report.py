#!/usr/bin/env python3
"""Render bench/README.md and the README "Benchmarks" block from bench/results.json.

Every number and every direction word ("fewer", "slower") is computed here from results.json (and
the previous release's file in bench/history/), never typed by hand. Run after bench.py:

    python bench/report.py
"""
from __future__ import annotations

import json
import re
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
cur = json.loads((HERE / "results.json").read_text(encoding="utf-8"))
hist_files = sorted((HERE / "history").glob("*.json"))
old = json.loads(hist_files[-1].read_text(encoding="utf-8")) if hist_files else None
env = cur["env"]

# ---------------------------------------------------------------- accessors

S = {s["id"]: {r["approach"]: r for r in s["rows"]} for s in cur["edit"]}
META = {s["id"]: s for s in cur["edit"]}
OLD_S = {s["id"]: {r["approach"]: r for r in s["rows"]} for s in old["edit"]} if old else {}
F = cur["failure"]
LEAK = cur["secret_read"]
P = {r["approach"]: r for r in cur["probe"]["rows"]}
BX, BXP, SKILL, NAIVE, WARM = "batchx-json-compact", "batchx-json", "python-skill", "python-naive", "python-skill (warm kernel)"
AFTER, DURABLE = "batchx-json-compact-after", "batchx-json-compact-durable"
RANGE, QUIET = "batchx-json-compact-range", "batchx-json-compact-quiet"


def pct(a: float, b: float) -> str:
    return f"{100 * (a - b) / b:+.0f}%"


def rel(a: float, b: float, more="more", less="fewer") -> str:
    return f"{abs(100 * (a - b) / b):.0f}% {more if a > b else less}"


def ms(x: float) -> str:
    return f"{x:.0f}" if x >= 20 else f"{x:.1f}"


def fail(prefix: str):
    return next(v for k, v in F.items() if k.startswith(prefix))


def counts(entry: dict, who: str) -> dict:
    """Hint outcome counts; the v0.1.0 file only has `right` hit totals."""
    if who == "batchx":
        v = entry["batchx"]
    else:
        v = entry.get("python_skill", entry.get("python-skill (difflib)"))
    return v if isinstance(v, dict) else {"right": v}


def hint_cell(c: dict, n: int) -> str:
    parts = [f"{c.get('right', 0)} right"]
    for k in ("listed", "none", "wrong"):
        if k in c:
            parts.append(f"{c[k]} {k}")
    return ", ".join(parts) + f" of {n}"


def hint_rows(h: dict):
    return list(h.items())


# ---------------------------------------------------------------- shared tables


def safety_table() -> list[str]:
    f1, f2, f3, f5, f6 = fail("F1"), fail("F2"), fail("F3"), fail("F5"), fail("F6")

    def f3cell(v):
        if not v["applied"]:
            return "not applied (retry turn)"
        return f"applied, {v['diff_lines']} diff lines" + ("" if v["eol_kept"] else ", whole file flipped to LF")

    def written(key):
        return lambda v: "written" if v[key] else "refused"

    # (label, results, cell, key of the patchloom opt-in guard for this row, or None)
    rows = [
        ("files left modified when 2 of 3 anchors were stale", f1, lambda v: str(v["files_changed"]), "patchloom-tx-strict"),
        ("places replaced by an ambiguous anchor (matches twice, `count` 1)", f2, lambda v: str(v["replaced"]), "patchloom-tx-strict"),
        ("CRLF file, LF anchor", f3, f3cell, None),
        ("edit of `../outside.txt` outside the root", f5, written("outside_modified"), "patchloom-tx-contain"),
        ("edit of a `.env` secret file", f6, written("secret_file_modified"), None),
    ]
    cols = [("native-parallel", "native"), ("python-naive", "python-naive"), ("python-skill", "python-skill"), ("batchx", "batchx-json")]
    has_pl = "patchloom-tx" in f1
    if has_pl:
        cols += [("patchloom default", "patchloom-tx"), ("patchloom + opt-in guard\u00b9", "*")]
    out = ["| check | " + " | ".join(c[0] for c in cols) + " |", "| --- | " + " | ".join("---" for _ in cols) + " |"]
    for label, res, fn, guard in rows:
        cells = []
        for _, key in cols:
            key = guard if key == "*" else key
            cells.append(fn(res[key]) if key and key in res else ("-" if key is None else "n/a"))
        out.append(f"| {label} | " + " | ".join(cells) + " |")
    if has_pl:
        out.append("")
        out.append("\u00b9 patchloom's guards are off unless asked for: `unique` + `require_change` on every op (rows 1-2), `--contain` (row 4). No flag exists for the `.env` row and none is needed for CRLF.")
    return out


def range_guard_table() -> list[str]:
    f8 = fail("F8")
    out = ["| setting | status | file after | error kind |", "| --- | --- | --- | --- |"]
    for label, v in f8.items():
        after = "as intended" if v["matches_intent"] else ("untouched" if v["file_untouched"] else "**partial edit, not what was meant**")
        out.append(f"| {label} | {v['status']} | {after} | {v['error']} |")
    return out


def leak_line() -> str:
    parts = []
    for k, v in LEAK.items():
        parts.append(f"`{k}` {'**leaks**' if v else 'safe'}")
    return "Secret value reaching model-visible output (fake token in a gitignored `.env`): " + "; ".join(parts) + "."


def hint_table() -> list[str]:
    has_pl = any("patchloom" in v for v in cur["hint"].values())
    out = ["| anchor | trials | batchx | python-skill difflib hint |" + (" patchloom `did you mean` |" if has_pl else ""), "| --- | ---: | --- | --- |" + (" --- |" if has_pl else "")]
    for label, v in hint_rows(cur["hint"]):
        n = v["n"]
        extra = f" {hint_cell(v['patchloom'], n)} |" if has_pl and "patchloom" in v else ""
        out.append(f"| {label} | {n} | {hint_cell(counts(v, 'batchx'), n)} | {hint_cell(counts(v, 'py'), n)} |" + extra)
    return out


def misses_list() -> list[str]:
    out = []
    for label, v in cur["hint"].items():
        for m in v.get("misses", []):
            same = m["want_text"].strip() == m["got_text"].strip()
            out.append(
                f"- {m['outcome']} ({label[:2]}): `{m['file']}` wanted L{m['want']} `{m['want_text'][:46]}`, "
                f"{'no guess' if m['got'] is None else 'guessed L' + str(m['got']) + ' `' + m['got_text'][:46] + '`'}"
                f"{' (identical text)' if same and m['got'] is not None else ''}{', also_at ' + str(m['also_at']) if m['also_at'] else ''}"
            )
    return out


# ---------------------------------------------------------------- comparisons

def per_edit(a: str) -> float:
    return (S["S4"][a]["emit"] - S["S1"][a]["emit"]) / (META["S4"]["ops"] - META["S1"]["ops"])


def delta_table() -> list[str]:
    if not old:
        return []
    o = OLD_S
    rows = []

    def add(label, before, after):
        rows.append(f"| {label} | {before} | {after} |")

    add("100-file apply, median ms (default settings)", ms(o["S4"][BX]["ms"]), ms(S["S4"][BX]["ms"]))
    add("25-file apply, median ms", ms(o["S3"][BX]["ms"]), ms(S["S3"][BX]["ms"]))
    add("1-file apply, median ms", ms(o["S1"][BX]["ms"]), ms(S["S1"][BX]["ms"]))
    add("tokens read back after a 100-file apply (includes the `git diff --stat` verify output)", o["S4"][BX]["read"], S["S4"][BX]["read"])
    add("tokens read back after a 25-file apply", o["S3"][BX]["read"], S["S3"][BX]["read"])
    for label, v in cur["hint"].items():
        ov = old["hint"].get(label)
        if not ov:
            continue
        n = v["n"]
        add(f"hint, {label} (batchx)", f"{counts(ov, 'batchx').get('right', 0)} right of {n}", hint_cell(counts(v, 'batchx'), n))
    return ["| metric | " + old["env"]["batchx"] + " | " + env["batchx"] + " |", "| --- | ---: | ---: |"] + rows


def not_better() -> list[str]:
    b = []
    s1, s4, i2 = S["S1"], S["S4"], S.get("I2")
    b.append(
        f"**Tokens written, replace edits.** 1 edit: batchx {s1[BX]['emit']} tokens vs {s1[SKILL]['emit']} (skill template) and {s1[NAIVE]['emit']} (naive script). "
        f"100 edits: {s4[BX]['emit']} vs {s4[SKILL]['emit']} and {s4[NAIVE]['emit']} ({pct(s4[BX]['emit'], s4[NAIVE]['emit'])} vs naive). "
        f"Marginal cost per extra edit: batchx {per_edit(BX):.0f}, skill {per_edit(SKILL):.0f}, naive {per_edit(NAIVE):.0f} tokens, so the saving is fixed boilerplate and the anchor text itself is what is left. "
        f"A pretty-printed request costs {abs(100 * (s4[BXP]['emit'] - s4[BX]['emit']) / s4[BX]['emit']):.0f}% more than compact at 100 edits ({s4[BXP]['emit']} vs {s4[BX]['emit']})."
    )
    if i2:
        b.append(
            f"**Insert edits.** At {META['I2']['ops']} insertions `after` writes {i2[AFTER]['emit']} tokens vs {i2[BX]['emit']} for the replace form, {i2[SKILL]['emit']} (skill) and {i2[NAIVE]['emit']} (naive). "
            "This scenario favours the feature by construction: it is exactly the case `after` exists for."
        )
    r1, r2 = S.get("R1"), S.get("R2")
    if r1 and r2:
        b.append(
            f"**Block edits (`from`/`to`).** A 20-line block shrunk to 3 lines (R1, {META['R1']['ops']} blocks): range writes {r1[RANGE]['emit']} tokens vs {r1[BX]['emit']} naming the whole block, {r1[SKILL]['emit']} (skill template), {r1[NAIVE]['emit']} (naive). "
            f"Rewritten in place at the same length (R2): {r2[RANGE]['emit']} vs {r2[BX]['emit']}, {r2[SKILL]['emit']}, {r2[NAIVE]['emit']}. The saving is the old block text only; the new text is paid in full, so it shrinks as the rewrite grows. "
            "Cost of the shortcut: a `to` that also occurs earlier would end the range early, so `lines` is mandatory and that case is refused (F8, Safety section); the model has to count the block's lines."
        )
    if "patchloom-tx" in S["S1"]:
        pl, plj, pls = "patchloom-tx", "patchloom-tx-json", "patchloom-tx-strict"
        f1pl = fail("F1")["patchloom-tx"]
        silent = f1pl["files_changed"] > 0 and f1pl["errors_reported"] == 0
        b.append(
            f"**patchloom ({env['patchloom']}) is the same class of tool.** Tokens written at 1 / 100 edits: patchloom {S['S1'][pl]['emit']} / {s4[pl]['emit']} (with its fail-closed flags {S['S1'][pls]['emit']} / {s4[pls]['emit']}), batchx {s1[BX]['emit']} / {s4[BX]['emit']}. "
            "It also edits JSON/YAML/TOML by selector, markdown by section, code by AST, keeps `.patchloom/` backups for `undo`, and ships an MCP server and a `--contain` sandbox flag; batchx does literal text edits and a read probe only."
        )
        b.append(
            f"**patchloom apply time and output.** 100 files: patchloom {ms(s4[pl]['ms'])} ms (backups included) vs batchx {ms(s4[BX]['ms'])} ms; 1 file: {ms(S['S1'][pl]['ms'])} vs {ms(S['S1'][BX]['ms'])} ms. "
            f"Its success output is empty by default; with `--json` it is {s4[plj]['read']} tokens at 100 files, against {s4[BX]['read']} for batchx's summary plus verify tail."
            + (" With default settings a plan whose other anchors are stale applied the good edit, printed nothing and exited 0 (F1): the guard is `require_change`, per op." if silent else "")
        )
    t = lambda sid, a: ms(S[sid][a]["ms"])
    b.append(
        f"**Apply time vs a warm Python kernel.** Median ms for 1 / 25 / 100 files: batchx {t('S1', BX)} / {t('S3', BX)} / {t('S4', BX)}, "
        f"python-skill cold process {t('S1', SKILL)} / {t('S3', SKILL)} / {t('S4', SKILL)}, python-skill warm kernel {t('S1', WARM)} / {t('S3', WARM)} / {t('S4', WARM)}. "
        f"With `durable: true` (fsync per file and directory) batchx takes {t('S1', DURABLE)} / {t('S3', DURABLE)} / {t('S4', DURABLE)}."
    )
    b.append(
        f"**Tokens read back.** After a 100-file apply batchx returns {s4[BX]['read']} tokens, almost all of it the `git diff --stat` the verify step ran (kept to its last 40 lines, so part of a 100-file stat is cut and marked as omitted), vs {s4[SKILL]['read']} for the skill template. `verify_output: \"on_fail\"` cuts it to {s4[QUIET]['read']}, but that is the agent choosing not to read the stat: a Python script that does not print it gets the same, so this is a convenience, not an advantage."
    )
    h = cur["hint"]
    wrong = {k[:2]: counts(v, "batchx").get("wrong", 0) for k, v in h.items()}
    none = {k[:2]: counts(v, "batchx").get("none", 0) for k, v in h.items()}
    listed = {k[:2]: counts(v, "batchx").get("listed", 0) for k, v in h.items()}
    b.append(
        f"**Hints are not perfect.** Out of {sum(v['n'] for v in h.values())} typo trials batchx guessed wrong {sum(wrong.values())} times, declined to guess {sum(none.values())} times and named the right line only among tied candidates {sum(listed.values())} times (list under the hint table). A declined guess or a tie costs a re-probe, not a wrong edit."
    )
    pr = P["batchx-probe (default caps)"]
    sc = P["shell-chain (cut/head caps)"]
    b.append(
        f"**A hand-tuned shell chain writes fewer tokens for a probe.** `rg | head` chain: {sc['emit']} tokens written vs {pr['emit']} for the batchx request; it caps lines, not matches, so it also returns less ({sc['read']} vs {pr['read']} tokens)."
    )
    calls = P["native-parallel (uncapped)"]["calls"]
    b.append(f"**Turns.** Agents already issue parallel tool calls, so the edit round trip saves at most the verify turn; the probe saves up to {calls - 1} turns only for agents that issue its {calls} calls one at a time.")
    return b


# ---------------------------------------------------------------- bench/README.md


def bench_readme() -> str:
    f1 = fail("F1")
    L = []
    w = L.append
    w("# batchx benchmarks\n")
    w("Reproducible measurements of batchx against the ways coding agents batch file work today. Everything is measured by real execution on real files; there is no LLM in the loop. This file is generated by `report.py` from `results.json`; do not edit numbers by hand.\n")
    w("```bash\nuv run --with tiktoken python bench/bench.py   # clones vitejs/vite v6.0.0, a few minutes\npython bench/report.py                         # regenerates this file and the README block\n```\n")
    w("Full tables: [RESULTS.md](RESULTS.md). Raw numbers: [results.json](results.json). Previous releases: [history/](history/).\n")
    w("Measured on " + f"{env['cpu']}, {env['python']}, {env['batchx']}, {env.get('patchloom', 'no patchloom')}, {env['repo']}, {env['tokenizer']} (a proxy: other models tokenize differently, so read ratios, not absolutes).\n")
    w("## Approaches compared\n")
    w("| name | what it is |\n| --- | --- |")
    w("| native-parallel | one Edit-style tool call per anchor, all in one turn, then a verify turn. Modelled with exact-match, must-be-unique, no-rollback semantics. Token and turn counts only |")
    w("| python-naive | the script an agent writes by default: per file `read_text`, `assert old in s`, `replace`, `write_text` |")
    w("| python-skill | the asserted all-or-nothing transaction template from the `batch-with-python` skill, verbatim (`baselines/skill_python_transaction.tmpl`) |")
    w("| warm kernel | the same scripts inside an already running interpreter (an agent's persistent `execute_code` kernel): no interpreter start-up |")
    if "patchloom-tx" in S["S1"]:
        w(f"| patchloom-tx | [{env.get('patchloom', 'patchloom')}](https://github.com/patchloom/patchloom), `tx` plan on stdin with `replace` ops, `&&` the same verify command; `-json` adds `--json`; `-strict` sets `unique` + `require_change` on every op; `-after` uses `insert_after`; `-contain` adds `--contain` (failure suite only). Default settings otherwise |")
    w("| batchx-json | `batchx apply` with a pretty-printed JSON heredoc; `-compact` is the same request without whitespace; `batchx-py` builds the request in Python; `-after` uses the `after` insert op; `-range` names a block by `from`/`to`; `-quiet` sets `verify_output: \"on_fail\"`; `-durable` sets `durable: true` |\n")
    w("## Safety\n")
    L.extend(safety_table())
    w("")
    w("A `from`/`to` range op has its own hazard: a `to` that also occurs earlier ends the range early and leaves the rest of the block behind. `lines` (required) is the check. Fixture: intended block is 6 lines, `to` matches on line 3.\n")
    L.extend(range_guard_table())
    w("")
    w(leak_line() + "\n")
    w("## Repair hints on a drifted anchor\n")
    w("Random single-character typos injected into real anchors (seed fixed). `right`: the first candidate is the original line. `listed`: the original line is among tied candidates. `none`: the tool declined to guess. `wrong`: it pointed at another line, the only outcome that misleads. Native edit tools and naive scripts give no location at all.\n")
    L.extend(hint_table())
    w("\nEvery non-`right` batchx trial:\n")
    L.extend(misses_list() or ["(none)"])
    w("")
    if old:
        w("## Change since the previous release\n")
        L.extend(delta_table())
        w("")
    w("## Probe (git status, `ls`, 3 line windows, 3 searches on vite)\n")
    w("| approach | tool calls | emit tokens | read tokens | time ms |\n| --- | ---: | ---: | ---: | ---: |")
    for r in cur["probe"]["rows"]:
        t = "n/a" if r["ms"] is None else ms(r["ms"])
        w(f"| {r['approach']} | {r['calls']} | {r['emit']} | {r['read']} | {t} |")
    w("\nCaps differ between rows (`head -30` caps lines, the others cap matches), so read-token rows are only like-for-like between `python-script` and `batchx-probe`.\n")
    w("## Where batchx is not better (measured)\n")
    for x in not_better():
        w(f"- {x}")
    w("\n## Not measured\n")
    w(f"LLM latency per turn (seconds, it dominates wall time), model accuracy, price per token, any vendor's real edit tool beyond the modelled semantics, concurrent writers during `apply`, repositories much larger than the vite checkout. One machine, one full run; timings are medians of {env['runs'].split(' ')[0]} runs and move with disk and load (fsync-bound rows vary most).\n")
    return "\n".join(L)


# ---------------------------------------------------------------- README block


def readme_block() -> str:
    f1, f2, f3 = fail("F1"), fail("F2"), fail("F3")
    h = cur["hint"]
    t1 = next(v for k, v in h.items() if k.startswith("T1"))
    t2 = next(v for k, v in h.items() if k.startswith("T2"))
    t3 = next(v for k, v in h.items() if k.startswith("T3"))
    c2, c3 = counts(t2, "batchx"), counts(t3, "batchx")
    p2, p3 = counts(t2, "py"), counts(t3, "py")
    pr = P["batchx-probe (default caps)"]
    sh_ = P["shell-chain (no caps)"]
    pyp = P["python-script (caps)"]
    s4 = S["S4"]
    L = []
    w = L.append
    w("## Benchmarks\n")
    w(f"Measured with real execution on a vite v6.0.0 checkout ({env['batchx']}), against parallel tool calls, a naive Python script and the asserted-transaction Python template agents use today. No LLM in the loop; tokens are GPT-tokenizer counts. Method, every table and the caveats: [bench/README.md](bench/README.md); reproduce with `uv run --with tiktoken python bench/bench.py`.\n")
    w(f"- **Safety.** With 2 of 3 anchors stale, batchx left {f1['batchx-json']['files_changed']} files modified; parallel edit calls and a naive script left {f1['native']['files_changed']}. A naive script replaced an ambiguous anchor in {f2['python-naive']['replaced']} places; batchx replaced {f2['batchx-json']['replaced']}. An LF anchor on a CRLF file changed {f3['batchx-json']['diff_lines']} lines with batchx and {f3['python-naive']['diff_lines']} (the whole file) with a naive script.")
    w(f"- **Repair hints.** On a drifted anchor: prose fragment, batchx {hint_cell(c2, t2['n'])} vs {hint_cell(p2, t2['n'])} for the template's difflib hint; two-line anchor with the typo in line 2, batchx {hint_cell(c3, t3['n'])} vs {hint_cell(p3, t3['n'])}."
      + (f" patchloom's `did you mean` text, whole line: {hint_cell(t1['patchloom'], t1['n'])} (an indented anchor with a typo got none where the same line unindented got a suggestion, checked by hand on one line; not classified for all 66); fragment: {hint_cell(t2['patchloom'], t2['n'])}; two-line: {hint_cell(t3['patchloom'], t3['n'])}." if "patchloom" in t2 else ""))
    w(f"- **Apply cost.** 100 files: {ms(s4[BX]['ms'])} ms by default ({ms(s4[DURABLE]['ms'])} ms with `durable: true`), {ms(s4[SKILL]['ms'])} ms for the template in a cold Python process, {ms(s4[WARM]['ms'])} ms in a warm kernel. Result read back: {s4[BX]['read']} tokens (mostly the `git diff --stat` verify output; {s4[QUIET]['read']} with `verify_output: \"on_fail\"`) vs {s4[SKILL]['read']} for the template.")
    w(f"- **Probe.** One call instead of {P['native-parallel (uncapped)']['calls']}; {ms(pr['ms'])} ms vs {ms(sh_['ms'])} ms (shell chain) and {ms(pyp['ms'])} ms (cold Python); {pr['read']} tokens read vs {sh_['read']} for an uncapped chain.")
    ins = S.get("I2")
    nb = ["Request size grows with the edit text, not the tool: " f"100 replace edits cost {s4[BX]['emit']} tokens vs {s4[NAIVE]['emit']} (naive script) and {s4[SKILL]['emit']} (template)"]
    if ins:
        nb[0] += f"; the `after` op cuts 100 insertions to {ins[AFTER]['emit']} tokens (replace form {ins[BX]['emit']}, template {ins[SKILL]['emit']})"
    nb[0] += ". A warm Python kernel is still " + (f"{rel(s4[WARM]['ms'], s4[BX]['ms'], 'slower', 'faster')} than batchx" if s4[WARM]["ms"] != s4[BX]["ms"] else "level with batchx") + " at 100 files. Model latency is not measured."
    r1, r2 = S.get("R1"), S.get("R2")
    if r1 and r2:
        w(f"- **Block edits.** Naming a 20-line block by its first and last line: {r1[RANGE]['emit']} tokens vs {r1[BX]['emit']} when it shrinks to 3 lines, {r2[RANGE]['emit']} vs {r2[BX]['emit']} when it is rewritten at the same length. A `to` that also occurs earlier would cut the range short; `lines` is required and makes that a refusal (measured, F8), at the price of the model counting the block.")
    if "patchloom-tx" in S["S1"]:
        pl, pls = "patchloom-tx", "patchloom-tx-strict"
        f1d, f1s = fail("F1")["patchloom-tx"], fail("F1")["patchloom-tx-strict"]
        w(f"- **Versus patchloom {env['patchloom'].split()[-1]}** (default settings unless noted). 2 of 3 anchors stale: patchloom modified {f1d['files_changed']} file(s) and reported {f1d['errors_reported']} errors; with `require_change` + `unique` on every op it modified {f1s['files_changed']} and stopped at the first failure. Ambiguous anchor: replaced in {fail('F2')['patchloom-tx']['replaced']} places by default, {fail('F2')['patchloom-tx-strict']['replaced']} with `unique`. `../` path and `.env` edits succeed by default; `--contain` refuses the path. CRLF is handled. Tokens written, 100 edits: {s4[pl]['emit']} vs batchx {s4[BX]['emit']}; apply, 100 files: {ms(s4[pl]['ms'])} ms vs {ms(s4[BX]['ms'])} ms. It also does structured JSON/YAML/TOML, markdown and AST edits, `undo` and MCP, which batchx does not.")
    w(f"- **Not a win.** {nb[0]}")
    if old:
        w(f"- **Since {old['env']['batchx']}.** 100-file apply {ms(OLD_S['S4'][BX]['ms'])} ms to {ms(s4[BX]['ms'])} ms, result read back {OLD_S['S4'][BX]['read']} to {s4[BX]['read']} tokens ([details](bench/README.md#change-since-the-previous-release)).")
    return "\n".join(L) + "\n"


def splice_readme(block: str) -> None:
    p = ROOT / "README.md"
    text = p.read_text(encoding="utf-8")
    marked = f"<!-- bench:start -->\n{block}<!-- bench:end -->\n"
    if "<!-- bench:start -->" in text:
        text = re.sub(r"<!-- bench:start -->.*?<!-- bench:end -->\n", lambda _: marked, text, flags=re.S)
    else:
        text = re.sub(r"## Benchmarks\n.*?(?=## Exit codes\n)", lambda _: marked + "\n", text, flags=re.S)
    p.write_text(text, encoding="utf-8")


if __name__ == "__main__":
    (HERE / "README.md").write_text(bench_readme(), encoding="utf-8")
    splice_readme(readme_block())
    print("wrote bench/README.md and the README benchmarks block")
