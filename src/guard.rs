//! Path sandbox, secret-file detection and small text helpers shared by every subcommand.

use std::path::{Component, Path, PathBuf};

/// The workspace a CLI request means when it names none: the directory the command runs in.
pub fn default_root() -> PathBuf {
    PathBuf::from(".")
}

/// The canonical form of a request's `root`, which has to be an existing directory. An empty
/// `root` means the default.
pub fn resolve_root(root: &Path) -> anyhow::Result<PathBuf> {
    use anyhow::Context;
    let root = if root.as_os_str().is_empty() {
        Path::new(".")
    } else {
        root
    };
    let resolved = root
        .canonicalize()
        .with_context(|| format!("root not found: {}", root.display()))?;
    anyhow::ensure!(
        resolved.is_dir(),
        "root is not a directory: {}",
        resolved.display()
    );
    Ok(resolved)
}

/// Files whose content must never reach the agent's context or be rewritten by the engine.
pub fn is_secret_path(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();
    let full = path.to_string_lossy().replace('\\', "/").to_lowercase();
    let env_template = [".example", ".sample", ".template", ".dist"]
        .iter()
        .any(|s| name.ends_with(s));
    name == ".env"
        || (name.starts_with(".env.") && !env_template)
        || [".pem", ".key", ".p12", ".pfx", ".keystore", ".jks"]
            .iter()
            .any(|s| name.ends_with(s))
        || name.contains("credentials")
        || [
            ".claude.json",
            ".netrc",
            ".npmrc",
            ".pypirc",
            "accounts.env",
        ]
        .contains(&name.as_str())
        || ["id_rsa", "id_ed25519", "id_ecdsa", "id_dsa"]
            .iter()
            .any(|s| name.starts_with(s))
        || full.ends_with("/.codex/config.toml")
        || full.contains("/.ssh/")
        || full.contains("/.gnupg/")
        || full.contains("/batchx/undo-private/")
}

pub fn is_git_internal(path: &Path) -> bool {
    path.components().any(|c| match c {
        Component::Normal(n) if cfg!(windows) => n.eq_ignore_ascii_case(".git"),
        Component::Normal(n) => n == ".git",
        _ => false,
    })
}

/// Resolve `file` (relative to `root`, or absolute) to a canonical path inside `root`.
/// `root` must already be canonical.
pub fn resolve_in_root(root: &Path, file: &Path) -> Result<PathBuf, &'static str> {
    let joined = if file.is_absolute() {
        file.to_path_buf()
    } else {
        root.join(file)
    };
    if invalid_windows_component(&joined) {
        return Err("invalid_path");
    }
    let canon = joined.canonicalize().map_err(|_| "file_not_found")?;
    if !canon.starts_with(root) {
        return Err("outside_root");
    }
    Ok(canon)
}

/// Like `resolve_in_root` for a file that does not exist yet: the nearest existing ancestor must
/// be a directory inside `root`, and no `..` may appear, so the new path cannot escape the root.
pub fn resolve_new_in_root(root: &Path, file: &Path) -> Result<PathBuf, &'static str> {
    let joined = if file.is_absolute() {
        file.to_path_buf()
    } else {
        root.join(file)
    };
    if joined
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err("outside_root");
    }
    if invalid_windows_component(&joined) {
        return Err("invalid_path");
    }
    let mut tail = Vec::new();
    let mut anc = joined.as_path();
    while !anc.exists() {
        tail.push(anc.file_name().ok_or("outside_root")?);
        anc = anc.parent().ok_or("outside_root")?;
    }
    let canon = anc.canonicalize().map_err(|_| "file_not_found")?;
    if !canon.starts_with(root) {
        return Err("outside_root");
    }
    // The path itself exists: the caller reports "already exists" with a better message.
    if !tail.is_empty() && !canon.is_dir() {
        return Err("parent_not_a_directory");
    }
    Ok(tail.into_iter().rev().fold(canon, |p, part| p.join(part)))
}

// Exclude alternate data streams and Win32 names normalized on open but not by Path.
fn invalid_windows_component(path: &Path) -> bool {
    cfg!(windows)
        && path.components().any(|c| match c {
            Component::Normal(name) => {
                let name = name.to_string_lossy();
                name.contains(':') || name.ends_with(['.', ' '])
            }
            _ => false,
        })
}

pub fn rel(root: &Path, path: &Path) -> String {
    let r = path
        .strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string();
    #[cfg(windows)]
    let r = r.replace('\\', "/");
    if r.is_empty() {
        ".".into()
    } else {
        r
    }
}

pub fn shell_quote(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_./-+@%:,=".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// A relative path as a shell argument: quoted, and with `./` in front of a name that starts with
/// `-` so the command does not read it as an option.
pub fn path_arg(rel: &str) -> String {
    if rel.starts_with('-') {
        shell_quote(&format!("./{rel}"))
    } else {
        shell_quote(rel)
    }
}

/// First `max` chars of `s`, with an ellipsis when cut.
pub fn head(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max).collect();
        out.push('…');
        out
    }
}

pub fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8192).any(|b| *b == 0)
}

/// Cut `text` to at most `max` bytes on a char boundary.
pub fn cap_bytes(text: &str, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text.to_string(), false);
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_string(), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_paths() {
        for p in [
            "a/.env",
            ".env.local",
            "k/server.pem",
            "x/aws_credentials",
            "/h/u/.codex/config.toml",
            "/h/u/.ssh/config",
            "/h/u/.claude.json",
        ] {
            assert!(is_secret_path(Path::new(p)), "{p}");
        }
        for p in [
            ".env.example",
            "src/env.ts",
            "README.md",
            "config.toml",
            "keys.ts",
        ] {
            assert!(!is_secret_path(Path::new(p)), "{p}");
        }
    }

    #[test]
    fn quoting() {
        assert_eq!(shell_quote("src/a.ts"), "src/a.ts");
        assert_eq!(shell_quote("a b'c"), "'a b'\\''c'");
    }
}
