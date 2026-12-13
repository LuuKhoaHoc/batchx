//! Span-aware JSON edits for `batchx apply`: `{"set": "/a/b", "value": ...}` and
//! `{"delete": "/a/b"}` (paths are RFC 6901 JSON Pointers, so keys that contain dots work).
//!
//! The document is never re-serialised. A small strict parser records the byte span of every
//! value, and only the bytes of the touched member are spliced, so a one-key edit is a one-line
//! diff whatever the file's formatting. Every edit is then re-parsed and compared with the same
//! edit applied to the parsed value; a mismatch is an error, never a silent corruption.

use serde_json::Value;

pub struct JsonError {
    pub kind: &'static str,
    pub hint: String,
}

pub(crate) fn err(kind: &'static str, hint: impl Into<String>) -> JsonError {
    JsonError {
        kind,
        hint: hint.into(),
    }
}

#[derive(Clone, Debug)]
pub enum JsonOp {
    Set { ptr: String, value: Value },
    Delete { ptr: String },
}

impl JsonOp {
    pub fn pointer(&self) -> &str {
        match self {
            Self::Set { ptr, .. } | Self::Delete { ptr } => ptr,
        }
    }

    pub fn value(&self) -> Option<&Value> {
        match self {
            Self::Set { value, .. } => Some(value),
            Self::Delete { .. } => None,
        }
    }
}

const MAX_DEPTH: usize = 256;
/// A new array of scalars at most this long (compact) stays on one line.
const INLINE_ARRAY_CHARS: usize = 60;

#[derive(Debug)]
enum Node {
    Scalar {
        start: usize,
        end: usize,
    },
    Array {
        start: usize,
        end: usize,
        items: Vec<Node>,
    },
    Object {
        start: usize,
        end: usize,
        members: Vec<Member>,
    },
}

#[derive(Debug)]
struct Member {
    key: String,
    /// Offset of the key's opening quote.
    start: usize,
    value: Node,
}

impl Node {
    fn start(&self) -> usize {
        match self {
            Node::Scalar { start, .. } | Node::Array { start, .. } | Node::Object { start, .. } => {
                *start
            }
        }
    }
    fn end(&self) -> usize {
        match self {
            Node::Scalar { end, .. } | Node::Array { end, .. } | Node::Object { end, .. } => *end,
        }
    }
}

struct Parser<'a> {
    s: &'a str,
    b: &'a [u8],
    i: usize,
    depth: usize,
}

fn line_col(s: &str, pos: usize) -> (usize, usize) {
    let pos = pos.min(s.len());
    let line = s.as_bytes()[..pos].iter().filter(|b| **b == b'\n').count() + 1;
    let col = pos - s[..pos].rfind('\n').map_or(0, |i| i + 1) + 1;
    (line, col)
}

impl<'a> Parser<'a> {
    fn fail(&self, what: &str) -> JsonError {
        let (line, col) = line_col(self.s, self.i);
        err(
            "json_parse_error",
            format!("{what} at line {line}, column {col}"),
        )
    }

    fn ws(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    fn string(&mut self) -> Result<(usize, usize), JsonError> {
        let start = self.i;
        self.i += 1;
        loop {
            match self.peek() {
                None => return Err(self.fail("unterminated string")),
                Some(b'"') => {
                    self.i += 1;
                    break;
                }
                Some(b'\\') => self.i += 2,
                Some(c) if c < 0x20 => return Err(self.fail("control character in a string")),
                Some(_) => self.i += 1,
            }
        }
        if self.i > self.b.len() || serde_json::from_str::<String>(&self.s[start..self.i]).is_err()
        {
            return Err(self.fail("invalid string"));
        }
        Ok((start, self.i))
    }

    fn value(&mut self) -> Result<Node, JsonError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.fail("nesting too deep"));
        }
        let node = match self.peek() {
            None => return Err(self.fail("unexpected end of input")),
            Some(b'{') => self.object()?,
            Some(b'[') => self.array()?,
            Some(b'"') => {
                let (start, end) = self.string()?;
                Node::Scalar { start, end }
            }
            Some(_) => {
                let start = self.i;
                while self.i < self.b.len()
                    && !matches!(
                        self.b[self.i],
                        b',' | b']' | b'}' | b' ' | b'\t' | b'\n' | b'\r'
                    )
                {
                    self.i += 1;
                }
                let token = &self.s[start..self.i];
                if token.is_empty() || serde_json::from_str::<Value>(token).is_err() {
                    self.i = start;
                    return Err(self.fail("expected a JSON value"));
                }
                Node::Scalar { start, end: self.i }
            }
        };
        self.depth -= 1;
        Ok(node)
    }

    fn object(&mut self) -> Result<Node, JsonError> {
        let start = self.i;
        self.i += 1;
        let mut members = Vec::new();
        self.ws();
        if self.peek() == Some(b'}') {
            self.i += 1;
            return Ok(Node::Object {
                start,
                end: self.i,
                members,
            });
        }
        loop {
            self.ws();
            if self.peek() != Some(b'"') {
                return Err(self.fail("expected a string key"));
            }
            let (ks, ke) = self.string()?;
            let key = serde_json::from_str::<String>(&self.s[ks..ke])
                .map_err(|_| self.fail("invalid key"))?;
            self.ws();
            if self.peek() != Some(b':') {
                return Err(self.fail("expected `:`"));
            }
            self.i += 1;
            self.ws();
            let value = self.value()?;
            members.push(Member {
                key,
                start: ks,
                value,
            });
            self.ws();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b'}') => {
                    self.i += 1;
                    break;
                }
                _ => return Err(self.fail("expected `,` or `}`")),
            }
        }
        Ok(Node::Object {
            start,
            end: self.i,
            members,
        })
    }

    fn array(&mut self) -> Result<Node, JsonError> {
        let start = self.i;
        self.i += 1;
        let mut items = Vec::new();
        self.ws();
        if self.peek() == Some(b']') {
            self.i += 1;
            return Ok(Node::Array {
                start,
                end: self.i,
                items,
            });
        }
        loop {
            self.ws();
            items.push(self.value()?);
            self.ws();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b']') => {
                    self.i += 1;
                    break;
                }
                _ => return Err(self.fail("expected `,` or `]`")),
            }
        }
        Ok(Node::Array {
            start,
            end: self.i,
            items,
        })
    }
}

fn parse_document(text: &str) -> Result<Node, JsonError> {
    let mut p = Parser {
        s: text,
        b: text.as_bytes(),
        i: 0,
        depth: 0,
    };
    if text.starts_with('\u{feff}') {
        p.i = '\u{feff}'.len_utf8();
    }
    p.ws();
    let node = p.value()?;
    p.ws();
    if p.i != p.b.len() {
        return Err(p.fail("unexpected characters after the JSON value"));
    }
    Ok(node)
}

pub(crate) fn tokens(ptr: &str) -> Result<Vec<String>, JsonError> {
    if !ptr.starts_with('/') {
        return Err(err(
            "json_bad_pointer",
            "a pointer starts with `/`, like `/compilerOptions/strict`; write `~1` for `/` and `~0` for `~` inside a key",
        ));
    }
    ptr[1..]
        .split('/')
        .map(|token| {
            if token
                .match_indices('~')
                .any(|(i, _)| !matches!(token.as_bytes().get(i + 1), Some(b'0' | b'1')))
            {
                return Err(err(
                    "json_bad_pointer",
                    "use `~1` for `/` and `~0` for `~` inside a key",
                ));
            }
            Ok(token.replace("~1", "/").replace("~0", "~"))
        })
        .collect()
}

fn shown(toks: &[String]) -> String {
    toks.iter()
        .map(|t| format!("/{}", t.replace('~', "~0").replace('/', "~1")))
        .collect()
}

enum Found<'a> {
    Node(&'a Node),
    /// `toks[depth]` is absent from `parent` (an object), or is `-` on an array.
    Missing {
        parent: &'a Node,
        depth: usize,
    },
}

fn resolve<'a>(root: &'a Node, toks: &[String]) -> Result<Found<'a>, JsonError> {
    let mut cur = root;
    for (d, t) in toks.iter().enumerate() {
        match cur {
            Node::Object { members, .. } => {
                let hits: Vec<&Member> = members.iter().filter(|m| m.key == *t).collect();
                match hits.len() {
                    0 => return Ok(Found::Missing { parent: cur, depth: d }),
                    1 => cur = &hits[0].value,
                    _ => {
                        return Err(err(
                            "json_duplicate_key",
                            format!(
                                "`{}` appears more than once in the file; edit it with an `old`/`new` op",
                                shown(&toks[..=d])
                            ),
                        ))
                    }
                }
            }
            Node::Array { items, .. } => {
                if t == "-" {
                    return Ok(Found::Missing {
                        parent: cur,
                        depth: d,
                    });
                }
                let Ok(i) = t.parse::<usize>() else {
                    return Err(err(
                        "json_bad_pointer",
                        format!("`{t}` is not an array index (use a number, or `-` to append)"),
                    ));
                };
                match items.get(i) {
                    Some(n) => cur = n,
                    None => {
                        return Err(err(
                            "json_path_missing",
                            format!(
                                "`{}` has {} items, index {i} is out of range (`-` appends)",
                                shown(&toks[..d]),
                                items.len()
                            ),
                        ))
                    }
                }
            }
            Node::Scalar { .. } => {
                return Err(err(
                    "json_path_blocked",
                    format!("`{}` is a scalar, it has no `{t}`", shown(&toks[..d])),
                ))
            }
        }
    }
    Ok(Found::Node(cur))
}

struct Edit {
    start: usize,
    end: usize,
    text: String,
}

fn splice(text: &str, mut edits: Vec<Edit>) -> String {
    edits.sort_by_key(|e| std::cmp::Reverse(e.start));
    let mut out = text.to_string();
    for e in edits {
        out.replace_range(e.start..e.end, &e.text);
    }
    out
}

struct Fmt<'a> {
    nl: &'a str,
    unit: String,
}

/// Indent unit of the file: the leading whitespace of its first indented line.
fn detect_unit(text: &str) -> String {
    for line in text.lines() {
        let ws: String = line
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        if !ws.is_empty() && line.len() > ws.len() {
            return ws;
        }
    }
    "  ".into()
}

fn line_start(text: &str, pos: usize) -> usize {
    text[..pos].rfind('\n').map_or(0, |i| i + 1)
}

fn line_indent(text: &str, pos: usize) -> String {
    text[line_start(text, pos)..]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect()
}

/// The indent of the line `pos` begins, when nothing but whitespace precedes `pos` on it.
fn starts_own_line(text: &str, pos: usize) -> Option<String> {
    let before = &text[line_start(text, pos)..pos];
    before
        .chars()
        .all(|c| c == ' ' || c == '\t')
        .then(|| before.to_string())
}

fn json_string(s: &str) -> String {
    serde_json::to_string(s).expect("a string always serialises")
}

fn compact(v: &Value) -> String {
    serde_json::to_string(v).expect("a JSON value always serialises")
}

fn is_scalar(v: &Value) -> bool {
    !matches!(v, Value::Object(_) | Value::Array(_))
}

fn pretty(v: &Value, base: &str, f: &Fmt, out: &mut String) {
    let inner = format!("{base}{}", f.unit);
    match v {
        Value::Object(m) if !m.is_empty() => {
            out.push('{');
            for (i, (k, x)) in m.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(f.nl);
                out.push_str(&inner);
                out.push_str(&json_string(k));
                out.push_str(": ");
                pretty(x, &inner, f, out);
            }
            out.push_str(f.nl);
            out.push_str(base);
            out.push('}');
        }
        Value::Array(a) if !a.is_empty() => {
            if a.iter().all(is_scalar) && compact(v).len() <= INLINE_ARRAY_CHARS {
                let items: Vec<String> = a.iter().map(compact).collect();
                out.push('[');
                out.push_str(&items.join(", "));
                out.push(']');
                return;
            }
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(f.nl);
                out.push_str(&inner);
                pretty(x, &inner, f, out);
            }
            out.push_str(f.nl);
            out.push_str(base);
            out.push(']');
        }
        _ => out.push_str(&compact(v)),
    }
}

fn render(v: &Value, base: &str, f: &Fmt) -> String {
    let mut out = String::new();
    pretty(v, base, f, &mut out);
    out
}

pub(crate) fn nest(rest: &[String], value: &Value) -> Value {
    rest.iter().rev().fold(value.clone(), |inner, key| {
        let mut m = serde_json::Map::new();
        m.insert(key.clone(), inner);
        Value::Object(m)
    })
}

fn insert_member(text: &str, obj: &Node, key: &str, v: &Value, f: &Fmt) -> Vec<Edit> {
    let Node::Object {
        start,
        end,
        members,
    } = obj
    else {
        unreachable!("insert_member is only called on objects")
    };
    if let Some(last) = members.last() {
        let at = last.value.end();
        if let Some(indent) = starts_own_line(text, last.start) {
            return vec![Edit {
                start: at,
                end: at,
                text: format!(
                    ",{}{indent}{}: {}",
                    f.nl,
                    json_string(key),
                    render(v, &indent, f)
                ),
            }];
        }
        return vec![Edit {
            start: at,
            end: at,
            text: format!(", {}: {}", json_string(key), compact(v)),
        }];
    }
    let base = line_indent(text, *start);
    let inner = format!("{base}{}", f.unit);
    vec![Edit {
        start: *start,
        end: *end,
        text: format!(
            "{{{nl}{inner}{}: {}{nl}{base}}}",
            json_string(key),
            render(v, &inner, f),
            nl = f.nl
        ),
    }]
}

fn append_item(text: &str, arr: &Node, v: &Value, f: &Fmt) -> Vec<Edit> {
    let Node::Array { start, end, items } = arr else {
        unreachable!("append_item is only called on arrays")
    };
    if let Some(last) = items.last() {
        let at = last.end();
        if let Some(indent) = starts_own_line(text, last.start()) {
            return vec![Edit {
                start: at,
                end: at,
                text: format!(",{}{indent}{}", f.nl, render(v, &indent, f)),
            }];
        }
        return vec![Edit {
            start: at,
            end: at,
            text: format!(", {}", compact(v)),
        }];
    }
    let base = line_indent(text, *start);
    let inner = format!("{base}{}", f.unit);
    let body = if is_scalar(v) {
        format!("[{}]", compact(v))
    } else {
        format!("[{nl}{inner}{}{nl}{base}]", render(v, &inner, f), nl = f.nl)
    };
    vec![Edit {
        start: *start,
        end: *end,
        text: body,
    }]
}

fn set(
    text: &str,
    root: &Node,
    toks: &[String],
    value: &Value,
    f: &Fmt,
) -> Result<Vec<Edit>, JsonError> {
    match resolve(root, toks)? {
        Found::Node(n) => {
            let (s, e) = (n.start(), n.end());
            let old: Value = serde_json::from_str(&text[s..e])
                .map_err(|e| err("json_parse_error", e.to_string()))?;
            if old == *value {
                return Err(err("empty_or_noop", "the value already equals `value`"));
            }
            Ok(vec![Edit {
                start: s,
                end: e,
                text: render(value, &line_indent(text, s), f),
            }])
        }
        Found::Missing { parent, depth } => {
            let rest = &toks[depth + 1..];
            match parent {
                Node::Object { .. } => Ok(insert_member(
                    text,
                    parent,
                    &toks[depth],
                    &nest(rest, value),
                    f,
                )),
                _ => {
                    if !rest.is_empty() {
                        return Err(err(
                            "json_path_missing",
                            "`-` appends to an array and must be the last token",
                        ));
                    }
                    Ok(append_item(text, parent, value, f))
                }
            }
        }
    }
}

fn skip_blanks(text: &str, mut i: usize) -> usize {
    while text[i..].starts_with([' ', '\t']) {
        i += 1;
    }
    i
}

fn delete(text: &str, root: &Node, toks: &[String]) -> Result<Vec<Edit>, JsonError> {
    let (last, parents) = toks.split_last().expect("a pointer has at least one token");
    let parent = match resolve(root, parents)? {
        Found::Node(n) => n,
        Found::Missing { .. } => {
            return Err(err(
                "json_path_missing",
                format!("`{}` does not exist", shown(parents)),
            ))
        }
    };
    let missing = || {
        err(
            "json_path_missing",
            format!("`{}` does not exist, nothing to delete", shown(toks)),
        )
    };
    // (start, end) of every child; the target's index.
    let (kids, idx): (Vec<(usize, usize)>, usize) = match parent {
        Node::Object { members, .. } => {
            let hits: Vec<usize> = members
                .iter()
                .enumerate()
                .filter(|(_, m)| m.key == *last)
                .map(|(i, _)| i)
                .collect();
            match hits.as_slice() {
                [] => return Err(missing()),
                [i] => (
                    members.iter().map(|m| (m.start, m.value.end())).collect(),
                    *i,
                ),
                _ => {
                    return Err(err(
                        "json_duplicate_key",
                        format!("`{}` appears more than once in the file", shown(toks)),
                    ))
                }
            }
        }
        Node::Array { items, .. } => {
            let Ok(i) = last.parse::<usize>() else {
                return Err(err(
                    "json_bad_pointer",
                    format!("`{last}` is not an array index"),
                ));
            };
            if i >= items.len() {
                return Err(missing());
            }
            (items.iter().map(|n| (n.start(), n.end())).collect(), i)
        }
        Node::Scalar { .. } => {
            return Err(err(
                "json_path_blocked",
                format!("`{}` is a scalar", shown(parents)),
            ))
        }
    };
    let (ps, pe) = (parent.start(), parent.end());
    if kids.len() == 1 {
        let empty = if matches!(parent, Node::Object { .. }) {
            "{}"
        } else {
            "[]"
        };
        return Ok(vec![Edit {
            start: ps,
            end: pe,
            text: empty.into(),
        }]);
    }
    let (ks, ke) = kids[idx];
    if starts_own_line(text, ks).is_some() {
        let mut after = skip_blanks(text, ke);
        if text[after..].starts_with(',') {
            after = skip_blanks(text, after + 1);
        }
        let line_end = if text[after..].starts_with("\r\n") {
            Some(after + 2)
        } else if text[after..].starts_with('\n') {
            Some(after + 1)
        } else {
            None
        };
        if let Some(line_end) = line_end {
            let mut edits = vec![Edit {
                start: line_start(text, ks),
                end: line_end,
                text: String::new(),
            }];
            if idx == kids.len() - 1 {
                // The previous entry loses its successor, so it loses its comma.
                let mut c = kids[idx - 1].1;
                while text[c..].starts_with([' ', '\t', '\r', '\n']) {
                    c += 1;
                }
                if text[c..].starts_with(',') {
                    edits.push(Edit {
                        start: c,
                        end: c + 1,
                        text: String::new(),
                    });
                }
            }
            return Ok(edits);
        }
    }
    // Inline entry (or other entries share its line): cut it with one adjoining comma.
    Ok(vec![if idx + 1 < kids.len() {
        Edit {
            start: ks,
            end: kids[idx + 1].0,
            text: String::new(),
        }
    } else {
        Edit {
            start: kids[idx - 1].1,
            end: ke,
            text: String::new(),
        }
    }])
}

/// The same edit on the parsed value: the oracle the spliced text is checked against.
fn model(v: &mut Value, toks: &[String], op: &JsonOp) {
    let (last, parents) = toks.split_last().expect("a pointer has at least one token");
    let creating = matches!(op, JsonOp::Set { .. });
    let mut cur = v;
    for t in parents {
        cur = match cur {
            Value::Object(m) => {
                if creating && !m.contains_key(t) {
                    m.insert(t.clone(), Value::Object(serde_json::Map::new()));
                }
                match m.get_mut(t) {
                    Some(x) => x,
                    None => return,
                }
            }
            Value::Array(a) => match t.parse::<usize>().ok().and_then(|i| a.get_mut(i)) {
                Some(x) => x,
                None => return,
            },
            _ => return,
        };
    }
    match (cur, op) {
        (Value::Object(m), JsonOp::Set { value, .. }) => {
            m.insert(last.clone(), value.clone());
        }
        (Value::Object(m), JsonOp::Delete { .. }) => {
            m.shift_remove(last);
        }
        (Value::Array(a), JsonOp::Set { value, .. }) => {
            if last == "-" {
                a.push(value.clone());
            } else if let Some(slot) = last.parse::<usize>().ok().and_then(|i| a.get_mut(i)) {
                *slot = value.clone();
            }
        }
        (Value::Array(a), JsonOp::Delete { .. }) => {
            if let Ok(i) = last.parse::<usize>() {
                if i < a.len() {
                    a.remove(i);
                }
            }
        }
        _ => {}
    }
}

fn strip_bom(s: &str) -> &str {
    s.strip_prefix('\u{feff}').unwrap_or(s)
}

// Blank comments and trailing commas without changing byte offsets. The span editor then
// works on strict JSON, while the actual splice uses the original source.
fn jsonc_view(text: &str) -> Result<String, JsonError> {
    let b = text.as_bytes();
    let mut masked = b.to_vec();
    let mut i = 0;
    let mut comma = None;
    let mut previous_can_end_value = false;
    while i < b.len() {
        match b[i] {
            b'"' => {
                comma = None;
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
            }
            b'/' if matches!(b.get(i + 1), Some(b'/' | b'*')) => {
                let start = i;
                i += 2;
                if b[start + 1] == b'/' {
                    while i < b.len() && !matches!(b[i], b'\r' | b'\n') {
                        i += 1;
                    }
                } else {
                    while i + 1 < b.len() && &b[i..i + 2] != b"*/" {
                        i += 1;
                    }
                    if i + 1 >= b.len() {
                        return Err(err("json_parse_error", "unterminated JSONC block comment"));
                    }
                    i += 2;
                }
                for c in &mut masked[start..i] {
                    if !matches!(*c, b'\r' | b'\n') {
                        *c = b' ';
                    }
                }
                continue;
            }
            b',' => comma = previous_can_end_value.then_some(i),
            b'}' | b']' => {
                if let Some(j) = comma.take() {
                    masked[j] = b' ';
                }
            }
            b' ' | b'\t' | b'\r' | b'\n' => {
                i += 1;
                continue;
            }
            _ => comma = None,
        }
        previous_can_end_value = b
            .get(i)
            .is_some_and(|end| !matches!(end, b',' | b':' | b'{' | b'['));
        i += 1;
    }
    Ok(String::from_utf8(masked).expect("masking removes complete UTF-8 comments"))
}

// Deleting the last item also removes its trailing comma. Keep comment-only lines and
// blank out only syntax spans; when the existing splice would eat trivia, refuse it.
fn jsonc_splice(text: &str, masked: &str, edits: Vec<Edit>) -> Result<String, JsonError> {
    for edit in &edits {
        let raw = &text[edit.start..edit.end];
        let clean = &masked[edit.start..edit.end];
        let would_erase_comment = raw
            .bytes()
            .zip(clean.bytes())
            .any(|(r, m)| r != m && r != b',')
            || raw
                .match_indices(['/', '*'])
                .any(|(i, _)| clean.as_bytes()[i] == b' ');
        if would_erase_comment {
            return Err(err(
                "jsonc_comment_overlap",
                "pointer edit would remove a comment; use an explicit text or hashline edit",
            ));
        }
        // If a line-wise delete spans a trailing comma it has already removed it. For an
        // inline final delete the old trailing comma remains valid after the preceding item.
    }
    Ok(splice(text, edits))
}

/// The value of a JSON document that may hold comments and trailing commas.
pub fn jsonc_value(text: &str) -> Result<Value, JsonError> {
    serde_json::from_str(&jsonc_view(text)?).map_err(|e| err("json_parse_error", e.to_string()))
}

pub fn apply_jsonc(text: &str, crlf: bool, op: &JsonOp) -> Result<String, JsonError> {
    let mask = jsonc_view(text)?;
    let toks = tokens(op.pointer())?;
    let root = parse_document(&mask)?;
    let f = Fmt {
        nl: if crlf { "\r\n" } else { "\n" },
        unit: detect_unit(text),
    };
    let edits = match op {
        JsonOp::Set { value, .. } => {
            match resolve(&root, &toks)? {
                Found::Missing { parent, .. }
                    if matches!(parent, Node::Object { members, .. } if members.is_empty())
                        || matches!(parent, Node::Array { items, .. } if items.is_empty()) =>
                {
                    let mut edits = set(&mask, &root, &toks, value, &f)?;
                    let edit = &mut edits[0];
                    // Insert immediately after the opener rather than replacing an empty
                    // collection's entire span; its comments belong to the collection.
                    if text[edit.start..edit.end] != mask[edit.start..edit.end] {
                        edit.start += 1;
                        edit.end = edit.start;
                        edit.text = edit.text[1..edit.text.len() - 1].to_owned();
                    }
                    edits
                }
                Found::Missing { parent, .. } => {
                    let mut edits = set(&mask, &root, &toks, value, &f)?;
                    let edit = &mut edits[0];
                    let close = parent.end() - 1;
                    // Append on a new line when there is an inline comment after the old
                    // last entry, so the comment continues to describe that entry.
                    if edit.start == edit.end
                        && text[edit.start..close]
                            .bytes()
                            .zip(mask[edit.start..close].bytes())
                            .any(|(a, b)| a != b && a != b',')
                    {
                        if let Some(indent) = starts_own_line(text, close) {
                            let originally_trailing =
                                text.as_bytes().get(edit.start..close).is_some_and(|tail| {
                                    tail.iter()
                                        .zip(mask.as_bytes()[edit.start..close].iter())
                                        .take_while(|(raw, clean)| {
                                            **raw == **clean || **raw == b','
                                        })
                                        .any(|(raw, clean)| *raw == b',' && *clean == b' ')
                                });
                            if let Some(addition) = edit.text.strip_prefix(&format!(",{}", f.nl)) {
                                let at = close - indent.len();
                                let mut extra = vec![Edit {
                                    start: at,
                                    end: at,
                                    text: format!(
                                        "{addition}{}{nl}",
                                        if originally_trailing { "," } else { "" },
                                        nl = f.nl
                                    ),
                                }];
                                if !originally_trailing {
                                    extra.push(Edit {
                                        start: edit.start,
                                        end: edit.end,
                                        text: ",".into(),
                                    });
                                }
                                edits = extra;
                            }
                        }
                    }
                    edits
                }
                _ => set(&mask, &root, &toks, value, &f)?,
            }
        }
        JsonOp::Delete { .. } => delete(&mask, &root, &toks)?,
    };
    let out = jsonc_splice(text, &mask, edits)?;
    let mut expected: Value = serde_json::from_str(strip_bom(&mask))
        .map_err(|e| err("json_parse_error", e.to_string()))?;
    model(&mut expected, &toks, op);
    let after: Value = serde_json::from_str(strip_bom(&jsonc_view(&out)?))
        .map_err(|e| err("json_edit_mismatch", e.to_string()))?;
    if after != expected {
        return Err(err("json_edit_mismatch", "JSONC edit did not round-trip"));
    }
    Ok(out)
}

pub fn apply(text: &str, crlf: bool, op: &JsonOp) -> Result<String, JsonError> {
    let root = parse_document(text)?;
    let f = Fmt {
        nl: if crlf { "\r\n" } else { "\n" },
        unit: detect_unit(text),
    };
    let ptr = match op {
        JsonOp::Set { ptr, .. } | JsonOp::Delete { ptr } => ptr,
    };
    let toks = tokens(ptr)?;
    let edits = match op {
        JsonOp::Set { value, .. } => set(text, &root, &toks, value, &f)?,
        JsonOp::Delete { .. } => delete(text, &root, &toks)?,
    };
    let out = splice(text, edits);

    let mut expected: Value = serde_json::from_str(strip_bom(text))
        .map_err(|e| err("json_parse_error", e.to_string()))?;
    model(&mut expected, &toks, op);
    let after: Value = serde_json::from_str(strip_bom(&out)).map_err(|e| {
        err(
            "json_edit_mismatch",
            format!("internal check: the edited text is not valid JSON ({e}); nothing was written"),
        )
    })?;
    if after != expected {
        return Err(err(
            "json_edit_mismatch",
            "internal check: the edited text does not equal the intended value; nothing was written",
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set_(text: &str, ptr: &str, v: Value) -> Result<String, JsonError> {
        apply(
            text,
            false,
            &JsonOp::Set {
                ptr: ptr.into(),
                value: v,
            },
        )
    }
    fn del(text: &str, ptr: &str) -> Result<String, JsonError> {
        apply(text, false, &JsonOp::Delete { ptr: ptr.into() })
    }
    fn ok(r: Result<String, JsonError>) -> String {
        match r {
            Ok(s) => s,
            Err(e) => panic!("{}: {}", e.kind, e.hint),
        }
    }
    fn kind(r: Result<String, JsonError>) -> &'static str {
        match r {
            Ok(s) => panic!("expected an error, got {s}"),
            Err(e) => e.kind,
        }
    }

    const DOC: &str = "{\n  \"name\": \"x\",\n  \"a.b\": 1,\n  \"deps\": {\n    \"r\": \"1\",\n    \"s\": \"2\"\n  },\n  \"files\": [\"dist\"]\n}\n";

    #[test]
    fn replaces_only_the_value_bytes() {
        let out = ok(set_(DOC, "/name", "y".into()));
        assert_eq!(out, DOC.replace("\"x\"", "\"y\""));
        let out = ok(set_(DOC, "/deps/s", "3".into()));
        assert_eq!(out, DOC.replace("\"2\"", "\"3\""));
    }

    #[test]
    fn dotted_keys_and_escapes_are_addressed_by_pointer() {
        let out = ok(set_(DOC, "/a.b", 2.into()));
        assert_eq!(out, DOC.replace("\"a.b\": 1", "\"a.b\": 2"));
        let doc = "{\n  \"a/b\": 1,\n  \"c~d\": 2\n}\n";
        assert_eq!(ok(set_(doc, "/a~1b", 9.into())), doc.replace("1", "9"));
        assert_eq!(ok(set_(doc, "/c~0d", 9.into())), doc.replace("2", "9"));
    }

    #[test]
    fn adds_a_member_after_the_last_one_with_the_files_indent() {
        let out = ok(set_(DOC, "/deps/t", "3".into()));
        assert!(
            out.contains("    \"s\": \"2\",\n    \"t\": \"3\"\n  },"),
            "{out}"
        );
        let tabs = "{\n\t\"a\": 1\n}\n";
        assert_eq!(
            ok(set_(tabs, "/b", 2.into())),
            "{\n\t\"a\": 1,\n\t\"b\": 2\n}\n"
        );
    }

    #[test]
    fn missing_parents_are_created_and_empty_objects_expand() {
        let out = ok(set_(DOC, "/x/y/z", true.into()));
        assert!(
            out.contains(",\n  \"x\": {\n    \"y\": {\n      \"z\": true\n    }\n  }\n}"),
            "{out}"
        );
        let out = ok(set_("{}\n", "/a", 1.into()));
        assert_eq!(out, "{\n  \"a\": 1\n}\n");
        let out = ok(set_("{\n  \"o\": {}\n}\n", "/o/k", "v".into()));
        assert_eq!(out, "{\n  \"o\": {\n    \"k\": \"v\"\n  }\n}\n");
    }

    #[test]
    fn inline_objects_stay_inline() {
        assert_eq!(ok(set_("{\"a\":1}", "/b", 2.into())), "{\"a\":1, \"b\": 2}");
        assert_eq!(ok(del("{\"a\":1,\"b\":2}", "/a")), "{\"b\":2}");
        assert_eq!(ok(del("{\"a\":1,\"b\":2}", "/b")), "{\"a\":1}");
    }

    #[test]
    fn deleting_fixes_commas_and_drops_the_line() {
        assert_eq!(
            ok(del(DOC, "/name")),
            DOC.replace("  \"name\": \"x\",\n", "")
        );
        assert_eq!(
            ok(del(DOC, "/deps/s")),
            DOC.replace(
                "    \"r\": \"1\",\n    \"s\": \"2\"\n",
                "    \"r\": \"1\"\n"
            )
        );
        assert_eq!(ok(del("{\n  \"a\": 1\n}\n", "/a")), "{}\n");
    }

    #[test]
    fn arrays_append_replace_and_delete() {
        let out = ok(set_(DOC, "/files/-", "lib".into()));
        assert!(out.contains("\"files\": [\"dist\", \"lib\"]"), "{out}");
        let out = ok(set_(DOC, "/files/0", "out".into()));
        assert!(out.contains("\"files\": [\"out\"]"), "{out}");
        let doc = "{\n  \"l\": [\n    1,\n    2,\n    3\n  ]\n}\n";
        assert_eq!(
            ok(del(doc, "/l/1")),
            "{\n  \"l\": [\n    1,\n    3\n  ]\n}\n"
        );
        assert_eq!(
            ok(del(doc, "/l/2")),
            "{\n  \"l\": [\n    1,\n    2\n  ]\n}\n"
        );
        assert_eq!(
            ok(set_(doc, "/l/-", 4.into())),
            "{\n  \"l\": [\n    1,\n    2,\n    3,\n    4\n  ]\n}\n"
        );
        assert_eq!(ok(set_("{\"l\":[]}", "/l/-", 1.into())), "{\"l\":[1]}");
    }

    #[test]
    fn new_containers_are_multiline_with_the_files_unit() {
        let out = ok(set_(
            "{\n    \"a\": 1\n}\n",
            "/o",
            serde_json::json!({"k": [1, {"z": 2}]}),
        ));
        assert_eq!(
            out,
            "{\n    \"a\": 1,\n    \"o\": {\n        \"k\": [\n            1,\n            {\n                \"z\": 2\n            }\n        ]\n    }\n}\n"
        );
    }

    #[test]
    fn crlf_files_get_crlf_insertions_and_bom_is_kept() {
        let doc = "{\r\n  \"a\": 1\r\n}\r\n";
        let out = apply(
            doc,
            true,
            &JsonOp::Set {
                ptr: "/b".into(),
                value: 2.into(),
            },
        )
        .ok()
        .unwrap();
        assert_eq!(out, "{\r\n  \"a\": 1,\r\n  \"b\": 2\r\n}\r\n");
        let bom = "\u{feff}{\n  \"a\": 1\n}\n";
        assert_eq!(ok(set_(bom, "/a", 2.into())), bom.replace('1', "2"));
    }

    #[test]
    fn refusals_name_the_problem() {
        assert_eq!(kind(set_(DOC, "/name", "x".into())), "empty_or_noop");
        assert_eq!(kind(set_(DOC, "name", 1.into())), "json_bad_pointer");
        assert_eq!(
            kind(set_(DOC, "/name/deeper", 1.into())),
            "json_path_blocked"
        );
        assert_eq!(kind(del(DOC, "/nope")), "json_path_missing");
        assert_eq!(kind(del(DOC, "/files/9")), "json_path_missing");
        assert_eq!(kind(set_(DOC, "/files/x", 1.into())), "json_bad_pointer");
        assert_eq!(
            kind(set_("{\"a\":1,\"a\":2}", "/a", 3.into())),
            "json_duplicate_key"
        );
        let e = set_("{\n  \"a\": 1,\n}\n", "/a", 2.into()).err().unwrap();
        assert_eq!(e.kind, "json_parse_error");
        assert!(e.hint.contains("line 3"), "{}", e.hint);
        assert_eq!(
            kind(set_("{\"a\": 01}", "/a", 2.into())),
            "json_parse_error"
        );
        assert_eq!(kind(set_("{} x", "/a", 2.into())), "json_parse_error");
    }

    /// Deterministic fuzz: random documents in mixed styles, random set/delete, and the
    /// engine's own oracle (`json_edit_mismatch`) must never fire; untouched lines must survive.
    #[test]
    fn fuzz_edits_never_corrupt_the_document() {
        let mut seed: u64 = 0x9E3779B97F4A7C15;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        fn gen(depth: usize, next: &mut dyn FnMut() -> u64) -> Value {
            match next() % if depth > 2 { 4 } else { 7 } {
                0 => Value::from((next() % 100) as i64),
                1 => Value::from(format!("s{}", next() % 50)),
                2 => Value::Bool(next() & 1 == 0),
                3 => Value::Null,
                4 | 5 => {
                    let mut m = serde_json::Map::new();
                    for i in 0..(next() % 4) {
                        m.insert(format!("k{i}{}", next() % 3), gen(depth + 1, next));
                    }
                    Value::Object(m)
                }
                _ => Value::Array((0..next() % 4).map(|_| gen(depth + 1, next)).collect()),
            }
        }
        fn paths(v: &Value, here: String, out: &mut Vec<String>) {
            match v {
                Value::Object(m) => {
                    for (k, x) in m {
                        let p = format!("{here}/{}", k.replace('~', "~0").replace('/', "~1"));
                        out.push(p.clone());
                        paths(x, p, out);
                    }
                }
                Value::Array(a) => {
                    out.push(format!("{here}/-"));
                    for (i, x) in a.iter().enumerate() {
                        let p = format!("{here}/{i}");
                        out.push(p.clone());
                        paths(x, p, out);
                    }
                }
                _ => {}
            }
        }
        let mut done = 0;
        for case in 0..600 {
            let mut doc = gen(0, &mut next);
            if !doc.is_object() {
                doc = serde_json::json!({ "root": doc });
            }
            let text = match case % 3 {
                0 => format!("{}\n", serde_json::to_string_pretty(&doc).unwrap()),
                1 => serde_json::to_string(&doc).unwrap(),
                _ => format!(
                    "{}\n",
                    serde_json::to_string_pretty(&doc)
                        .unwrap()
                        .replace("  ", "\t")
                ),
            };
            let mut ps = Vec::new();
            paths(&doc, String::new(), &mut ps);
            ps.push("/fresh".into());
            ps.push("/fresh/deep".into());
            let ptr = ps[(next() as usize) % ps.len()].clone();
            let op = if next() % 3 == 0 {
                JsonOp::Delete { ptr: ptr.clone() }
            } else {
                JsonOp::Set {
                    ptr: ptr.clone(),
                    value: gen(1, &mut next),
                }
            };
            match apply(&text, false, &op) {
                Ok(out) => {
                    done += 1;
                    assert!(
                        serde_json::from_str::<Value>(&out).is_ok(),
                        "{text}\n{ptr}\n{out}"
                    );
                }
                Err(e) => assert!(
                    matches!(
                        e.kind,
                        "empty_or_noop"
                            | "json_path_missing"
                            | "json_path_blocked"
                            | "json_bad_pointer"
                    ),
                    "case {case}: {} {} on {ptr}\n{text}",
                    e.kind,
                    e.hint
                ),
            }
        }
        assert!(done > 300, "only {done} of 600 cases applied");
    }
}
