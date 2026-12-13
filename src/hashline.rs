//! Line-addressed edits. A tag `N:hash` comes from `probe` with `hashlines: true` and names a line
//! of the probed snapshot, so every hashline op in one file resolves against that snapshot, in
//! whatever order the agent listed them. Ops whose targets touch the same lines abort the batch.
use crate::guard::head;
use crate::snapshot;

const MOVED_SHOWN: usize = 4;

pub fn line_tag(index: usize, text: &str) -> String {
    format!("{}:{}", index + 1, snapshot::tag(text.as_bytes()))
}

#[derive(Clone)]
pub enum Action {
    /// Replace the named lines. Empty text removes them.
    Replace(String),
    /// Add whole lines ahead of the named line.
    InsertBefore(String),
    /// Add whole lines behind the named line.
    InsertAfter(String),
}

pub struct Op {
    /// Position in the file's `ops` array, echoed in errors.
    pub index: usize,
    pub from: String,
    pub to: String,
    pub action: Action,
}

#[derive(Debug)]
pub struct Failure {
    pub op: usize,
    pub kind: &'static str,
    pub hint: String,
    pub matches_at: Vec<usize>,
}

struct Line {
    start: usize,
    /// End of the content, before any terminator.
    end: usize,
    /// Start of the next line (after the terminator).
    next: usize,
}

fn split_lines(text: &str) -> Vec<Line> {
    let mut start = 0;
    text.split_inclusive('\n')
        .map(|raw| {
            let body = raw
                .strip_suffix('\n')
                .map_or(raw, |s| s.strip_suffix('\r').unwrap_or(s));
            let line = Line {
                start,
                end: start + body.len(),
                next: start + raw.len(),
            };
            start = line.next;
            line
        })
        .collect()
}

struct Snapshot<'a> {
    text: &'a str,
    lines: Vec<Line>,
}

impl Snapshot<'_> {
    fn body(&self, i: usize) -> &str {
        &self.text[self.lines[i].start..self.lines[i].end]
    }

    /// Index of the line a tag names, or a repair hint: where that content actually is, or what
    /// the named line holds, so the agent can fix the tag without probing again.
    fn locate(&self, tag: &str) -> Result<usize, (String, Vec<usize>)> {
        let parsed = tag
            .split_once(':')
            .and_then(|(n, hash)| Some((n.parse::<usize>().ok().filter(|n| *n > 0)?, hash)))
            .filter(|(_, hash)| snapshot::valid(hash));
        let Some((n, hash)) = parsed else {
            return Err((
                format!(
                    "`{}` is not a probe tag: copy `N:hash` exactly as printed by probe with hashlines:true",
                    head(tag, 40)
                ),
                Vec::new(),
            ));
        };
        let index = n - 1;
        if index < self.lines.len() && snapshot::tag(self.body(index).as_bytes()) == hash {
            return Ok(index);
        }
        let mut hint = if index < self.lines.len() {
            format!(
                "line {n} is `{}` (tag {}), not what the tag names",
                head(self.body(index).trim(), 60),
                line_tag(index, self.body(index))
            )
        } else {
            format!(
                "the file has {} lines, there is no line {n}",
                self.lines.len()
            )
        };
        let moved: Vec<usize> = (0..self.lines.len())
            .filter(|i| snapshot::tag(self.body(*i).as_bytes()) == hash)
            .map(|i| i + 1)
            .collect();
        if moved.is_empty() {
            hint.push_str("; no line has that hash (tag from another file, or mistyped)");
        } else {
            let shown = &moved[..moved.len().min(MOVED_SHOWN)];
            hint.push_str(&format!(
                "; that content is at line {}: use `{}:{hash}`",
                shown
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", "),
                shown[0]
            ));
        }
        Err((hint, moved.into_iter().take(MOVED_SHOWN).collect()))
    }
}

/// One resolved op: bytes `start..end` of the snapshot become `new`.
struct Edit {
    op: usize,
    start: usize,
    end: usize,
    new: String,
    replace: bool,
    /// Occupied span in half-line units: line `i` is `2i+1`, the gap before line `i` is `2i`.
    span: (usize, usize),
}

fn fail(op: usize, kind: &'static str, hint: impl Into<String>) -> Failure {
    Failure {
        op,
        kind,
        hint: hint.into(),
        matches_at: Vec::new(),
    }
}

/// Apply every op of one file to the snapshot `text`. Returns the new text and the number of ops
/// applied, or every failure found: nothing is partially applied.
pub fn edit(text: &str, crlf: bool, ops: &[Op]) -> Result<(String, usize), Vec<Failure>> {
    let snap = Snapshot {
        text,
        lines: split_lines(text),
    };
    let nl = if crlf { "\r\n" } else { "\n" };
    let adapt = |s: &str| {
        if crlf && !s.contains('\r') {
            s.replace('\n', nl)
        } else {
            s.to_owned()
        }
    };
    let mut failures = Vec::new();
    let mut edits = Vec::new();
    for op in ops {
        let mut resolve = |tag: &str| match snap.locate(tag) {
            Ok(i) => Some(i),
            Err((hint, matches_at)) => {
                failures.push(Failure {
                    matches_at,
                    ..fail(op.index, "hashline_mismatch", hint)
                });
                None
            }
        };
        let first = resolve(&op.from);
        let last = if op.to == op.from {
            first
        } else {
            resolve(&op.to)
        };
        let (Some(first), Some(last)) = (first, last) else {
            continue;
        };
        if first > last {
            failures.push(fail(
                op.index,
                "hashline_range",
                "`from_hash` names a line after `to_hash`",
            ));
            continue;
        }
        let (first_line, last_line) = (&snap.lines[first], &snap.lines[last]);
        match &op.action {
            Action::Replace(new) => {
                let new = adapt(new);
                // Replace line content, retaining the final terminator; empty `new` removes the lines.
                let end = if new.is_empty() {
                    last_line.next
                } else {
                    last_line.end
                };
                if text[first_line.start..end] == new {
                    failures.push(fail(
                        op.index,
                        "empty_or_noop",
                        "the replacement equals the current lines",
                    ));
                    continue;
                }
                edits.push(Edit {
                    op: op.index,
                    start: first_line.start,
                    end,
                    new,
                    replace: true,
                    span: (2 * first + 1, 2 * last + 1),
                });
            }
            Action::InsertBefore(lines) | Action::InsertAfter(lines) => {
                // Whole lines: one trailing line ending is optional, so "x" and "x\n" are the same.
                let body = lines
                    .strip_suffix('\n')
                    .map(|s| s.strip_suffix('\r').unwrap_or(s));
                if lines.is_empty() {
                    failures.push(fail(op.index, "empty_or_noop", "nothing to insert"));
                    continue;
                }
                let body = adapt(body.unwrap_or(lines));
                let edit = if matches!(op.action, Action::InsertBefore(_)) {
                    Edit {
                        op: op.index,
                        start: first_line.start,
                        end: first_line.start,
                        new: body + nl,
                        replace: false,
                        span: (2 * first, 2 * first),
                    }
                } else if last_line.next > last_line.end {
                    Edit {
                        op: op.index,
                        start: last_line.next,
                        end: last_line.next,
                        new: body + nl,
                        replace: false,
                        span: (2 * last + 2, 2 * last + 2),
                    }
                } else {
                    // The last line has no terminator: add one first, and keep the file unterminated.
                    Edit {
                        op: op.index,
                        start: last_line.end,
                        end: last_line.end,
                        new: format!("{nl}{body}"),
                        replace: false,
                        span: (2 * last + 1, 2 * last + 2),
                    }
                };
                edits.push(edit);
            }
        }
    }
    failures.extend(overlaps(&edits));
    if !failures.is_empty() {
        failures.sort_by_key(|f| f.op);
        return Err(failures);
    }
    Ok((splice(text, edits), ops.len()))
}

/// Ops conflict when a replacement shares a line with another replacement or with an insertion
/// point inside it. Two insertions at one point are fine and keep their request order.
fn overlaps(edits: &[Edit]) -> Vec<Failure> {
    let mut replaced: Vec<&Edit> = edits.iter().filter(|e| e.replace).collect();
    replaced.sort_by_key(|e| e.span);
    let mut found = Vec::new();
    let mut conflict = |a: &Edit, b: &Edit| {
        let (a, b) = (a.op.min(b.op), a.op.max(b.op));
        found.push(fail(
            b,
            "hashline_overlap",
            format!("ops {a} and {b} target overlapping lines; merge them into one op"),
        ));
    };
    for pair in replaced.windows(2) {
        if pair[1].span.0 <= pair[0].span.1 {
            conflict(pair[0], pair[1]);
        }
    }
    for ins in edits.iter().filter(|e| !e.replace) {
        let at = replaced.partition_point(|r| r.span.0 <= ins.span.1);
        if let Some(r) = at.checked_sub(1).map(|i| replaced[i]) {
            if r.span.1 >= ins.span.0 {
                conflict(r, ins);
            }
        }
    }
    found
}

/// Assemble the result in one pass. At a shared position insertions come first, in request order.
fn splice(text: &str, mut edits: Vec<Edit>) -> String {
    edits.sort_by_key(|e| (e.start, e.replace, e.op));
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for e in edits {
        out.push_str(&text[cursor..e.start]);
        out.push_str(&e.new);
        cursor = e.end;
    }
    out.push_str(&text[cursor..]);
    out
}

/// Line ranges of `new` (0-based, end exclusive) that differ from `old`, each widened by
/// `context` lines and merged when they touch. A diff that runs out of time is still valid, only
/// less minimal.
pub fn changed_ranges(old: &str, new: &str, context: usize) -> Vec<std::ops::Range<usize>> {
    let (old, new): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let diff = similar::TextDiff::configure()
        .timeout(std::time::Duration::from_millis(500))
        .diff_slices(&old, &new);
    diff.grouped_ops(context)
        .iter()
        .filter_map(|group| {
            let range = group.first()?.new_range().start..group.last()?.new_range().end;
            (range.start < range.end).then_some(range)
        })
        .collect()
}

/// The lines of `text` inside `ranges` as `N:hash|line` rows (the format `probe` prints with
/// `hashlines: true`), hunks separated by `--`. Stops before `max_bytes`; the flag says it did.
pub fn tagged_windows(
    text: &str,
    ranges: &[std::ops::Range<usize>],
    max_bytes: usize,
    max_chars: usize,
) -> (String, bool) {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = String::new();
    for (n, range) in ranges.iter().enumerate() {
        if n > 0 {
            out.push_str("--\n");
        }
        for i in range.clone() {
            let row = format!("{}|{}\n", line_tag(i, lines[i]), head(lines[i], max_chars));
            if out.len() + row.len() > max_bytes {
                return (out, true);
            }
            out.push_str(&row);
        }
    }
    (out, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(text: &str, n: usize) -> String {
        line_tag(n - 1, text.lines().nth(n - 1).unwrap())
    }

    fn replace(index: usize, text: &str, from: usize, to: usize, new: &str) -> Op {
        Op {
            index,
            from: tag(text, from),
            to: tag(text, to),
            action: Action::Replace(new.into()),
        }
    }

    fn insert(index: usize, text: &str, at: usize, before: bool, new: &str) -> Op {
        let action = if before {
            Action::InsertBefore(new.into())
        } else {
            Action::InsertAfter(new.into())
        };
        Op {
            index,
            from: tag(text, at),
            to: tag(text, at),
            action,
        }
    }

    const TEXT: &str = "a\nb\nc\nd\ne\n";

    fn run(text: &str, ops: &[Op]) -> Result<String, Vec<(usize, &'static str)>> {
        edit(text, false, ops)
            .map(|(t, _)| t)
            .map_err(|f| f.iter().map(|f| (f.op, f.kind)).collect())
    }

    #[test]
    fn any_listing_order_gives_the_same_result() {
        let a = replace(0, TEXT, 2, 2, "B");
        let b = replace(1, TEXT, 4, 5, "D\nE\nF");
        let c = replace(2, TEXT, 1, 1, "");
        let want = "B\nc\nD\nE\nF\n";
        assert_eq!(run(TEXT, &[a, b, c]).unwrap(), want);
        let a = replace(2, TEXT, 2, 2, "B");
        let b = replace(1, TEXT, 4, 5, "D\nE\nF");
        let c = replace(0, TEXT, 1, 1, "");
        assert_eq!(run(TEXT, &[c, b, a]).unwrap(), want);
    }

    #[test]
    fn insertions_leave_the_anchor_line_alone_and_keep_request_order() {
        let ops = [
            insert(0, TEXT, 3, false, "after-c-1"),
            insert(1, TEXT, 4, true, "before-d"),
            insert(2, TEXT, 3, false, "after-c-2\n"),
            insert(3, TEXT, 1, true, "top"),
        ];
        assert_eq!(
            run(TEXT, &ops).unwrap(),
            "top\na\nb\nc\nafter-c-1\nbefore-d\nafter-c-2\nd\ne\n"
        );
    }

    #[test]
    fn insertion_next_to_a_replaced_block_lands_outside_it() {
        let ops = [
            insert(0, TEXT, 2, true, "x"),
            replace(1, TEXT, 2, 3, "BC"),
            insert(2, TEXT, 3, false, "y"),
            insert(3, TEXT, 4, true, "z"),
        ];
        assert_eq!(run(TEXT, &ops).unwrap(), "a\nx\nBC\ny\nz\nd\ne\n");
        let ops = [replace(0, TEXT, 2, 2, ""), insert(1, TEXT, 2, true, "x")];
        assert_eq!(run(TEXT, &ops).unwrap(), "a\nx\nc\nd\ne\n");
    }

    #[test]
    fn blank_line_replace_and_insert_before_share_a_position() {
        let text = "a\n\nb\n";
        let blank = Op {
            index: 0,
            from: line_tag(1, ""),
            to: line_tag(1, ""),
            action: Action::Replace("filled".into()),
        };
        let before = Op {
            index: 1,
            from: line_tag(1, ""),
            to: line_tag(1, ""),
            action: Action::InsertBefore("x".into()),
        };
        assert_eq!(run(text, &[blank, before]).unwrap(), "a\nx\nfilled\nb\n");
    }

    #[test]
    fn overlapping_targets_abort_without_writing() {
        let ops = [replace(0, TEXT, 2, 3, "x"), replace(1, TEXT, 3, 4, "y")];
        assert_eq!(run(TEXT, &ops), Err(vec![(1, "hashline_overlap")]));
        let ops = [replace(0, TEXT, 2, 4, "x"), insert(1, TEXT, 3, false, "y")];
        assert_eq!(run(TEXT, &ops), Err(vec![(1, "hashline_overlap")]));
        let ops = [replace(0, TEXT, 2, 2, "x"), replace(1, TEXT, 2, 2, "y")];
        assert_eq!(run(TEXT, &ops), Err(vec![(1, "hashline_overlap")]));
    }

    #[test]
    fn insert_after_an_unterminated_last_line_adds_the_separator() {
        let text = "a\nb";
        let ops = [insert(0, text, 2, false, "c")];
        assert_eq!(run(text, &ops).unwrap(), "a\nb\nc");
        let ops = [
            insert(0, text, 2, false, "c"),
            insert(1, text, 2, false, "d"),
        ];
        assert_eq!(run(text, &ops).unwrap(), "a\nb\nc\nd");
        let ops = [replace(0, text, 2, 2, "B"), insert(1, text, 2, false, "c")];
        assert_eq!(run(text, &ops), Err(vec![(1, "hashline_overlap")]));
    }

    #[test]
    fn crlf_is_kept_for_replacements_and_insertions() {
        let text = "a\r\nb\r\nc\r\n";
        let ops = [
            Op {
                index: 0,
                from: line_tag(1, "b"),
                to: line_tag(1, "b"),
                action: Action::Replace("x\ny".into()),
            },
            Op {
                index: 1,
                from: line_tag(2, "c"),
                to: line_tag(2, "c"),
                action: Action::InsertAfter("z\n".into()),
            },
        ];
        assert_eq!(
            edit(text, true, &ops).unwrap().0,
            "a\r\nx\r\ny\r\nc\r\nz\r\n"
        );
    }

    #[test]
    fn mismatch_says_where_the_content_went_and_what_the_line_holds() {
        let wrong_n = Op {
            index: 0,
            from: format!("2:{}", &line_tag(3, "d")[2..]),
            to: format!("2:{}", &line_tag(3, "d")[2..]),
            action: Action::Replace("x".into()),
        };
        let wrong_hash = Op {
            index: 1,
            from: "3:0000000000000000".into(),
            to: "3:0000000000000000".into(),
            action: Action::Replace("x".into()),
        };
        let past_end = Op {
            index: 2,
            from: "9:0000000000000000".into(),
            to: "9:0000000000000000".into(),
            action: Action::Replace("x".into()),
        };
        let junk = Op {
            index: 3,
            from: "2:bad".into(),
            to: "2:bad".into(),
            action: Action::Replace("x".into()),
        };
        let fails = edit(TEXT, false, &[wrong_n, wrong_hash, past_end, junk])
            .err()
            .unwrap();
        assert!(fails.iter().all(|f| f.kind == "hashline_mismatch"));
        assert!(fails[0].hint.contains("line 2 is `b`"), "{}", fails[0].hint);
        assert!(fails[0].hint.contains("use `4:"), "{}", fails[0].hint);
        assert_eq!(fails[0].matches_at, vec![4]);
        assert!(
            fails[1].hint.contains("no line has that hash"),
            "{}",
            fails[1].hint
        );
        assert!(fails[2].hint.contains("5 lines"), "{}", fails[2].hint);
        assert!(
            fails[3].hint.contains("not a probe tag"),
            "{}",
            fails[3].hint
        );
    }

    #[test]
    fn reversed_range_and_noop_are_refused() {
        let ops = [replace(0, TEXT, 3, 2, "x")];
        assert_eq!(run(TEXT, &ops), Err(vec![(0, "hashline_range")]));
        let ops = [replace(0, TEXT, 2, 2, "b")];
        assert_eq!(run(TEXT, &ops), Err(vec![(0, "empty_or_noop")]));
        let ops = [insert(0, TEXT, 2, true, "")];
        assert_eq!(run(TEXT, &ops), Err(vec![(0, "empty_or_noop")]));
    }

    #[test]
    fn changed_ranges_cover_each_hunk_with_context_and_merge_close_ones() {
        let old = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\n";
        let new = "a\nB\nc\nd\ne\nf\ng\nh\ni\nJ\n";
        assert_eq!(changed_ranges(old, new, 1), vec![0..3, 8..10]);
        assert_eq!(changed_ranges(old, new, 4), vec![0..10]);
        assert_eq!(
            changed_ranges(old, old, 2),
            Vec::<std::ops::Range<usize>>::new()
        );
        // lines removed leave only their neighbours; the whole file removed leaves nothing
        assert_eq!(changed_ranges("a\nb\nc\n", "a\nc\n", 1), vec![0..2]);
        assert!(changed_ranges("a\nb\n", "", 2).is_empty());
        assert_eq!(changed_ranges("", "x\ny\n", 2), vec![0..2]);
    }

    #[test]
    fn tagged_windows_print_probe_rows_and_obey_the_budget() {
        let text = "alpha\nbeta\ngamma\ndelta\n";
        let (out, cut) = tagged_windows(text, &[0..1, 3..4], 1000, 200);
        assert!(!cut);
        let want = format!(
            "{}|alpha\n--\n{}|delta\n",
            line_tag(0, "alpha"),
            line_tag(3, "delta")
        );
        assert_eq!(out, want);
        // every printed tag is one a hashline op accepts
        assert!(Snapshot {
            text,
            lines: split_lines(text)
        }
        .locate(out.split('|').next().unwrap())
        .is_ok());
        let (out, cut) = tagged_windows(text, std::slice::from_ref(&(0..4)), 40, 200);
        assert!(cut && out.len() <= 40, "{out}");
        let (out, _) = tagged_windows(
            "x".repeat(30).as_str(),
            std::slice::from_ref(&(0..1)),
            1000,
            10,
        );
        assert!(out.trim_end().ends_with("xxxxxxxxxx…"), "{out}");
    }
}
