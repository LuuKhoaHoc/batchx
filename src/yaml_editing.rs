use crate::config_edit::{index, restore_newlines};
use crate::json_edit::{self, err, JsonError, JsonOp};
use serde_json::Value;
use yaml_edit::{Document, Mapping, ScalarValue, Sequence, YamlFile, YamlNode, YamlValue};

fn yaml_value(v: &Value) -> Result<YamlValue, JsonError> {
    Ok(match v {
        Value::Null => YamlValue::Scalar(ScalarValue::null()),
        Value::Bool(x) => YamlValue::scalar(*x),
        Value::String(x) => YamlValue::scalar(x.clone()),
        Value::Number(n) => match (n.as_i64(), n.is_f64()) {
            (Some(i), _) => YamlValue::scalar(i),
            (None, true) => YamlValue::scalar(n.as_f64().expect("JSON float")),
            _ => {
                return Err(err(
                    "yaml_bad_value",
                    "integer exceeds the supported signed 64-bit range",
                ))
            }
        },
        Value::Array(a) => YamlValue::Sequence(a.iter().map(yaml_value).collect::<Result<_, _>>()?),
        Value::Object(m) => YamlValue::Mapping(
            m.iter()
                .map(|(k, v)| Ok((k.clone(), yaml_value(v)?)))
                .collect::<Result<_, JsonError>>()?,
        ),
    })
}

fn missing() -> JsonError {
    err("yaml_path_missing", "pointer does not exist")
}
fn blocked() -> JsonError {
    err(
        "yaml_path_blocked",
        "pointer traverses a scalar, alias, or tagged node",
    )
}

fn set_mapping(m: &Mapping, toks: &[String], value: Option<&Value>) -> Result<(), JsonError> {
    let (key, rest) = toks.split_first().expect("nonempty pointer");
    let mut keys = m
        .keys()
        .filter(|k| k.as_scalar().is_some_and(|s| s.as_string() == *key));
    let existing = keys.next();
    if keys.next().is_some() {
        return Err(err(
            "yaml_duplicate_key",
            "pointer matches multiple YAML keys",
        ));
    }
    // Use the original key node, not a re-quoted string, to handle plain/quoted key spelling.
    if rest.is_empty() {
        if let Some(v) = value {
            let v = yaml_value(v)?;
            if let Some(existing) = existing {
                m.set(existing, v);
            } else {
                m.set(key.as_str(), v);
            }
        } else {
            m.remove(existing.ok_or_else(missing)?)
                .ok_or_else(missing)?;
        }
        return Ok(());
    }
    if let Some(existing) = existing {
        let child = m.get(existing).ok_or_else(blocked)?;
        edit_node(child, rest, value)
    } else if let Some(v) = value {
        m.set(key.as_str(), yaml_value(&json_edit::nest(rest, v))?);
        Ok(())
    } else {
        Err(missing())
    }
}

fn set_sequence(seq: &Sequence, toks: &[String], value: Option<&Value>) -> Result<(), JsonError> {
    let (key, rest) = toks.split_first().expect("nonempty pointer");
    if key == "-" && rest.is_empty() {
        seq.push(yaml_value(value.ok_or_else(missing)?)?);
        return Ok(());
    }
    let i = index(key).ok_or_else(missing)?;
    let child = seq.get(i).ok_or_else(missing)?;
    if !rest.is_empty() {
        return edit_node(child, rest, value);
    }
    if let Some(v) = value {
        seq.set(i, yaml_value(v)?);
    } else {
        seq.remove(i).ok_or_else(missing)?;
    }
    Ok(())
}

fn edit_node(node: YamlNode, toks: &[String], value: Option<&Value>) -> Result<(), JsonError> {
    match node {
        YamlNode::Mapping(m) => set_mapping(&m, toks, value),
        YamlNode::Sequence(s) => set_sequence(&s, toks, value),
        _ => Err(blocked()),
    }
}

fn document(file: &YamlFile) -> Result<Document, JsonError> {
    let mut docs = file.documents();
    let doc = docs
        .next()
        .ok_or_else(|| err("yaml_parse_error", "expected one YAML document"))?;
    if docs.next().is_some() {
        return Err(err(
            "yaml_multiple_documents",
            "pointer edits require exactly one YAML document",
        ));
    }
    Ok(doc)
}

fn parse(text: &str) -> Result<YamlFile, JsonError> {
    YamlFile::parse(text)
        .to_result()
        .map_err(|e| err("yaml_parse_error", e.to_string()))
}

pub fn apply(text: &str, crlf: bool, op: &JsonOp) -> Result<String, JsonError> {
    let file = parse(text)?;
    let doc = document(&file)?;
    let toks = json_edit::tokens(op.pointer())?;
    if let Some(mapping) = doc.as_mapping() {
        set_mapping(&mapping, &toks, op.value())?;
    } else if let Some(sequence) = doc.as_sequence() {
        set_sequence(&sequence, &toks, op.value())?;
    } else {
        return Err(blocked());
    }
    let out = restore_newlines(file.to_string(), crlf);
    let after = parse(&out)?;
    let semantic = |d: &Document| {
        YamlValue::from_document(d).map_err(|e| err("yaml_edit_mismatch", e.to_string()))
    };
    if semantic(&doc)? != semantic(&document(&after)?)? {
        return Err(err(
            "yaml_edit_mismatch",
            "the YAML tree did not round-trip",
        ));
    }
    if out == text {
        return Err(err("empty_or_noop", "YAML edit did not change the file"));
    }
    Ok(out)
}
