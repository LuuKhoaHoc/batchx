//! `batchx schema apply|probe`: the request as JSON Schema, so a model writes it right the first
//! time instead of learning the shape from error messages. Hand-written; the tests below fail
//! when it drifts from the structs serde actually parses.

pub const APPLY: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "batchx apply request (JSON on stdin)",
  "type": "object",
  "required": ["root"],
  "oneOf": [{"required": ["edits"]}, {"required": ["each"]}, {"required": ["replace"]}],
  "additionalProperties": false,
  "properties": {
    "root": { "type": "string", "description": "Directory every path is resolved in; nothing outside it is touched" },
    "replace": {
      "type": "array", "minItems": 1,
      "description": "Ordered [directory, [[filename, old, new], ...]] groups. Use . for root. Each literal must match once; duplicate targets are rejected.",
      "items": {
        "type": "array", "minItems": 2, "maxItems": 2,
        "prefixItems": [
          {"type":"string", "minLength":1},
          {"type":"array", "minItems":1, "items": {
            "type":"array", "minItems":3, "maxItems":3,
            "prefixItems":[{"type":"string", "minLength":1}, {"type":"string", "minLength":1}, {"type":"string"}]
          }}
        ]
      }
    },
    "each": { "type": "array", "minItems": 1, "items": { "$ref": "#/$defs/shared" } },
    "edits": { "type": "array", "minItems": 1, "items": { "$ref": "#/$defs/edit" } },
    "verify": { "type": "array", "items": { "type": "string" }, "description": "Shell commands run after the write, stopping at the first failure; {touched} expands to the changed paths" },
    "on_verify_fail": { "enum": ["keep", "revert"], "default": "keep", "description": "revert puts every file back (and deletes created ones) when a verify command fails; keep leaves them for a fix-forward" },
    "verify_output": { "enum": ["always", "on_fail"], "default": "always", "description": "on_fail hides the output of verify commands that passed" },
    "dry_run": { "type": "boolean", "default": false, "description": "Check every op and return a diff; write nothing" },
    "diff": { "type": "boolean", "default": false, "description": "Include the unified diff in the result" },
    "durable": { "type": "boolean", "default": false, "description": "fsync every file before reporting success (slower)" }
  },
  "$defs": {
    "shared": {
      "type": "object", "additionalProperties": false, "required": ["at"],
      "description": "Apply one action to explicit [file, old] pairs in order. Each old must match once. Duplicate targets are rejected.",
      "properties": {
        "below": {"type":"string", "minLength":1, "pattern":"^[^\\r\\n]+$", "description":"Insert one line with the complete anchor line's indentation."},
        "at": { "type": "array", "minItems": 1, "items": { "type": "array", "items": {"type": "string", "minLength": 1}, "minItems": 2, "maxItems": 2 } },
        "before": {"type": "string", "minLength": 1}, "after": {"type": "string", "minLength": 1}, "new": {"type": "string"}
      },
      "oneOf": [{"required": ["before"]}, {"required": ["after"]}, {"required": ["new"]}, {"required": ["below"]}]
    },
    "edit": {
      "type": "object",
      "required": ["file"],
      "additionalProperties": false,
      "properties": {
        "file": { "type": "string" },
        "ops": { "type": "array", "items": { "$ref": "#/$defs/op" }, "description": "Applied in order to one in-memory copy of the file; all files are checked before any is written" },
        "create": { "type": "string", "description": "Full content of a NEW file (it must not exist; parent directories are created). Use instead of ops" }
      }
    },
    "op": {
      "type": "object",
      "additionalProperties": false,
      "description": "One of: replace (old+new), insert (old+before|after), range (from+to+new, plus lines when `to` is not unique), JSON edit (set+value | delete)",
      "properties": {
        "old": { "type": "string", "description": "Exact text to find; must match exactly `count` times" },
        "new": { "type": "string", "description": "Replacement for `old`, or for the from..to range" },
        "before": { "type": "string", "description": "Insert this text immediately before `old` (`old` stays untouched)" },
        "after": { "type": "string", "description": "Insert this text immediately after `old` (`old` stays untouched)" },
        "count": { "type": "integer", "minimum": 1, "default": 1, "description": "How many places `old` must match" },
        "from": { "type": "string", "description": "Start of a block; matches exactly once" },
        "to": { "type": "string", "description": "End of the block (inclusive): a match after `from`. If it occurs more than once, `lines` says which" },
        "lines": { "type": "integer", "minimum": 1, "description": "How many lines from..to spans. Optional when `to` occurs once after `from` and the block is at most 40 lines; otherwise required. With it, the `to` whose span equals it is the one used, and it is refused when none does" },
        "set": { "type": "string", "description": "JSON Pointer (RFC 6901, `~1` = `/`, `~0` = `~`) of a member to set or add; `/-` appends to an array. Missing parents are created" },
        "value": { "description": "Any JSON value (null included) for `set`" },
        "delete": { "type": "string", "description": "JSON Pointer of a member or array item to remove" }
      },
      "oneOf": [
        { "required": ["old", "new"] },
        { "required": ["old", "before"] },
        { "required": ["old", "after"] },
        { "required": ["from", "to", "new"] },
        { "required": ["set", "value"] },
        { "required": ["delete"] }
      ]
    }
  }
}"##;

pub const PROBE: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "batchx probe request (JSON on stdin)",
  "type": "object",
  "required": ["root"],
  "additionalProperties": false,
  "properties": {
    "root": { "type": "string" },
    "max_line_chars": { "type": "integer", "default": 200 },
    "max_total_bytes": { "type": "integer", "default": 16000 },
    "git_status": { "type": "boolean", "default": false },
    "git_diff_stat": { "type": "boolean", "default": false },
    "ls": { "type": "array", "items": { "type": "string" }, "description": "Directories to list" },
    "reads": {
      "type": "array",
      "items": {
        "type": "object",
        "required": ["file"],
        "additionalProperties": false,
        "properties": {
          "file": { "type": "string" },
          "start": { "type": "integer", "description": "First line, 1-based" },
          "end": { "type": "integer", "description": "Last line, inclusive (default: 150 lines from start)" }
        }
      }
    },
    "searches": {
      "type": "array",
      "items": {
        "type": "object",
        "required": ["pattern"],
        "additionalProperties": false,
        "properties": {
          "pattern": { "type": "string" },
          "literal": { "type": "boolean", "default": true, "description": "false makes `pattern` a regex" },
          "ignore_case": { "type": "boolean", "default": false },
          "path": { "type": "string", "description": "Directory or file to search (default: root)" },
          "glob": { "oneOf": [{ "type": "string" }, { "type": "array", "items": { "type": "string" } }] },
          "hidden": { "type": "boolean", "default": false },
          "context": { "type": "integer", "default": 0, "description": "Lines of context around each match" },
          "limit": { "type": "integer", "default": 30, "description": "Max matches" },
          "files_only": { "type": "boolean", "default": false }
        }
      }
    }
  }
}"##;
