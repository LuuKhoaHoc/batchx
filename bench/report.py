#!/usr/bin/env python3
"""Render bench/README.md and the README "Benchmarks" block from bench/results.json.

Every number and every direction word ("fewer", "slower") is computed here from results.json (and
the previous release's file in bench/history/), never typed by hand. Run after bench.py:

    python bench/report.py
"""
from __future__ import annotations

import json
import re
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
KINDS_ORDER = ("single", "multi", "block", "insert", "dup", "crlf")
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
            "Safety of the shortcut: a `to` that also occurs earlier must not end the range early. With `lines`, the `to` whose span covers that many lines is the one used, and a count that fits none is refused; without `lines`, a `to` that occurs more than once, or a span over 40 lines, is refused (F8, Safety section)."
        )
    if "patchloom-tx" in S["S1"]:
        pl, plj, pls = "patchloom-tx", "patchloom-tx-json", "patchloom-tx-strict"
        f1pl = fail("F1")["patchloom-tx"]
        silent = f1pl["files_changed"] > 0 and f1pl["errors_reported"] == 0
        b.append(
            f"**patchloom ({env['patchloom']}) is the same class of tool.** Tokens written at 1 / 100 edits: patchloom {S['S1'][pl]['emit']} / {s4[pl]['emit']} (with its fail-closed flags {S['S1'][pls]['emit']} / {s4[pls]['emit']}), batchx {s1[BX]['emit']} / {s4[BX]['emit']}. "
            "It also edits JSON/YAML/TOML by selector, markdown by section, code by AST, keeps `.patchloom/` backups for `undo`, and ships an MCP server and a `--contain` sandbox flag; batchx covers exact text, JSON Pointer edits and a read probe."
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
    w("Reproducible measurements of batchx against the ways coding agents batch file work today. Everything is measured by real execution on real files; `bench.py` has no LLM in the loop, `llm_eval.py` is the one suite that does. This file is generated by `report.py` from the JSON results; do not edit numbers by hand.\n")
    w("```bash\nuv run --with tiktoken python bench/bench.py   # clones vitejs/vite v6.0.0, a few minutes\npython bench/report.py                         # regenerates this file and the README block\n```\n")
    w("Full tables: [RESULTS.md](RESULTS.md). Raw numbers: [results.json](results.json). Previous releases: [history/](history/).\n")
    w("Measured on " + f"{env['cpu']}, {env['python']}, {env['batchx']}, {env.get('patchloom', 'no patchloom')}, {env['repo']}, {env['tokenizer']} (a proxy: other models tokenize differently, so read ratios, not absolutes). Machine load: {env.get('load', 'not recorded')}; a load near the thread count makes every timing unreliable, rerun on an idle machine.\n")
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
    w("A `from`/`to` range op has its own hazard: a `to` that also occurs earlier ends the range early and leaves the rest of the block behind. `lines` is the check: it selects the `to` that spans that many lines, and without it an ambiguous `to` is refused. Fixture: intended block is 6 lines, `to` matches on lines 3 and 6.\n")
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
    if EACH:
        L.extend(shared_table())
    if GROUPED:
        L.extend(grouped_table())
    if RACE:
        L.extend(race_table())
    if REV:
        w("## Rollback after a failed verify (`on_verify_fail`)\n")
        w(revert_sentence() + " Script: `revert_bench.py`; fixture is 3 files and a verify command that exits 1.\n")
        L.extend(revert_table())
        w("")
    if JSN:
        w("## JSON edits by key\n")
        w("`set`/`delete` on a JSON Pointer vs the `json.load` + `json.dump` script an agent writes by default vs patchloom `doc.set`/`doc.delete` (dot selectors). Script: `json_bench.py`. Diff lines are `git diff --numstat` added + deleted; the result is judged on the parsed document.\n")
        L.extend(json_tables())
        w("")
        L.extend(corpus_table())
        w("")
    if LOOP:
        L.extend(loop_section())
    if LLM:
        w("## Model in the loop\n")
        w("The other suites have no model in them. This one gives a model the same task, the same file excerpt and each tool's own documentation (batchx: its JSON Schema; python-skill: the `batch-with-python` template; patchloom: `patchloom schema --format prompt --tier weak`; native-edit: a *modelled* exact-match edit tool, not a vendor's real one), runs what it writes, and checks every byte of the result. Tasks are generated from real vite source files with the expected result computed in Python: a single-line change, three files at once, a 8-20 line block, an insertion, one of two identical lines, and a CRLF file. Script: `llm_eval.py` (`--selftest` proves every runner and the judge with oracle payloads, no API).\n")
        for m in LLM:
            L.extend(llm_tables(m))
            w("")
        w("`wrong but accepted` is an edit the tool applied without complaint that is not what was asked; every approach has them, because a tool cannot know the intent when the model's edit is itself well-formed. Differences of a few trials are inside the intervals.\n")
        batchx_block, patchloom_block = block_first_try("batchx"), block_first_try("patchloom")
        if batchx_block and patchloom_block:
            def before_after(row):
                return f"{row[0]}/{row[2]} to {row[1]}/{row[2]}"

            w(f"After the optional range guard change, first-try block results moved from {before_after(batchx_block)} for batchx and "
              f"{before_after(patchloom_block)} for the unchanged Patchloom control. This run-to-run comparison does not isolate an improvement.\n")
    probed = {m: v for m, v in LLM.items() if v.get("review")}
    if probed:
        w("## Diff-echo probe (tried, not built)\n")
        w("Silent wrong edits are the model's, not the tool's. One idea was to echo the changed lines back after a successful `apply` so the model can see its own mistake. Before building it, each finished trial above was also shown to a model as only the task and the resulting diff, with the question whether the change is exactly right (`llm_eval.py --review`; the tool that made the change does not matter here).\n")
        w("| model | wrong edits flagged | right edits flagged | flags that were correct |")
        w("| --- | ---: | ---: | ---: |")
        for m, v in probed.items():
            a = v["review"]["all"]
            w(f"| `{v['env']['model']}` | {a['caught']}/{a['wrong']} | {a['false_alarms']}/{a['right']} | {round(100 * a['caught'] / max(1, a['caught'] + a['false_alarms']))}% |")
        alarms, rights = Counter(), Counter()
        for v in probed.values():
            for r in v["rows"]:
                if r["outcome"] == "ok" and "review" in r:
                    rights[r["kind"]] += 1
                    alarms[r["kind"]] += r["review"] == "no"
        w("")
        w("Right edits flagged by kind: " + ", ".join(f"{k} {alarms[k]}/{rights[k]}" for k in KINDS_ORDER if rights[k]) + ".\n")
        rt = review_totals()
        w(f"A gate that fires on {round(100 * rt['alarms'] / rt['right'])}% of correct edits costs more turns than the silent errors it finds ({rt['wrong']} wrong edits in {rt['wrong'] + rt['right']} reviewed), and its false alarms pile up on the same task kinds where the silent errors are. Not built. One prompt wording was tried; a stricter one would flag fewer right edits and also fewer wrong ones.\n")
    w("## Where batchx is not better (measured)\n")
    for x in not_better():
        w(f"- {x}")
    w("\n## Not measured\n")
    w(f"LLM latency per turn (seconds, it dominates wall time), price per token, model accuracy beyond the {len(LLM)} model(s) and the 6 task kinds above, any model in the loop on a TypeScript monorepo other than vite, any vendor's real edit tool beyond the modelled semantics, general concurrent-writer behavior beyond the targeted two-process fixture, repositories much larger than the vite checkout. One machine; the main suite timings are medians of {env['runs'].split(' ')[0]} runs and move with disk and load (fsync-bound rows vary most).\n")
    return "\n".join(L)



# ---------------------------------------------------------------- extra suites (optional files)


def _load(path: Path):
    return json.loads(path.read_text(encoding="utf-8")) if path.exists() else None


def load_shared_runs():
    runs = []
    for name in ("results.json", "repeat.json"):
        data = _load(HERE / "each" / name)
        if data and data["cases"] and all(
            all("ms" in case["rows"].get(tool, {}) for tool in ("each", "tx", "strict"))
            for case in data["cases"]
        ):
            runs.append(data)
    return runs


EACH = load_shared_runs()


def shared_savings(case, field, candidate="each"):
    rows = case["rows"]
    baseline = min(rows[name][field] for name in ("tx", "strict"))
    return 100 * (1 - rows[candidate][field] / baseline)


def shared_summary():
    cases = [case for run in EACH for case in run["cases"] if not case["id"].startswith("X")]
    def spread(field):
        nums = [shared_savings(case, field) for case in cases]
        return f"{min(nums):.1f}% to {max(nums):.1f}%"
    return f"`each` with `below` used {spread('emit')} fewer request tokens and took {spread('ms')} less median wall time on the suffix and line-insertion fixtures."


def shared_table():
    lines = [
        "## Shared edits (`each`) against Patchloom tx",
        "",
        shared_summary(),
        "",
        "Every invocation checked the exact output bytes. S3/S4 add inline suffixes; I1/I2 insert lines; X1/X2 replace whole lines with shared/distinct values. Both tools use the same literal anchors and verify command. In Patchloom tx, `insert_after` starts a new line, so inline suffixes use `new`. `strict` adds `unique`, `require_change` and `--contain`.",
        "",
        "| run | seed | case | approach | emit tokens | read tokens | median / max ms |",
        "| --- | ---: | --- | --- | ---: | ---: | ---: |",
    ]
    for i, run in enumerate(EACH, 1):
        for case in run["cases"]:
            for name, row in case["rows"].items():
                lines.append(f"| {i} | {case['seed']} | {case['id']} | {name} | {row['emit']} | {row['read']} | {row['ms']:.2f} / {row['ms_max']:.2f} |")
    lines += ["", "| injected failure | approach | exit | files left modified |", "| --- | --- | ---: | ---: |"]
    for problem, rows in EACH[0]["hazards"].items():
        for name, row in rows.items():
            lines.append(f"| {problem} | {name} | {row['exit']} | {row['changed']} |")
    limits = [case for run in EACH for case in run["cases"] if case["id"].startswith("X")]
    lines += ["", "**Not a win:** the warm Python kernel is faster on these fixtures, but does not reject the duplicate-target fixture."]
    for sid in ("X1", "X2"):
        savings = [shared_savings(case, "emit") for case in limits if case["id"] == sid]
        if savings:
            lines.append(f"{sid} saved {min(savings):.2f}% to {max(savings):.2f}% of request tokens, below the 30% target.")
    lines.append("")
    for i, run in enumerate(EACH, 1):
        e = run["env"]
        control = e.get("control_sha256")
        lines.append(f"Run {i}: {e['batchx']} ({e['binary_sha256'][:12]}), {e['patchloom']}, {e['repo']}, {e['tokenizer']}; {e['runs']}; load {e['load_start']:.2f} to {e['load_end']:.2f}, max {e['load_peak']:.2f}." +
                     (f" `each-control` is the same request with serial temp-file preparation ({control[:12]})." if control else ""))
    lines += ["", "Reproduce with `PATCHLOOM=/path/to/patchloom uv run --with tiktoken python bench/each_bench.py --repo /path/to/vite --out bench/each`. See [raw measurements](each/results.json) and [repeat](each/repeat.json). This suite does not measure LLM accuracy or latency.", ""]
    return lines


GROUPED = [run for name in ("results.json", "repeat.json") if (run := _load(HERE / "grouped" / name))]


def grouped_spread(field):
    values = [shared_savings(case, field, "replace")
              for run in GROUPED for case in run["cases"] if case["id"] in ("X1", "X2")]
    return f"{min(values):.1f}% to {max(values):.1f}%"


def grouped_summary():
    return f"On the two clustered Vite cases, `replace` used {grouped_spread('emit')} fewer request tokens and took {grouped_spread('ms')} less median wall time than the best of Patchloom `tx` and `strict` for each metric."


def grouped_table():
    lines = [
        "## Grouped replacements",
        "",
        grouped_summary(),
        "",
        "X1/X2 share directories, with shared/distinct replacement text respectively. X3/X4 put each file in its own directory, with shared/distinct text. X5 shares directories but uses longer distinct replacement text. `singletons` uses the same `replace` syntax but repeats the directory in every group. On successful fixtures both Patchloom settings use the same literal anchors and verification as batchx; `strict` adds `unique`, `require_change` and `--contain`. All cases edit 100 files. Output is checked against the byte oracle every time.",
        "",
        "| run | seed | case | approach | emit tokens | read tokens | median / max ms |",
        "| --- | ---: | --- | --- | ---: | ---: | ---: |",
    ]
    for i, run in enumerate(GROUPED, 1):
        for case in run["cases"]:
            for name, row in case["rows"].items():
                lines.append(f"| {i} | {case['seed']} | {case['id']} | {name} | {row['emit']} | {row['read']} | {row['ms']:.2f} / {row['ms_max']:.2f} |")
    lines += ["", "| injected failure | approach | exit | files left modified |", "| --- | --- | ---: | ---: |"]
    for problem, rows in GROUPED[0]["hazards"].items():
        for name, row in rows.items():
            lines.append(f"| {problem} | {name} | {row['exit']} | {row['changed']} |")
    lines += ["", "**Not a win:** the warm Python template is faster but can write on duplicate and overlapping targets. X3/X4 have no directory reuse; `each` emits fewer tokens on X3. `replace` is not consistently faster than the regular batchx request on the same fixtures.", ""]
    for i, run in enumerate(GROUPED, 1):
        e = run["env"]
        lines.append(f"Run {i}: {e['batchx']} ({e['binary_sha256'][:12]}), {e['patchloom']}, {e['repo']}, {e['tokenizer']}; {e['runs']}; load {e['load_start']:.2f} to {e['load_end']:.2f}, peak {e['load_peak']:.2f}.")
    lines += ["", "Reproduce with `PATCHLOOM=/path/to/patchloom uv run --with tiktoken python bench/each_bench.py --grouped --repo /path/to/vite --control /path/to/previous-batchx --out /path/to/output`. See [run 1](grouped/results.json) and [run 2](grouped/repeat.json). This measures CLI plus verification, not Hermes dispatch, LLM latency, cost or edit accuracy. Concurrent writers are tested separately below.", ""]
    return lines


RACE = _load(HERE / "concurrent" / "results.json")
LOCKED_RACE = _load(HERE / "concurrent" / "locked.json")


def race_table():
    lines = ["## Concurrent writers", "",
             "Two processes edit different lines in the same file, with separate filler files to widen the write window. "
             "Both modes have a sequential control. This is a targeted stress fixture, not a real-world frequency estimate.", "",
             "| build | schedule | durable | trials | both edits preserved | conflict reported | lost edit with two successful exits |",
             "| --- | --- | --- | ---: | ---: | ---: | ---: |"]
    builds = [("baseline", RACE, "results.json"), ("inode locks", LOCKED_RACE, "locked.json")]
    for label, data, _ in builds:
        for row in data["rows"]:
            counts = row["counts"]
            lines.append(f"| {label} | {row['schedule']} | {str(row['durable']).lower()} | {len(row['trials'])} | "
                         f"{counts.get('preserved_both', 0)} | {counts.get('reported_conflict', 0)} | {counts.get('lost_update', 0)} |")
    lines += ["", "Pre-write rechecks alone let both baseline writers pass before either renames. "
              "The locked build rejects contested inodes or changed files instead. `durable` is not a concurrency guard.", "",
              "Run `python3 bench/concurrent_writes.py --binary target/release/batchx --require-safe`.", ""]
    for label, data, filename in builds:
        env = data["env"]
        lines.append(f"- [{label} raw results](concurrent/{filename}): {env['batchx']} (`{env['binary_sha256'][:12]}`), {env['os']}.")
    return lines + [""]


REV = _load(HERE / "revert" / "revert_results.json")
JSN = _load(HERE / "json" / "json_results.json")
LOOP = _load(HERE / "loop" / "results.json")


def loop_section() -> list[str]:
    """Fix-forward loop and outline: scripted agents, real batchx runs, no model."""
    env, loop, loc = LOOP["env"], LOOP["loop"], LOOP["locate"]
    L = ["## Fix-forward loop and outline (no model)\n",
         f"Script: `loop_bench.py`; {env['batchx']}, vite @ {env['vite']}, {env['tokenizer']}, seed {env['seed']}. Scripted agents run the real tools and "
         "parse the real output for the tags and `if_match` they use next, so a wrong tag or a stale `if_match` fails the run; every trial ends with a byte check "
         "against the expected file. Tokens are what the agent sends plus what it receives, not its reasoning or the context each extra turn re-sends, so the call count matters on top of them.\n",
         f"**Fix-forward loop** ({loop['trials']} vite files). Edit two lines, the check fails, fix the same two lines, it fails again, fix them and add a line, green: "
         "three applies. Medians.\n",
         "| approach | tool calls | tokens |", "| --- | ---: | ---: |"]
    for name, r in loop["flows"].items():
        L.append(f"| {name} | {r['calls']:g} | {r['tokens_median']:,.0f} |")
    L += ["", "`re-probe` is batchx before `after_tags`: a probe before each follow-up for the new `if_match` and tags. `after-state` is one probe, then `return_hashlines` and `after_tags` "
          "feed each fix. It saves calls (a turn each), not tokens: the returned rows cost about what the window they replace did. Literal `old`/`new` needs no tags at all and is cheaper "
          "than either hashline flow for short lines; hashlines pay off when the replaced block is long enough that retyping it costs more than a tag per line. "
          "`return_hashlines` is off by default and unrelated to the diff-echo review probe above: it returns coordinates, not a review aid.\n",
          f"**Finding a block in a large file** ({loc['trials']} vite files of 600-3,000 lines, a function chosen at random). Medians.\n",
          "| approach | tool calls | tokens |", "| --- | ---: | ---: |"]
    for name, r in loc["approaches"].items():
        L.append(f"| {name} | {r['calls']:g} | {r['tokens_median']:,.0f} |")
    L += ["", "`outline + window` is an `outline` read of the file, then a 16-line window at the definition. Searching by name is the cheaper path whenever the name is known; "
          "the outline is for when it is not.", ""]
    return L

LLM = {m: _load(HERE / "llm" / m / "llm_results.json") for m in ("luna", "luna56")}
LLM = {m: v for m, v in LLM.items() if v}


OLD = {m: _load(HERE / "history" / "llm-before-range-guard" / f"{m}.json") for m in ("luna", "luna56")}


def block_first_try(approach):
    """(before, after, trials) of block edits right first try, summed over the models that have both runs."""
    pairs = [(OLD[m], LLM[m]) for m in LLM if OLD.get(m) and approach in OLD[m]["summary"] and approach in LLM[m]["summary"]]
    if not pairs:
        return None
    pick = lambda d: d["summary"][approach]["by_kind"]["block"]
    return sum(pick(o)["first"] for o, _ in pairs), sum(pick(n)["first"] for _, n in pairs), sum(pick(n)["n"] for _, n in pairs)


def review_totals():
    """Detection probe: shown only the diff, would a model flag the wrong edits, and how many right ones too?"""
    rv = [v["review"]["all"] for v in LLM.values() if v.get("review")]
    if not rv:
        return None
    wrong, caught = sum(r["wrong"] for r in rv), sum(r["caught"] for r in rv)
    right, alarms = sum(r["right"] for r in rv), sum(r["false_alarms"] for r in rv)
    return dict(wrong=wrong, caught=caught, right=right, alarms=alarms, precision=round(100 * caught / max(1, caught + alarms)))


def ci(lo_hi) -> str:
    return f"{round(lo_hi[0] * 100)}-{round(lo_hi[1] * 100)}%"


def revert_table() -> list[str]:
    L = ["| approach | tool calls to get back | files still modified | tree back to original | time ms |", "| --- | ---: | ---: | --- | ---: |"]
    for r in REV["rows"]:
        L.append(f"| {r['approach']} | {r['tool_calls']} | {r['modified_after']} | {'yes' if r['tree_restored'] else 'no'} | {ms(r['ms'])} |")
    return L


def revert_sentence() -> str:
    rows = {r["approach"]: r for r in REV["rows"]}
    keep, rev = rows["batchx (default: keep)"], rows["batchx (on_verify_fail: revert)"]
    out = f"A verify command failed after 3 files were edited: batchx `keep` left {keep['modified_after']} modified, `revert` left {rev['modified_after']} in {rev['tool_calls']} call"
    pl = rows.get("patchloom tx, then failed verify")
    if pl:
        und = rows["patchloom tx, failed verify, `undo --apply`"]
        out += f"; patchloom left {pl['modified_after']} modified and needed `undo --apply` ({und['tool_calls']} calls) to get back, with its backup written into the working tree as {len(pl['untracked_left'])} untracked files until then"
    return out + "."


def json_tables() -> list[str]:
    L = ["| case | approach | result | diff lines | tokens written | time ms |", "| --- | --- | --- | ---: | ---: | ---: |"]
    for sc in JSN["scenarios"]:
        for r in sc["rows"]:
            res = "right" if r["outcome"] == "ok" else f"**{r['outcome']}** (exit {r['exit']})"
            L.append(f"| {sc['id']}: {sc['title']}{' (synthetic)' if sc['synthetic'] else ''} | {r['approach']} | {res} | {r['diff_lines']} | {r['emit_tokens']} | {ms(r['ms'])} |")
    return L


def corpus_table() -> list[str]:
    c = JSN["corpus"]
    L = [f"Every tracked strict-JSON file of the checkout under 200 KB ({c['files_used']} files; {c['skipped_not_strict_or_large']} skipped: comments, BOM, CRLF or large), one tiny edit each (change the first top-level string, add one key). The expected result is the same edit applied to the parsed document.\n",
         "| approach | right | total diff lines | files where it changed more lines than batchx | worst case, extra lines |", "| --- | ---: | ---: | ---: | ---: |"]
    for r in c["rows"]:
        L.append(f"| {r['approach']} | {r['ok']}/{r['n']} | {r['total_diff_lines']} | {r['files_with_extra_lines']} | +{r['worst_extra']} |")
    return L


def llm_tables(m: str) -> list[str]:
    d = LLM[m]
    e = d["env"]
    L = [f"Model `{e['model']}`, {e['tasks']} tasks x {e['samples']} samples per approach ({list(d['summary'].values())[0]['n']} trials each), {e['max_attempts']} attempts (after a rejected attempt the model sees the tool's real output and tries again), {d['harness_errors']} harness errors. Intervals are 95% Wilson.\n",
         "| approach | right on 1st try | right after repair | wrong but accepted (exit 0) | mean attempts | tokens written | tokens of tool docs in prompt |", "| --- | --- | --- | ---: | ---: | ---: | ---: |"]
    for a, sm in d["summary"].items():
        L.append(f"| {a} | {sm['first_try_ok']}/{sm['n']} ({ci(sm['first_ci'])}) | {sm['final_ok']}/{sm['n']} ({ci(sm['final_ci'])}) | {sm['silent_wrong']} | {sm['mean_attempts']} | {sm['mean_completion_tokens']} | {e['doc_tokens'][a]} |")
    kinds = list(next(iter(d["summary"].values()))["by_kind"])
    L += ["", "Right after repair, by task kind (of " + str(next(iter(d["summary"].values()))["by_kind"][kinds[0]]["n"]) + " each):\n", "| approach | " + " | ".join(kinds) + " |", "| --- |" + " ---: |" * len(kinds)]
    for a, sm in d["summary"].items():
        L.append(f"| {a} | " + " | ".join(str(sm["by_kind"][k]["final"]) for k in kinds) + " |")
    return L


# ---------------------------------------------------------------- README block


def readme_why() -> str:
    rows = ["## Why batchx?", "",
            "Choose batchx for exact edits across many files: it packs the request, checks the whole batch "
            "before writing, and points you at the likely line when an anchor has drifted.", "",
            "| What you need | Batchx | Compared with |",
            "| --- | --- | --- |"]
    if GROUPED:
        rows.append("| [Edit 100 Vite files in shared directories](bench/README.md#grouped-replacements) | "
                    f"**{grouped_spread('emit')} fewer request tokens** and **{grouped_spread('ms')} less median CLI time** | "
                    "Best of Patchloom `tx` and `strict` for each metric |")
        hazards = GROUPED[0]["hazards"]

        def stopped(who):
            count = sum(r[who]["exit"] != 0 and r[who]["changed"] == 0 for r in hazards.values())
            return f"{count}/{len(hazards)}"

        rows.append("| [Reject stale, ambiguous, duplicate or overlapping targets](bench/README.md#grouped-replacements) | "
                    f"**{stopped('replace')} rejected before writing** | "
                    f"{stopped('strict')} Patchloom `strict`; {stopped(WARM)} warm Python template; {stopped('tx')} Patchloom `tx` |")
    t3 = next(v for k, v in cur["hint"].items() if k.startswith("T3"))
    candidate = f"Original line ranked first in **{counts(t3, 'batchx')['right']}/{t3['n']}** trials"
    competitor = f"{t3['patchloom']['right']}/{t3['n']} Patchloom" if "patchloom" in t3 else "Not measured"
    rows.append("| [Recover from a typo on the second line of an anchor](bench/README.md#repair-hints-on-a-drifted-anchor) | "
                f"{candidate} | {competitor} |")
    version = GROUPED[0]["env"]["patchloom"] if GROUPED else env.get("patchloom")
    rows += ["", (f"Compared with {version}. " if version else "")
             + "Warm Python was faster on the flat 100-file edit; use Patchloom for AST edits or more file formats.", ""]
    return "\n".join(rows) + "\n"


def readme_block() -> str:
    s4 = S["S4"]
    probes = [P[name] for name in ("batchx-probe (default caps)", "python-script (caps)")]
    pr, py = probes
    rows = [
        "## Benchmarks",
        "",
        f"Real execution on {env['repo']}. "
        + (f"Competitor: {env['patchloom']}. " if env.get("patchloom") else "")
        + "Separate fixtures and builds, not a single speed score. "
        "Times are local medians; request and output tokens use `o200k_base`. No LLM time or cost is included.",
        "",
        "| Workload | Measured result |",
        "| --- | --- |",
    ]

    def row(label, result):
        rows.append(f"| {label} | {result} |")

    if EACH:
        row("[Shared suffixes and inserted lines](bench/README.md#shared-edits-each-against-patchloom-tx)", shared_summary() + " Baseline: the best of Patchloom `tx` and `strict` per metric.")
    flat = f"{s4[BX]['ms']:.1f} ms batchx vs {s4[WARM]['ms']:.1f} ms warm Python."
    if "patchloom-tx" in s4:
        tx, strict = s4["patchloom-tx"], s4["patchloom-tx-strict"]
        flat += (f" Patchloom `tx` took {tx['ms']:.1f} ms and `strict` {strict['ms']:.1f} ms. "
                 f"Flat request size: {s4[BX]['emit']:,} vs {tx['emit']:,} tokens for `tx`.")
    row("[Flat 100-file apply](bench/README.md#where-batchx-is-not-better-measured)", flat)
    row("[Capped repo probe](bench/README.md#probe-git-status-ls-3-line-windows-3-searches-on-vite)",
        f"{pr['ms']:.1f} ms and {pr['read']:,} output tokens vs {py['ms']:.1f} ms and {py['read']:,} for the cold capped Python script. "
        f"One batch request for {P['native-parallel (uncapped)']['calls']} modelled tool calls, not necessarily that many model turns.")
    if REV:
        keep, revert = REV["rows"][:2]
        undo = REV["rows"][-1]
        row("[Failed checker](bench/README.md#rollback-after-a-failed-verify-on_verify_fail)",
            f"Batchx `keep` left {keep['modified_after']} files changed; `revert` left {revert['modified_after']} in {revert['tool_calls']} call. "
            f"Patchloom `tx` plus `undo --apply` left {undo['modified_after']} in {undo['tool_calls']} calls.")
    if JSN:
        names = {"batchx-json": "batchx", "python-json": "Python", "patchloom-doc": "Patchloom `doc.set`"}
        compared = [f"{r['ok']}/{r['n']} correct, {r['total_diff_lines']:,} diff lines ({names[r['approach']]})"
                    for r in JSN["corpus"]["rows"]]
        row("[One-key JSON edits](bench/README.md#json-edits-by-key)", "; ".join(compared) + ".")
    rows += ["", "**Trade-offs.** Warm Python wins on apply latency in these fixtures. The grouped token win depends on path reuse. "
             "Patchloom also supports AST-aware edits. "
             "[Model-in-the-loop results](bench/README.md#model-in-the-loop) do not establish an accuracy lead."]
    if RACE and LOCKED_RACE:
        def losses(data):
            concurrent = [row for row in data["rows"] if row["schedule"] == "concurrent"]
            return f"{sum(row['counts'].get('lost_update', 0) for row in concurrent)}/{sum(len(row['trials']) for row in concurrent)}"

        rows += ["", f"**Concurrent writers:** silent lost updates in {losses(RACE)} baseline trials and "
                  f"{losses(LOCKED_RACE)} trials with inode locks (default and durable combined). "
                  "[Reproducer and results by mode](bench/README.md#concurrent-writers)."]
    loop_link = "[Fix-forward loop and outline](bench/README.md#fix-forward-loop-and-outline-no-model) · " if LOOP else ""
    rows += ["", "[Method, controls and full tables](bench/README.md) · [Grouped raw data](bench/grouped/) · " + loop_link + "[Community research](docs/plans/research/261213-1246-agent-batching.md)", ""]
    return "\n".join(rows) + "\n"


def splice_readme() -> None:
    p = ROOT / "README.md"
    text = p.read_text(encoding="utf-8")
    for name, block in (("why", readme_why()), ("bench", readme_block())):
        start, end = f"<!-- {name}:start -->", f"<!-- {name}:end -->"
        pattern = re.escape(start) + r".*?" + re.escape(end)
        text, replaced = re.subn(pattern, lambda _: f"{start}\n{block}{end}", text, flags=re.S)
        if replaced != 1:
            raise ValueError(f"README needs exactly one {name} block")
    p.write_text(text, encoding="utf-8")


if __name__ == "__main__":
    (HERE / "README.md").write_text(bench_readme(), encoding="utf-8")
    splice_readme()
    print("wrote bench/README.md and the README comparison blocks")
