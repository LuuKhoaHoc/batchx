use crate::snapshot;
use std::ops::Range;

pub fn line_tag(index: usize, text: &str) -> String {
    format!("{}:{}", index + 1, snapshot::tag(text.as_bytes()))
}

fn locate(text: &str, tag: &str) -> Option<(Range<usize>, usize)> {
    let (n, _) = tag.split_once(':')?;
    let index = n.parse::<usize>().ok()?.checked_sub(1)?;
    let mut lines = text.split_inclusive('\n');
    let mut start = 0;
    for _ in 0..index {
        start += lines.next()?.len();
    }
    let raw = lines.next()?;
    let line = raw
        .strip_suffix('\n')
        .map_or(raw, |s| s.strip_suffix('\r').unwrap_or(s));
    (line_tag(index, line) == tag).then_some((start..start + line.len(), start + raw.len()))
}

pub fn edit(
    text: &str,
    crlf: bool,
    from: &str,
    to: &str,
    new: &str,
    ceiling: usize,
) -> Result<(String, usize), &'static str> {
    let ((first, _), (last, end)) = locate(text, from)
        .zip(locate(text, to))
        .ok_or("hashline_mismatch")?;
    if first.start > last.start || end > ceiling {
        return Err("hashline_order");
    }
    let nl = if crlf { "\r\n" } else { "\n" };
    let new = if crlf && !new.contains('\r') {
        new.replace('\n', nl)
    } else {
        new.to_owned()
    };
    // Replace line content, retaining the final terminator. Empty `new` removes the lines.
    let span = first.start..if new.is_empty() { end } else { last.end };
    if text[span.clone()] == new {
        return Err("empty_or_noop");
    }
    let start = span.start;
    let mut next = text.to_owned();
    next.replace_range(span, &new);
    Ok((next, start))
}
