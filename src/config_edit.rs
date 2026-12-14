use crate::json_edit::{self, err, JsonError, JsonOp};
use serde_json::Value;
use std::path::Path;
use toml_edit::{Array, DocumentMut, InlineTable, Item, Table};

pub fn apply(path: &Path, text: &str, crlf: bool, op: &JsonOp) -> Result<String, JsonError> {
    let name = path
        .file_name()
        .and_then(|f| f.to_str())
        .unwrap_or_default();
    match path.extension().and_then(|f| f.to_str()) {
        Some("toml") => edit_toml(text, crlf, op),
        Some("yaml" | "yml") => crate::yaml_editing::apply(text, crlf, op),
        Some("jsonc") => json_edit::apply_jsonc(text, crlf, op),
        Some("json")
            if ["tsconfig", "jsconfig"]
                .iter()
                .any(|prefix| name.starts_with(&format!("{prefix}."))) =>
        {
            json_edit::apply_jsonc(text, crlf, op)
        }
        // Zed, VS Code and others keep comments and trailing commas in a plain `.json` file: fall
        // back to the JSONC editor only when strict parsing fails and the text is valid JSONC.
        _ => json_edit::apply(text, crlf, op).or_else(|e| {
            if e.kind == "json_parse_error" && json_edit::jsonc_value(text).is_ok() {
                json_edit::apply_jsonc(text, crlf, op)
            } else {
                Err(e)
            }
        }),
    }
}

fn toml_value(v: &Value) -> Result<toml_edit::Value, JsonError> {
    Ok(match v {
        Value::Null => return Err(err("toml_bad_value", "TOML has no null; use delete")),
        Value::Bool(b) => (*b).into(),
        Value::String(s) => s.as_str().into(),
        Value::Number(n) => match (n.as_i64(), n.is_f64()) {
            (Some(i), _) => i.into(),
            (None, true) => n.as_f64().expect("JSON float").into(),
            _ => {
                return Err(err(
                    "toml_bad_value",
                    "integer is outside the TOML signed 64-bit range",
                ))
            }
        },
        Value::Array(items) => {
            let mut array = Array::new();
            for child in items {
                array.push(toml_value(child)?);
            }
            array.into()
        }
        Value::Object(items) => {
            let mut table = InlineTable::new();
            for (key, val) in items {
                table.insert(key, toml_value(val)?);
            }
            table.into()
        }
    })
}

fn missing() -> JsonError {
    err("toml_path_missing", "pointer does not exist")
}
fn blocked() -> JsonError {
    err(
        "toml_path_blocked",
        "pointer traverses a scalar or unsupported table-array operation",
    )
}

pub fn index(token: &str) -> Option<usize> {
    let idx = token.parse::<usize>().ok()?;
    (idx.to_string() == token).then_some(idx)
}

fn edit_item(item: &mut Item, toks: &[String], value: Option<&Value>) -> Result<(), JsonError> {
    let (key, rest) = toks.split_first().expect("nonempty pointer");
    match item {
        Item::Table(table) => {
            if rest.is_empty() {
                if let Some(v) = value {
                    let mut v = toml_value(v)?;
                    match table.get(key) {
                        Some(Item::Value(old)) => *v.decor_mut() = old.decor().clone(),
                        Some(_) => return Err(blocked()),
                        None => {}
                    }
                    table.insert(key, Item::Value(v));
                } else {
                    table.remove(key).ok_or_else(missing)?;
                }
            } else {
                if table.get(key).is_none() && value.is_some() {
                    let mut child = Table::new();
                    child.set_implicit(true);
                    table.insert(key, Item::Table(child));
                }
                edit_item(table.get_mut(key).ok_or_else(missing)?, rest, value)?;
            }
        }
        Item::ArrayOfTables(tables) if !rest.is_empty() => {
            let child = tables
                .get_mut(index(key).ok_or_else(blocked)?)
                .ok_or_else(missing)?;
            let mut node = Item::Table(std::mem::take(child));
            edit_item(&mut node, rest, value)?;
            *child = node.into_table().expect("table remains a table");
        }
        Item::Value(v) => edit_value(v, toks, value)?,
        _ => return Err(blocked()),
    }
    Ok(())
}

fn edit_value(
    node: &mut toml_edit::Value,
    toks: &[String],
    value: Option<&Value>,
) -> Result<(), JsonError> {
    let (key, rest) = toks.split_first().expect("nonempty pointer");
    if let Some(t) = node.as_inline_table_mut() {
        if rest.is_empty() {
            if let Some(value) = value {
                let mut v = toml_value(value)?;
                if let Some(old) = t.get(key) {
                    *v.decor_mut() = old.decor().clone();
                }
                t.insert(key, v);
            } else {
                t.remove(key).ok_or_else(missing)?;
            }
        } else {
            if t.get(key).is_none() && value.is_some() {
                t.insert(key, InlineTable::new().into());
            }
            edit_value(t.get_mut(key).ok_or_else(missing)?, rest, value)?;
        }
    } else if let Some(a) = node.as_array_mut() {
        if key == "-" && rest.is_empty() {
            a.push(toml_value(value.ok_or_else(missing)?)?);
        } else {
            let i = index(key).filter(|i| *i < a.len()).ok_or_else(missing)?;
            let slot = a.get_mut(i).expect("bounds checked");
            if !rest.is_empty() {
                edit_value(slot, rest, value)?;
            } else if let Some(value) = value {
                let mut v = toml_value(value)?;
                *v.decor_mut() = slot.decor().clone();
                *slot = v;
            } else {
                a.remove(i);
            }
        }
    } else {
        return Err(blocked());
    }
    Ok(())
}

fn edit_toml(text: &str, crlf: bool, op: &JsonOp) -> Result<String, JsonError> {
    let parse = |text: &str| {
        text.parse::<DocumentMut>()
            .map_err(|e| err("toml_parse_error", e.to_string()))
    };
    let mut doc = parse(text)?;
    let toks = json_edit::tokens(op.pointer())?;
    edit_item(doc.as_item_mut(), &toks, op.value())?;
    let out = restore_newlines(doc.to_string(), crlf);
    parse(&out)?;
    if out == text {
        return Err(err("empty_or_noop", "TOML edit did not change the file"));
    }
    Ok(out)
}

pub fn restore_newlines(text: String, crlf: bool) -> String {
    if crlf {
        text.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        text
    }
}
