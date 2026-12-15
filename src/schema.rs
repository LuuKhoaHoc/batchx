//! `batchx schema apply|probe`: the request as JSON Schema, so a model writes it right the first
//! time instead of learning the shape from error messages. Hand-written; the tests below fail
//! when it drifts from the structs serde actually parses.

pub const APPLY: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "batchx apply request (JSON on stdin)",
  "description": "Supply one or more nonempty arrays, or `resume` a failed apply. Ops run per file in edits, each, replace order regardless of JSON key order. A few near-miss shapes are read leniently (a string `verify`, `path` for `file`, op fields on the edit, a top-level `file`+`ops`) and the reply says so.",
  "type": "object",
  "anyOf": [{"required": ["edits"]}, {"required": ["each"]}, {"required": ["replace"]}, {"required": ["resume"]}],
  "additionalProperties": false,
  "properties": {
    "root": { "type": "string", "description": "Directory every path is resolved in (default: the current directory); nothing outside it is touched" },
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
    "verify": { "type": "array", "items": { "type": "string" }, "description": "Shell commands run after the write, stopping at the first failure; {touched} expands to the written paths that still exist" },
    "on_verify_fail": { "enum": ["keep", "revert"], "default": "keep", "description": "revert puts every file back (and deletes created ones) when a verify command fails; keep leaves them for a fix-forward" },
    "verify_output": { "enum": ["always", "on_fail"], "default": "always", "description": "on_fail hides the output of verify commands that passed" },
    "dry_run": { "type": "boolean", "default": false, "description": "Check every op and return a diff; write nothing" },
    "diff": { "type": "boolean", "default": false, "description": "Include the unified diff in the result" },
    "journal": { "type": "boolean", "default": false, "description": "Keep a private, compressed snapshot for batchx undo" },
    "partial": { "type": "boolean", "default": false, "description": "Write the files whose edits check out and list the rest in `skipped` (status partial, exit 4), instead of aborting the whole batch for one bad op" },
    "resume": { "type": "string", "pattern": "^[0-9a-f]{12}$", "description": "The `retry` id of an apply that aborted or was fully reverted. Re-runs that request; combine with `patch` and any top-level field to replace it" },
    "patch": { "type": "array", "description": "With `resume`: changes to the stored request, each {\"set\": pointer, \"value\": v} or {\"delete\": pointer}. `at` in an error is the pointer of the failing op; `/-` appends to an array", "items": { "type": "object", "additionalProperties": false, "properties": { "set": {"type": "string"}, "value": {}, "delete": {"type": "string"} } } },
    "return_hashlines": { "type": "boolean", "default": false, "description": "Also return after_lines: the lines around each changed hunk as `N:hash|text` rows (hunks split by `--`), ready for the next hashline edit. Every success already returns after_tags, the new if_match of each written file" },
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
      "allOf": [
        { "if": {"required":["create"]}, "then": {"not":{"anyOf":[{"required":["if_match"]},{"required":["delete"]},{"required":["rename"]}]},"properties":{"ops":{"maxItems":0}}} },
        { "if": {"required":["delete"]}, "then": {"required":["if_match"],"not":{"required":["rename"]},"properties":{"ops":{"maxItems":0}}} },
        { "if": {"required":["rename"]}, "then": {"required":["if_match"]} }
      ],
      "properties": {
        "file": { "type": "string" },
        "if_match": { "type": "string", "pattern": "^[0-9a-f]{16}$", "minLength": 16, "maxLength": 16, "description": "Whole-file tag from probe. A mismatch aborts the batch (stale_file). Existing files only" },
        "ops": { "type": "array", "items": { "$ref": "#/$defs/op" }, "description": "Applied in order to one in-memory copy; every file is checked before any is written" },
        "delete": { "const": true, "description": "Delete a regular file; requires if_match and cannot be combined with ops" },
        "rename": { "type": "string", "description": "Move to a new path; requires if_match. Optional ops edit the source before moving" },
        "create": { "type": "string", "description": "Full content of a NEW file (must not exist; parent directories are created). Use instead of ops" }
      }
    },
    "op": {
      "type": "object",
      "additionalProperties": false,
      "description": "Literal, range, hashline, bounded regex, or structured pointer edit",
      "properties": {
        "old": { "type": "string", "description": "Literal text, or a Rust regex pattern when regex is true" },
        "regex": { "type": "boolean", "description": "Require exactly count or 1..max_matches nonempty matches. Replacement is literal." },
        "max_matches": { "type": "integer", "minimum": 1, "description": "Accept 1..=max_matches matches instead of an exact count (literal or regex)" },
        "word": { "type": "boolean", "default": false, "description": "Match literal `old` as a whole word (identifier rename): \\b on each word-character end. Replaces every occurrence unless `count` says otherwise" },
        "at_hash": { "type": "string", "description": "Line token `N:hash` from a probe with hashlines: true, without the pipe. Needs the file's if_match. One file's hashline ops may come in any order but must not touch the same lines" },
        "from_hash": { "type": "string", "description": "First line token in a range, inclusive" },
        "to_hash": { "type": "string", "description": "Last line token in a range, inclusive" },
        "insert_before": { "type": "string", "description": "With at_hash: whole lines to add above that line, which stays untouched" },
        "insert_after": { "type": "string", "description": "With at_hash: whole lines to add below that line, which stays untouched" },
        "new": { "type": "string", "description": "Replacement for `old`, or for the from..to range" },
        "before": { "type": "string", "description": "Insert this text immediately before `old` (`old` stays untouched)" },
        "after": { "type": "string", "description": "Insert this text immediately after `old` (`old` stays untouched)" },
        "count": { "anyOf": [{"type": "integer", "minimum": 1}, {"const": "all"}], "default": 1, "description": "How many places `old` must match: a number, or \"all\" for every occurrence (at least one)" },
        "from": { "type": "string", "description": "Start of a block; matches exactly once" },
        "to": { "type": "string", "description": "End of the block (inclusive): a match after `from`. A `to` that occurs once after `from` needs no `lines`, however long the block; if it repeats, `lines` says which" },
        "lines": { "type": "integer", "minimum": 1, "description": "Line count of the from..to block. Only needed when `to` repeats after `from`; the `to` whose span matches is used (a count off by a few is accepted when one end is that close)" },
        "set": { "type": "string", "description": "JSON Pointer (RFC 6901) of a member to set or add; `/-` appends to an array. Missing parents are created" },
        "value": { "anyOf": [{"type":"object"},{"type":"array"},{"type":"string"},{"type":"number"},{"type":"boolean"},{"type":"null"}], "description": "Any JSON value (null included) for `set`" },
        "delete": { "type": "string", "description": "JSON Pointer of a member or array item to remove" }
      },
      "oneOf": [
        { "required": ["old", "new"], "properties": {"regex":{"const":false}} },
        { "required": ["old", "new", "regex"], "properties": {"regex":{"const":true}}, "oneOf":[{"required":["count"]},{"required":["max_matches"]}] },
        { "required": ["at_hash", "new"] },
        { "required": ["at_hash", "insert_before"] },
        { "required": ["at_hash", "insert_after"] },
        { "required": ["from_hash", "to_hash", "new"] },
        { "required": ["old", "before"] },
        { "required": ["old", "after"] },
        { "required": ["from", "to", "new"] },
        { "required": ["set", "value"] },
        { "required": ["delete"] }
      ]
    }
  }
}"##;

pub const DIFF_SAFE: &str = r##"{
  "type": "object", "additionalProperties": false, "required": ["a", "b"],
  "properties": {"a":{"type":"string"},"b":{"type":"string"},"context":{"type":"integer","minimum":0},"max_bytes":{"type":"integer","minimum":0}}
}"##;

pub const UNDO: &str = r##"{
  "type": "object", "additionalProperties": false,
  "properties": {
    "tx_id": { "type": "string", "pattern": "^[A-Za-z0-9]{24}$", "description": "Id returned by apply with journal:true. Omit to undo the newest journaled transaction" },
    "dry_run": { "type": "boolean", "default": false, "description": "Run every check and list the files that would be restored, without writing" }
  }
}"##;

pub const TX_LIST: &str = r##"{
  "type": "object", "additionalProperties": false,
  "properties": { "limit": { "type": "integer", "minimum": 1, "maximum": 32, "default": 10, "description": "Newest transactions first" } }
}"##;

pub const PROBE: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "batchx probe request (JSON on stdin)",
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "root": { "type": "string", "description": "Directory every path is resolved in (default: the current directory)" },
    "max_line_chars": { "type": "integer", "default": 200 },
    "max_total_bytes": { "type": "integer", "default": 16000 },
    "git_status": { "type": "boolean", "default": false },
    "git_diff_stat": { "type": "boolean", "default": false },
    "git_diff": {
      "description": "The working-tree diff, capped, secret files left out. true uses the defaults. Untracked files are only counted",
      "oneOf": [
        { "type": "boolean" },
        { "type": "object", "additionalProperties": false, "properties": {
          "paths": { "type": "array", "items": { "type": "string" }, "description": "Only these paths (relative to root)" },
          "staged": { "type": "boolean", "default": false, "description": "Index against HEAD (git diff --cached)" },
          "context": { "type": "integer", "minimum": 0, "default": 3 },
          "max_lines": { "type": "integer", "minimum": 1, "default": 200 }
        } }
      ]
    },
    "hashlines": { "type": "boolean", "default": false },
    "files": { "type": "array", "items": {
      "type": "object", "additionalProperties": false, "required": ["glob"],
      "properties": {
        "glob": { "oneOf": [{"type":"string"}, {"type":"array","minItems":1,"items":{"type":"string"}}] },
        "path": { "type": "string" }, "hidden": { "type":"boolean" }, "limit": { "type":"integer", "minimum":1 }
      }
    } },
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
          "end": { "type": "integer", "description": "Last line, inclusive (default: 150 lines from start, the whole file for an outline)" },
          "outline": { "type": "boolean", "default": false, "description": "Print only the definition lines (functions, types, classes, Markdown headings, TOML tables) with their line numbers, tagged like a read when hashlines is true. For source files in rs ts tsx js jsx py go md toml rb sh java kt cs swift scala php; then read or edit just the block you need" }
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
