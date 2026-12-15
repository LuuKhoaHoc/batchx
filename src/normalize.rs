//! Lenient reading of an `apply` request. Agents keep sending the same few near-miss shapes
//! (a bare string for `verify`, `path` for `file`, op fields on the edit itself, a one-file request
//! without the `edits` wrapper, a count as a string). Each of them has one obvious meaning, so the
//! request is rewritten to the canonical shape before serde sees it and the reply carries a short
//! note, instead of a failed call that costs a rewrite of the whole payload.
//!
//! Anything ambiguous is left alone and still fails with the strict parser's message.

use serde_json::{json, Map, Value};

/// Fields that belong to an op, not to an edit.
const OP_FIELDS: &[&str] = &[
    "old",
    "new",
    "before",
    "after",
    "count",
    "from",
    "to",
    "lines",
    "regex",
    "max_matches",
    "word",
    "set",
    "value",
    "at_hash",
    "from_hash",
    "to_hash",
    "insert_before",
    "insert_after",
];

const FILE_ALIASES: &[&str] = &["path", "file_path", "filePath", "filename"];
const OP_ALIASES: &[(&str, &str)] = &[
    ("old_string", "old"),
    ("new_string", "new"),
    ("old_text", "old"),
    ("new_text", "new"),
];

fn note(notes: &mut Vec<String>, text: &str) {
    if !notes.iter().any(|n| n == text) {
        notes.push(text.to_owned());
    }
}

/// `delete` is an op field only when it is a JSON Pointer string; `true` deletes the file.
fn is_op_field(key: &str, value: &Value) -> bool {
    OP_FIELDS.contains(&key) || (key == "delete" && value.is_string())
}

fn take_op_fields(map: &mut Map<String, Value>) -> Map<String, Value> {
    let keys: Vec<String> = map
        .iter()
        .filter(|(k, v)| is_op_field(k, v))
        .map(|(k, _)| k.clone())
        .collect();
    keys.into_iter()
        .filter_map(|k| map.remove(&k).map(|v| (k, v)))
        .collect()
}

fn rename_alias(map: &mut Map<String, Value>, aliases: &[&str], canonical: &str) -> bool {
    if map.contains_key(canonical) {
        return false;
    }
    for alias in aliases {
        if let Some(v) = map.remove(*alias) {
            map.insert(canonical.to_owned(), v);
            return true;
        }
    }
    false
}

fn number_like(map: &mut Map<String, Value>, key: &str) -> bool {
    let Some(Value::String(text)) = map.get(key) else {
        return false;
    };
    let text = text.trim();
    if key == "count" && text.eq_ignore_ascii_case("all") {
        map.insert(key.to_owned(), json!("all"));
        return false;
    }
    match text.parse::<u64>() {
        Ok(n) => {
            map.insert(key.to_owned(), json!(n));
            true
        }
        Err(_) => false,
    }
}

fn op(map: &mut Map<String, Value>, notes: &mut Vec<String>) {
    for (alias, canonical) in OP_ALIASES {
        if !map.contains_key(*canonical) {
            if let Some(v) = map.remove(*alias) {
                map.insert((*canonical).to_owned(), v);
                note(notes, "`old_string`/`new_string` read as `old`/`new`");
            }
        }
    }
    let mut fixed = false;
    for key in ["count", "lines", "max_matches"] {
        fixed |= number_like(map, key);
    }
    if fixed {
        note(notes, "numeric strings in `count`/`lines` read as numbers");
    }
}

fn edit(value: &mut Value, notes: &mut Vec<String>) {
    let Some(map) = value.as_object_mut() else {
        return;
    };
    if rename_alias(map, FILE_ALIASES, "file") {
        note(notes, "`path` read as `file`");
    }
    // Op fields written on the edit itself: `{file, old, new}` is one op.
    let loose = take_op_fields(map);
    if !loose.is_empty() {
        let ops = map.entry("ops").or_insert_with(|| json!([]));
        if let Some(list) = ops.as_array_mut() {
            list.push(Value::Object(loose));
            note(notes, "op fields on the edit moved into `ops`");
        } else {
            // `ops` is not a list we can extend; put the fields back untouched.
            map.extend(loose);
        }
    }
    if let Some(Value::Object(_)) = map.get("ops") {
        let one = map.remove("ops").expect("checked");
        map.insert("ops".into(), Value::Array(vec![one]));
        note(notes, "a single `ops` object read as a one-item list");
    }
    if let Some(Value::Array(ops)) = map.get_mut("ops") {
        for o in ops {
            if let Some(m) = o.as_object_mut() {
                op(m, notes);
            }
        }
    }
}

/// Rewrite `req` to the canonical shape and list what was changed.
pub fn apply_request(req: &mut Value, notes: &mut Vec<String>) {
    let Some(top) = req.as_object_mut() else {
        return;
    };
    if let Some(Value::String(cmd)) = top.get("verify") {
        let list = json!([cmd]);
        top.insert("verify".into(), list);
        note(notes, "`verify` string read as a one-command list");
    }
    // One file without the `edits` wrapper: `{file, ops}` or `{file, old, new}`.
    if !top.contains_key("edits") {
        let mut probe = Map::new();
        for alias in FILE_ALIASES.iter().chain(["file"].iter()) {
            if let Some(v) = top.get(*alias) {
                probe.insert((*alias).to_owned(), v.clone());
            }
        }
        if !probe.is_empty() {
            let mut one = Map::new();
            for alias in FILE_ALIASES.iter().chain(["file"].iter()) {
                if let Some(v) = top.remove(*alias) {
                    one.insert((*alias).to_owned(), v);
                }
            }
            for key in ["ops", "create", "if_match", "rename"] {
                if let Some(v) = top.remove(key) {
                    one.insert(key.to_owned(), v);
                }
            }
            one.extend(take_op_fields(top));
            if let Some(Value::Bool(true)) = top.get("delete") {
                one.insert("delete".into(), top.remove("delete").expect("checked"));
            }
            top.insert("edits".into(), Value::Array(vec![Value::Object(one)]));
            note(notes, "a top-level `file` read as `edits: [{file, ...}]`");
        }
    }
    if let Some(Value::Object(_)) = top.get("edits") {
        let one = top.remove("edits").expect("checked");
        top.insert("edits".into(), Value::Array(vec![one]));
        note(notes, "a single `edits` object read as a one-item list");
    }
    if let Some(Value::Array(edits)) = top.get_mut("edits") {
        for e in edits {
            edit(e, notes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(mut v: Value) -> (Value, Vec<String>) {
        let mut notes = Vec::new();
        apply_request(&mut v, &mut notes);
        (v, notes)
    }

    #[test]
    fn canonical_requests_are_untouched() {
        let req = json!({"edits":[{"file":"a","ops":[{"old":"x","new":"y","count":2}]}],"verify":["true"]});
        let (out, notes) = run(req.clone());
        assert_eq!(out, req);
        assert!(notes.is_empty());
    }

    #[test]
    fn verify_string_becomes_a_list() {
        let (out, notes) = run(json!({"edits":[],"verify":"pnpm test"}));
        assert_eq!(out["verify"], json!(["pnpm test"]));
        assert_eq!(notes.len(), 1);
    }

    #[test]
    fn path_and_loose_op_fields_are_folded_into_one_op() {
        let (out, _) = run(json!({"edits":[{"path":"a.ts","old":"x","new":"y","count":"3"}]}));
        assert_eq!(
            out["edits"][0],
            json!({"file":"a.ts","ops":[{"old":"x","new":"y","count":3}]})
        );
    }

    #[test]
    fn a_one_file_request_gets_its_edits_wrapper() {
        let (out, _) = run(json!({"file":"a.ts","ops":[{"old":"x","new":"y"}],"verify":"true"}));
        assert_eq!(
            out,
            json!({"verify":["true"],"edits":[{"file":"a.ts","ops":[{"old":"x","new":"y"}]}]})
        );
    }

    #[test]
    fn delete_true_stays_a_file_action_and_a_pointer_is_an_op() {
        let (out, _) =
            run(json!({"edits":[{"file":"a","delete":true,"if_match":"0123456789abcdef"}]}));
        assert_eq!(out["edits"][0]["delete"], json!(true));
        let (out, _) = run(json!({"edits":[{"file":"a.json","delete":"/x"}]}));
        assert_eq!(out["edits"][0]["ops"], json!([{"delete":"/x"}]));
    }

    #[test]
    fn count_all_survives_and_native_edit_names_are_read() {
        let (out, _) = run(
            json!({"edits":[{"file":"a","ops":[{"old_string":"x","new_string":"y","count":"ALL"}]}]}),
        );
        assert_eq!(
            out["edits"][0]["ops"][0],
            json!({"old":"x","new":"y","count":"all"})
        );
    }
}
