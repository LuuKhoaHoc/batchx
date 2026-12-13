//! `probe` outline: the definition lines of a source file, found with per-language regexes (no
//! parser, so it stays light and never fails on a half-edited file). An agent maps a 1,000-line
//! file in about fifty rows, then reads or edits only the block it needs. Heuristic by design:
//! a miss costs a line-window read, never a wrong edit.

use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;

pub const SUPPORTED: &str =
    "rs ts tsx js jsx mjs cjs mts cts py go md mdx toml rb sh bash zsh java kt kts cs swift scala php";

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("outline pattern compiles")
}

const VIS: &str = r"(?:pub(?:\([^)]*\))?\s+)?";

static RUST: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r#"^(?: {{0,4}}|\t)(?:{VIS}(?:default\s+)?(?:(?:async|const|unsafe)\s+|extern\s+(?:"[^"]*"\s+)?)*(?:fn|struct|enum|trait|impl|type|union)\b|{VIS}mod\s+\w+\s*\{{|macro_rules!\s*\w+)|^{VIS}(?:const|static)\s+(?:mut\s+)?[A-Z][A-Z0-9_]*\s*:"#
    ))
});

static TS_TOP: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"^(?:export\s+)?(?:default\s+)?(?:declare\s+)?(?:abstract\s+)?(?:(?:async\s+)?function\b|class\b|interface\b|(?:const\s+)?enum\b|type\s+[\w$]|(?:namespace|module)\s+[\w$"'])|^(?:export\s+)?(?:const|let|var)\s+[\w$]|^export\s+default\b|^ {0,4}(?:describe|it|test)(?:\.\w+)*\("#,
    )
});
static TS_CLASS: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(?:export\s+)?(?:default\s+)?(?:declare\s+)?(?:abstract\s+)?class\b"));
const TS_MODS: &str =
    r"(?:(?:public|private|protected|static|readonly|abstract|override|async|get|set|declare)\s+)*";
static TS_METHOD: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"^\s*{TS_MODS}\*?\s*([#\w$]+)\s*(?:<[^(]*>)?\s*\("
    ))
});
static TS_ARROW: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"^\s*{TS_MODS}[#\w$]+\s*(?::[^=]+)?=\s*(?:async\s*)?(?:\([^)]*\)|[\w$]+)\s*(?::[^=]+)?=>"
    ))
});
const NOT_MEMBERS: &[&str] = &[
    "if", "for", "while", "switch", "catch", "return", "await", "throw", "new", "super", "do",
    "else", "typeof", "delete", "void", "yield",
];

static PYTHON: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(?: {0,4}|\t)(?:async\s+)?(?:def|class)\s+\w+"));
static GO: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:func|type|var|const)\b"));
static TOML: LazyLock<Regex> = LazyLock::new(|| re(r"^\[{1,2}[^\]\n]+\]{1,2}\s*(?:#.*)?$"));
static RUBY: LazyLock<Regex> = LazyLock::new(|| re(r"^(?: {0,4}|\t)(?:def|class|module)\s+\S"));
static SHELL: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(?:function\s+[\w:.-]+|[\w:.-]+\s*\(\s*\))"));
static DECL: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^(?: {0,4}|\t)(?:(?:public|private|protected|internal|static|final|abstract|sealed|open|data|override|suspend|async|partial|inline|export|default|actual|expect|const|lateinit|operator|infix|tailrec)\s+)*(?:class|interface|enum|record|struct|object|trait|fun|func|def|namespace|protocol|extension|actor|function|case\s+class)\b|^(?: {2,8}|\t{1,2})(?:public|private|protected|internal)\s[^=;]*\(",
    )
});
static HEADING: LazyLock<Regex> = LazyLock::new(|| re(r"^#{1,6}\s+\S"));

#[derive(Clone, Copy)]
enum Lang {
    Rust,
    Ts,
    Python,
    Go,
    Markdown,
    Toml,
    Ruby,
    Shell,
    Decl,
}

fn lang(path: &Path) -> Option<Lang> {
    Some(
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "rs" => Lang::Rust,
            "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "mts" | "cts" => Lang::Ts,
            "py" => Lang::Python,
            "go" => Lang::Go,
            "md" | "mdx" => Lang::Markdown,
            "toml" => Lang::Toml,
            "rb" => Lang::Ruby,
            "sh" | "bash" | "zsh" => Lang::Shell,
            "java" | "kt" | "kts" | "cs" | "swift" | "scala" | "php" => Lang::Decl,
            _ => return None,
        },
    )
}

/// 0-based indexes of the definition lines of `lines`, or `None` when the file type has no rules.
pub fn definitions(path: &Path, lines: &[&str]) -> Option<Vec<usize>> {
    let simple = |re: &Regex| -> Vec<usize> {
        (0..lines.len())
            .filter(|&i| re.is_match(lines[i]))
            .collect()
    };
    Some(match lang(path)? {
        Lang::Rust => simple(&RUST),
        Lang::Python => simple(&PYTHON),
        Lang::Go => simple(&GO),
        Lang::Toml => simple(&TOML),
        Lang::Ruby => simple(&RUBY),
        Lang::Shell => simple(&SHELL),
        Lang::Decl => simple(&DECL),
        Lang::Markdown => markdown(lines),
        Lang::Ts => typescript(lines),
    })
}

fn markdown(lines: &[&str]) -> Vec<usize> {
    let mut fenced = false;
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let t = line.trim_start_matches(' ');
        if line.len() - t.len() <= 3 && (t.starts_with("```") || t.starts_with("~~~")) {
            fenced = !fenced;
        } else if !fenced && HEADING.is_match(line) {
            out.push(i);
        }
    }
    out
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// Top-level declarations, plus the methods of each top-level class: inside a class body, a line
/// at the members' own indentation that opens a call-shaped declaration is a member.
fn typescript(lines: &[&str]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut in_class = false;
    let mut member_indent = None;
    for (i, line) in lines.iter().enumerate() {
        if in_class {
            if line.starts_with('}') {
                in_class = false;
            } else {
                let t = line.trim_start();
                if t.is_empty() || t.starts_with("//") || t.starts_with("/*") || t.starts_with('*')
                {
                    continue;
                }
                let at = *member_indent.get_or_insert(indent(line));
                let method = TS_METHOD
                    .captures(line)
                    .is_some_and(|c| !NOT_MEMBERS.contains(&&c[1]) && !t.trim_end().ends_with(';'));
                if indent(line) == at && (method || TS_ARROW.is_match(line)) {
                    out.push(i);
                }
                continue;
            }
        }
        if TS_TOP.is_match(line) {
            out.push(i);
            if TS_CLASS.is_match(line) && !line.trim_end().ends_with('}') {
                in_class = true;
                member_indent = None;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(file: &str, text: &str) -> Vec<usize> {
        let lines: Vec<&str> = text.lines().collect();
        definitions(Path::new(file), &lines).expect("supported type")
    }

    #[test]
    fn rust_items_modifiers_and_nesting() {
        let text = [
            "//! doc",                          // 0
            "use std::fs;",                     // 1
            "mod probe;",                       // 2  declaration only: skipped
            "pub const EXAMPLE: &str = r#\"",   // 3
            "pub(crate) async fn run() {",      // 4
            "    let x = 1;",                   // 5
            "    const LOCAL: usize = 1;",      // 6  inside a body: skipped
            "}",                                // 7
            "#[derive(Clone)]",                 // 8
            "pub struct Op {",                  // 9
            "unsafe impl<T> Send for Op<T> {}", // 10
            "impl Op {",                        // 11
            "    pub const fn new() -> Self {", // 12
            "    type Out = u8;",               // 13
            "}",                                // 14
            "#[cfg(test)]",                     // 15
            "mod tests {",                      // 16
            "    #[test]",                      // 17
            "    fn adds() {}",                 // 18
            "}",                                // 19
            "macro_rules! ok { () => {} }",     // 20
            "extern \"C\" fn hook() {}",        // 21
            "// fn commented() {}",             // 22
        ]
        .join("\n");
        assert_eq!(
            found("a.rs", &text),
            vec![3, 4, 9, 10, 11, 12, 13, 16, 18, 20, 21]
        );
    }

    #[test]
    fn typescript_top_level_class_members_and_tests() {
        let text = [
            "import { a } from './a';",                  // 0
            "export interface Props {",                  // 1
            "  id: string;",                             // 2
            "}",                                         // 3
            "export type Id = string;",                  // 4
            "export async function load(id: Id) {",      // 5
            "  const x = compute(id);",                  // 6
            "  return x;",                               // 7
            "}",                                         // 8
            "const Panel = memo(() => {",                // 9
            "  return null;",                            // 10
            "});",                                       // 11
            "export default class Store extends Base {", // 12
            "  private cache = new Map();",              // 13
            "  // helper",                               // 14
            "  constructor(private id: Id) {",           // 15
            "    super();",                              // 16
            "    this.init(id);",                        // 17
            "  }",                                       // 18
            "  async get<T>(key: string): Promise<T> {", // 19
            "    if (key) {",                            // 20
            "      return null;",                        // 21
            "    }",                                     // 22
            "  }",                                       // 23
            "  handler = async (e: Event) => {",         // 24
            "  };",                                      // 25
            "}",                                         // 26
            "describe('store', () => {",                 // 27
            "  it('works', () => {",                     // 28
            "    expect(1).toBe(1);",                    // 29
            "  });",                                     // 30
            "});",                                       // 31
            "module.exports = {};",                      // 32
        ]
        .join("\n");
        assert_eq!(
            found("a.tsx", &text),
            vec![1, 4, 5, 9, 12, 15, 19, 24, 27, 28]
        );
    }

    #[test]
    fn python_go_ruby_shell_toml() {
        assert_eq!(
            found(
                "a.py",
                "import os\n\nclass A:\n    def m(self):\n        def inner():\n            pass\n\nasync def f():\n    pass\n"
            ),
            vec![2, 3, 7]
        );
        assert_eq!(
            found(
                "a.go",
                "package a\n\nimport \"os\"\n\nfunc (s *S) Run() {\n\tvar x = 1\n}\n\ntype S struct{}\n\nconst Max = 3\n"
            ),
            vec![4, 8, 10]
        );
        assert_eq!(
            found(
                "a.rb",
                "class A\n  def m\n    x = 1\n  end\nend\nmodule B\nend\n"
            ),
            vec![0, 1, 5]
        );
        assert_eq!(
            found(
                "a.sh",
                "#!/bin/sh\nset -e\nbuild() {\n  echo hi\n}\nfunction clean {\n}\n"
            ),
            vec![2, 5]
        );
        assert_eq!(
            found(
                "Cargo.toml",
                "[package]\nname = \"x\"\n\n[dependencies]\n[[bin]]\n[target.'cfg(unix)'.dependencies]\n"
            ),
            vec![0, 3, 4, 5]
        );
    }

    #[test]
    fn markdown_headings_skip_fenced_code() {
        let text =
            "# Title\ntext\n```sh\n# a comment, not a heading\n```\n## Install\n~~~\n### nope\n~~~\n###### Deep\n#nospace\n";
        assert_eq!(found("README.md", text), vec![0, 5, 9]);
    }

    #[test]
    fn jvm_family_types_functions_and_access_modified_methods() {
        let java = "package a;\npublic class A {\n    private int x = 1;\n    public void run(int n) {\n        foo(n);\n    }\n    public static final int MAX = 3;\n}\ninterface B {}\n";
        assert_eq!(found("A.java", java), vec![1, 3, 8]);
        let kotlin = "package a\n\ndata class P(val x: Int)\n\nsuspend fun run() {\n}\n";
        assert_eq!(found("a.kt", kotlin), vec![2, 4]);
    }

    #[test]
    fn unknown_extension_has_no_rules() {
        assert!(definitions(Path::new("a.bin"), &["x"]).is_none());
        assert!(definitions(Path::new("Makefile"), &["x"]).is_none());
    }
}
