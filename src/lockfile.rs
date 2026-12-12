//! Reading and writing `.terraform.lock.hcl` in the format Terraform itself writes.

use anyhow::{Context, Result, bail};
use hcl::{BlockLabel, Expression};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;

pub const FILE_NAME: &str = ".terraform.lock.hcl";

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub version: String,
    pub constraints: Option<String>,
    pub hashes: Vec<String>,
}

/// Provider entries keyed by provider address.
pub type Lock = BTreeMap<String, Entry>;

/// Reads the lock file in `dir`. Returns `None` when it does not exist.
pub fn read(dir: &Path) -> Result<Option<Lock>> {
    let path = dir.join(FILE_NAME);
    if !path.exists() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&path)?;
    parse(&text)
        .map(Some)
        .with_context(|| format!("parsing {}", path.display()))
}

/// Writes the lock file in `dir` through a temporary file and a rename, so a symlink at its path is
/// replaced rather than followed and a failed write leaves the old file intact.
pub fn write(dir: &Path, lock: &Lock) -> Result<()> {
    let path = dir.join(FILE_NAME);
    let tmp = dir.join(format!("{FILE_NAME}.tfmin-{}", std::process::id()));
    // create_new は既存のファイルやシンボリックリンクを開かないので、一時ファイル経由でも外に書き込まない
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .and_then(|mut f| {
            f.write_all(render(lock).as_bytes())?;
            f.sync_all()
        })
        .and_then(|()| std::fs::rename(&tmp, &path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written.with_context(|| format!("writing {}", path.display()))
}

pub fn parse(text: &str) -> Result<Lock> {
    let body = hcl::parse(text)?;
    let mut lock = Lock::new();
    if body.attributes().next().is_some() {
        bail!("unexpected top-level attribute");
    }
    for block in body.blocks() {
        // 未知のブロックを黙って捨てると書き戻しで消えるので、エラーにする
        let [BlockLabel::String(addr)] = block.labels() else {
            bail!("unexpected block {:?}", block.identifier());
        };
        if block.identifier() != "provider" {
            bail!("unexpected block {:?}", block.identifier());
        }
        crate::tfconfig::check_addr(addr)?;
        let mut entry = Entry {
            version: String::new(),
            constraints: None,
            hashes: Vec::new(),
        };
        for attr in block.body().attributes() {
            match (attr.key(), attr.expr()) {
                ("version", Expression::String(s)) => entry.version = s.clone(),
                ("constraints", Expression::String(s)) => entry.constraints = Some(s.clone()),
                ("hashes", Expression::Array(items)) => {
                    for item in items {
                        let Expression::String(h) = item else {
                            bail!("{addr}: hashes must be strings");
                        };
                        entry.hashes.push(h.clone());
                    }
                }
                (key, _) => bail!("{addr}: unexpected attribute {key:?}"),
            }
        }
        if entry.version.is_empty() {
            bail!("{addr}: missing version");
        }
        lock.insert(addr.clone(), entry);
    }
    Ok(lock)
}

pub fn render(lock: &Lock) -> String {
    let mut out = String::from(
        "# This file is maintained automatically by \"terraform init\".\n\
         # Manual edits may be lost in future updates.\n",
    );
    for (addr, e) in lock {
        writeln!(out, "\nprovider {addr:?} {{").unwrap();
        // terraform fmtと同じく、連続する1行の属性は = の位置をそろえる
        match &e.constraints {
            Some(c) => writeln!(
                out,
                "  version     = {:?}\n  constraints = {c:?}",
                e.version
            ),
            None => writeln!(out, "  version = {:?}", e.version),
        }
        .unwrap();
        if !e.hashes.is_empty() {
            out.push_str("  hashes = [\n");
            for h in &e.hashes {
                writeln!(out, "    {h:?},").unwrap();
            }
            out.push_str("  ]\n");
        }
        out.push_str("}\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A lock file written by `terraform init` (Terraform 1.16) during manual testing.
    const REAL: &str = include_str!("../tests/fixtures/terraform.lock.hcl");

    fn entry(version: &str, constraints: Option<&str>, hashes: &[&str]) -> Entry {
        Entry {
            version: version.into(),
            constraints: constraints.map(Into::into),
            hashes: hashes.iter().map(|h| h.to_string()).collect(),
        }
    }

    #[test]
    fn parses_a_real_terraform_lock_file() {
        let lock = parse(REAL).unwrap();
        assert_eq!(
            lock.keys().collect::<Vec<_>>(),
            [
                "registry.terraform.io/hashicorp/local",
                "registry.terraform.io/hashicorp/null",
                "registry.terraform.io/hashicorp/random",
            ]
        );
        let random = &lock["registry.terraform.io/hashicorp/random"];
        assert_eq!(random.version, "3.8.1");
        assert_eq!(random.constraints.as_deref(), Some("~> 3.0, < 3.9.0"));
        assert_eq!(random.hashes.len(), 13);
        assert!(random.hashes[0].starts_with("h1:"));
    }

    #[test]
    fn renders_a_real_terraform_lock_file_byte_for_byte() {
        assert_eq!(render(&parse(REAL).unwrap()), REAL);
    }

    #[test]
    fn renders_each_combination_of_optional_attributes() {
        let cases = [
            (entry("1.0.0", None, &[]), "  version = \"1.0.0\"\n"),
            (
                entry("1.0.0", Some(">= 1.0.0"), &[]),
                "  version     = \"1.0.0\"\n  constraints = \">= 1.0.0\"\n",
            ),
            (
                entry("1.0.0", None, &["h1:a="]),
                "  version = \"1.0.0\"\n  hashes = [\n    \"h1:a=\",\n  ]\n",
            ),
        ];
        for (e, body) in cases {
            let mut lock = Lock::new();
            lock.insert("registry.terraform.io/a/b".into(), e);
            let text = render(&lock);
            let want = format!("\nprovider \"registry.terraform.io/a/b\" {{\n{body}}}\n");
            assert!(text.ends_with(&want), "got:\n{text}");
            assert_eq!(parse(&text).unwrap(), lock, "round trip");
        }
    }

    #[test]
    fn renders_providers_sorted_by_address() {
        let mut lock = Lock::new();
        lock.insert(
            "registry.terraform.io/z/z".into(),
            entry("1.0.0", None, &[]),
        );
        lock.insert(
            "registry.terraform.io/a/a".into(),
            entry("1.0.0", None, &[]),
        );
        let text = render(&lock);
        assert!(text.find("a/a").unwrap() < text.find("z/z").unwrap());
    }

    #[test]
    fn empty_lock_renders_only_the_header() {
        let text = render(&Lock::new());
        assert!(text.starts_with("# This file is maintained automatically"));
        assert!(parse(&text).unwrap().is_empty());
    }

    #[test]
    fn rejects_content_it_would_otherwise_drop() {
        let cases = [
            ("module \"x\" {}", "unexpected block \"module\""),
            (
                "provider \"registry.terraform.io/x/a\" \"b\" {\n  version = \"1.0.0\"\n}",
                "unexpected block",
            ),
            ("provider {\n  version = \"1.0.0\"\n}", "unexpected block"),
            ("foo = 1", "unexpected top-level attribute"),
            (
                "provider \"registry.terraform.io/x/a\" {\n  version = \"1.0.0\"\n  x = 1\n}",
                "unexpected attribute \"x\"",
            ),
            (
                "provider \"registry.terraform.io/x/a\" {\n  hashes = []\n}",
                "missing version",
            ),
            (
                "provider \"registry.terraform.io/x/a\" {\n  version = \"1.0.0\"\n  hashes = [1]\n}",
                "hashes must be strings",
            ),
            (
                "provider \"registry.terraform.io/x/a\" {\n  version = 1\n}",
                "unexpected attribute \"version\"",
            ),
            ("provider \"registry.terraform.io/x/a\" {", "parse error"),
            (
                "provider \"a\" {\n  version = \"1.0.0\"\n}",
                "invalid provider address",
            ),
        ];
        for (text, want) in cases {
            let err = parse(text).unwrap_err().to_string();
            assert!(
                err.contains(want),
                "{text:?}: expected {want:?}, got {err:?}"
            );
        }
    }

    #[test]
    fn read_returns_none_when_the_file_is_missing() {
        let dir = std::env::temp_dir().join("tfmin-no-lock-file");
        std::fs::create_dir_all(&dir).unwrap();
        let _ = std::fs::remove_file(dir.join(FILE_NAME));
        assert!(read(&dir).unwrap().is_none());
    }
}
