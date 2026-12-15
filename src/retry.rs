//! Retry without resending the payload. A failed `apply` (aborted before any write, or verified and
//! fully reverted) leaves the exact request behind under a short id. The next call names that id
//! and sends only what changed:
//!
//! ```json
//! {"resume": "3fa9c01b7d2e",
//!  "patch": [{"set": "/edits/0/ops/2/count", "value": 5}, {"set": "/verify", "value": ["tsc --noEmit"]}]}
//! ```
//!
//! Any other top-level field in the new request replaces the stored one. Errors name the op that
//! failed as `at: "/edits/0/ops/2"`, which is the pointer a patch needs.

use crate::journal;
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;

const KEEP: usize = 8;
const MAX_BYTES: usize = 2 * 1024 * 1024;
const ID_LEN: usize = 12;

fn dir() -> Result<PathBuf> {
    let dir = journal::state_root()?.join("retry");
    fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(dir)
}

fn valid_id(id: &str) -> bool {
    id.len() == ID_LEN
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Keep `request` for a later `resume`. `None` when it is too large or the state directory is not
/// writable: a missing retry id only costs the agent a full resend, never a failure.
pub fn save(request: &Value) -> Option<String> {
    let bytes = serde_json::to_vec(request).ok()?;
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let id = crate::snapshot::full_tag(&bytes)[..ID_LEN].to_owned();
    let dir = dir().ok()?;
    let path = dir.join(format!("{id}.json"));
    let tmp = tempfile::NamedTempFile::new_in(&dir).ok()?;
    fs::write(tmp.path(), &bytes).ok()?;
    tmp.persist(&path).ok()?;
    prune(&dir);
    Some(id)
}

fn prune(dir: &std::path::Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<_> = entries
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort();
    let extra = files.len().saturating_sub(KEEP);
    for (_, path) in files.into_iter().take(extra) {
        let _ = fs::remove_file(path);
    }
}

/// Replace `req` by the stored request named in `resume`, with `patch` applied and every other
/// top-level field of `req` laid over it. `false` when `req` does not resume anything.
pub fn resume(req: &mut Value) -> Result<bool> {
    let Some(map) = req.as_object_mut() else {
        return Ok(false);
    };
    let Some(id) = map.remove("resume") else {
        ensure!(
            !map.contains_key("patch"),
            "`patch` needs `resume`: the id of the failed apply to change"
        );
        return Ok(false);
    };
    let id = id.as_str().context("`resume` is the retry id string")?;
    ensure!(valid_id(id), "`resume` is the 12-character retry id");
    let patch = map.remove("patch");
    let path = dir()?.join(format!("{id}.json"));
    let stored = fs::read(&path).with_context(|| {
        format!("retry id {id} is unknown or expired (only the last {KEEP} failed applies are kept): resend the full request")
    })?;
    let mut base: Value = serde_json::from_slice(&stored).context("stored retry is unreadable")?;
    if let Some(patch) = patch {
        let Value::Array(items) = patch else {
            bail!(
                "`patch` is a list of {{\"set\": pointer, \"value\": v}} or {{\"delete\": pointer}}"
            );
        };
        for item in &items {
            patch_one(&mut base, item)?;
        }
    }
    let base_map = base
        .as_object_mut()
        .context("stored retry is not an object")?;
    for (k, v) in std::mem::take(map) {
        base_map.insert(k, v);
    }
    *req = base;
    Ok(true)
}

fn tokens(ptr: &str) -> Result<Vec<String>> {
    ensure!(
        ptr.starts_with('/'),
        "patch pointer `{ptr}` must start with `/` (for example /edits/0/ops/1/count)"
    );
    Ok(ptr[1..]
        .split('/')
        .map(|t| t.replace("~1", "/").replace("~0", "~"))
        .collect())
}

fn patch_one(doc: &mut Value, item: &Value) -> Result<()> {
    let set = item.get("set").and_then(Value::as_str);
    let delete = item.get("delete").and_then(Value::as_str);
    let (ptr, value) = match (set, delete) {
        (Some(ptr), None) => (
            ptr,
            Some(
                item.get("value")
                    .cloned()
                    .context("a patch `set` needs `value`")?,
            ),
        ),
        (None, Some(ptr)) => (ptr, None),
        _ => bail!("a patch item is {{\"set\": pointer, \"value\": v}} or {{\"delete\": pointer}}"),
    };
    let toks = tokens(ptr)?;
    let (last, parents) = toks.split_last().context("empty patch pointer")?;
    let mut cur = doc;
    for t in parents {
        cur = match cur {
            Value::Object(m) => m.get_mut(t),
            Value::Array(a) => t.parse::<usize>().ok().and_then(|i| a.get_mut(i)),
            _ => None,
        }
        .with_context(|| {
            format!("patch pointer `{ptr}`: `{t}` does not exist in the stored request")
        })?;
    }
    let index = |a: &Vec<Value>| -> Result<usize> {
        let i: usize = last
            .parse()
            .with_context(|| format!("`{last}` is not an index in `{ptr}`"))?;
        ensure!(
            i < a.len(),
            "patch pointer `{ptr}`: index {i} is past the end ({} items)",
            a.len()
        );
        Ok(i)
    };
    match (cur, value) {
        (Value::Object(m), Some(v)) => {
            m.insert(last.clone(), v);
        }
        (Value::Object(m), None) => {
            m.remove(last)
                .with_context(|| format!("patch delete `{ptr}`: no such member"))?;
        }
        (Value::Array(a), Some(v)) if last == "-" => a.push(v),
        (Value::Array(a), Some(v)) => {
            let i = index(a)?;
            a[i] = v;
        }
        (Value::Array(a), None) => {
            let i = index(a)?;
            a.remove(i);
        }
        _ => bail!("patch pointer `{ptr}` does not reach an object or array"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn set_replaces_appends_and_deletes() {
        let mut doc =
            json!({"edits":[{"file":"a","ops":[{"old":"x","new":"y","count":1}]}],"verify":["a"]});
        patch_one(&mut doc, &json!({"set":"/edits/0/ops/0/count","value":4})).unwrap();
        patch_one(
            &mut doc,
            &json!({"set":"/edits/0/ops/-","value":{"old":"p","new":"q"}}),
        )
        .unwrap();
        patch_one(&mut doc, &json!({"delete":"/verify/0"})).unwrap();
        assert_eq!(doc["edits"][0]["ops"][0]["count"], 4);
        assert_eq!(doc["edits"][0]["ops"][1]["old"], "p");
        assert_eq!(doc["verify"], json!([]));
    }

    #[test]
    fn a_pointer_that_misses_says_where() {
        let mut doc = json!({"edits":[]});
        let e = patch_one(&mut doc, &json!({"set":"/edits/3/ops/0/count","value":1})).unwrap_err();
        assert!(e.to_string().contains("`3` does not exist"), "{e:#}");
    }

    #[test]
    fn ids_are_twelve_lowercase_hex_digits() {
        assert!(valid_id("0123456789ab"));
        assert!(!valid_id("../../etc/pas"));
        assert!(!valid_id("0123456789AB"));
    }
}
