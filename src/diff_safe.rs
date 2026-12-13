//! `batchx diff-safe A B`: unified diff of two (config) files without leaking secret values.

use crate::guard::cap_bytes;
use anyhow::Result;
use regex::Regex;
use similar::TextDiff;
use std::fs;
use std::path::Path;
use std::process::ExitCode;
use std::sync::OnceLock;

fn key_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)(secret|token|api[_-]?key|apikey|password|passwd|pwd|authorization|bearer|private[_-]?key|client[_-]?secret|cookie|session[_-]?id|access[_-]?key|credential)",
        )
        .unwrap()
    })
}

fn value_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(glpat-[\w-]+|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_\w+|sk-[A-Za-z0-9_-]{16,}|xox[abprs]-[\w-]+|AKIA[0-9A-Z]{16}|AIza[\w-]{30,}|eyJ[\w-]{10,}\.[\w-]{10,}\.[\w-]+|-----BEGIN [A-Z ]*PRIVATE KEY-----|[A-Za-z0-9_\-+/]{40,}={0,2})",
        )
        .unwrap()
    })
}

pub fn redact_line(line: &str) -> String {
    if key_re().is_match(line) {
        if let Some(idx) = line.find(['=', ':']) {
            let left = &line[..=idx];
            if left.chars().count() <= 80 && !value_re().is_match(left) {
                return format!("{left} [REDACTED]");
            }
        }
        let indent: String = line.chars().take_while(|c| c.is_whitespace()).collect();
        return format!("{indent}[REDACTED]");
    }
    value_re().replace_all(line, "[REDACTED]").into_owned()
}

fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        out.push_str(&redact_line(line));
        out.push('\n');
    }
    out
}

pub fn run(a: &Path, b: &Path, context: usize, max_bytes: usize) -> Result<ExitCode> {
    print!("{}", collect(a, b, context, max_bytes)?);
    Ok(ExitCode::SUCCESS)
}

pub fn collect(a: &Path, b: &Path, context: usize, max_bytes: usize) -> Result<String> {
    let missing: Vec<String> = [a, b]
        .iter()
        .filter(|p| !p.is_file())
        .map(|p| p.display().to_string())
        .collect();
    if !missing.is_empty() {
        anyhow::bail!(
            "diff-safe: missing file(s): {} (nothing printed)",
            missing.join(", ")
        );
    }
    let raw_a = String::from_utf8_lossy(&fs::read(a)?).into_owned();
    let raw_b = String::from_utf8_lossy(&fs::read(b)?).into_owned();
    if raw_a == raw_b {
        return Ok("identical\n".into());
    }
    let (ra, rb) = (redact(&raw_a), redact(&raw_b));
    if ra == rb {
        return Ok("files differ only inside redacted lines\n".into());
    }
    let diff = TextDiff::from_lines(&ra, &rb);
    let text = diff
        .unified_diff()
        .context_radius(context)
        .header(&a.display().to_string(), &b.display().to_string())
        .to_string();
    let (mut out, cut) = cap_bytes(&text, max_bytes);
    if cut {
        out.push_str("\n[diff truncated]\n");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::redact_line;

    #[test]
    fn redacts_keys_and_token_shapes() {
        assert_eq!(redact_line(r#"api_key = "abc""#), "api_key = [REDACTED]");
        assert_eq!(
            redact_line("  Authorization: Bearer x"),
            "  Authorization: [REDACTED]"
        );
        assert_eq!(
            redact_line("url = https://h/?x=glpat-abcdefghij"),
            "url = https://h/?x=[REDACTED]"
        );
        assert_eq!(redact_line(r#"model = "gpt""#), r#"model = "gpt""#);
    }
}
