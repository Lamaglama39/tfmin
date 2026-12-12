//! Collects `required_providers` and `required_version` from the root module and installed child modules.

use anyhow::{Context, Result, bail};
use hcl::{Expression, ObjectKey};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Version constraints declared by the configuration.
#[derive(Debug, Default)]
pub struct Requirements {
    /// Constraint strings per provider address.
    pub providers: BTreeMap<String, Vec<String>>,
    /// `required_version` constraint strings for Terraform itself.
    pub terraform: Vec<String>,
}

/// Turns `hashicorp/aws` into `registry.terraform.io/hashicorp/aws`.
pub fn normalize(source: &str) -> String {
    let s = source.trim().to_lowercase();
    if s.split('/').count() == 2 {
        format!("registry.terraform.io/{s}")
    } else {
        s
    }
}

/// Rejects anything but `hostname/namespace/type` made of lowercase letters, digits and dashes
/// (plus `.` and `:` in the hostname). Addresses come from files in the repository and end up in
/// registry URLs, the lock file and terminal output.
pub fn check_addr(addr: &str) -> Result<()> {
    let part = |p: &str, extra: &[char]| {
        !p.is_empty()
            && p.chars().all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || extra.contains(&c)
            })
    };
    let ok = match addr.split('/').collect::<Vec<_>>()[..] {
        [host, namespace, kind] => {
            part(host, &['.', ':']) && part(namespace, &[]) && part(kind, &[])
        }
        _ => false,
    };
    if !ok {
        bail!("invalid provider address {addr:?}");
    }
    Ok(())
}

pub fn collect(root: &Path) -> Result<Requirements> {
    let mut reqs = Requirements::default();
    for dir in module_dirs(root)? {
        // shortcut: *.tf.json は読まない。必要になったら serde_json で同じ構造を読む
        for entry in
            std::fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))?
        {
            let path = entry?.path();
            // Terraform と同じく、. で始まるファイルは読まない
            let hidden = path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with('.'));
            if !hidden && path.extension().is_some_and(|e| e == "tf") && path.is_file() {
                let text = std::fs::read_to_string(&path)?;
                collect_from_str(&text, &mut reqs)
                    .with_context(|| format!("parsing {}", path.display()))?;
            }
        }
    }
    Ok(reqs)
}

/// The root plus every directory listed in `.terraform/modules/modules.json` (written by `terraform init`).
fn module_dirs(root: &Path) -> Result<Vec<PathBuf>> {
    #[derive(Deserialize)]
    struct Manifest {
        #[serde(rename = "Modules")]
        modules: Vec<Module>,
    }
    #[derive(Deserialize)]
    struct Module {
        #[serde(rename = "Dir")]
        dir: String,
    }
    let mut dirs = vec![root.to_path_buf()];
    let manifest = root.join(".terraform/modules/modules.json");
    if manifest.exists() {
        let m: Manifest = serde_json::from_str(&std::fs::read_to_string(&manifest)?)
            .with_context(|| format!("parsing {}", manifest.display()))?;
        for module in m.modules {
            if module.dir != "." {
                dirs.push(root.join(module.dir));
            }
        }
    }
    Ok(dirs)
}

pub fn collect_from_str(text: &str, reqs: &mut Requirements) -> Result<()> {
    let body = match hcl::parse(text) {
        Ok(b) => b,
        // パーサーが対応していない構文でも、required_* がないファイルなら影響しないので読み飛ばす
        Err(_) if !text.contains("required_providers") && !text.contains("required_version") => {
            return Ok(());
        }
        Err(e) => return Err(e.into()),
    };
    let terraform_blocks = || body.blocks().filter(|b| b.identifier() == "terraform");
    for attr in terraform_blocks().flat_map(|b| b.body().attributes()) {
        if attr.key() == "required_version" {
            let Expression::String(v) = attr.expr() else {
                bail!("required_version: expected a string");
            };
            reqs.terraform.push(v.clone());
        }
    }
    let blocks = terraform_blocks()
        .flat_map(|b| b.body().blocks())
        .filter(|b| b.identifier() == "required_providers");
    for block in blocks {
        for attr in block.body().attributes() {
            let name = attr.key();
            let (source, version) = match attr.expr() {
                // 古い書き方: aws = "~> 5.0"
                Expression::String(v) => (None, Some(v.clone())),
                Expression::Object(obj) => {
                    let get = |key: &str| {
                        obj.iter().find_map(|(k, v)| {
                            let k = match k {
                                ObjectKey::Identifier(i) => i.as_str(),
                                ObjectKey::Expression(Expression::String(s)) => s,
                                _ => return None,
                            };
                            match v {
                                Expression::String(s) if k == key => Some(s.clone()),
                                _ => None,
                            }
                        })
                    };
                    (get("source"), get("version"))
                }
                _ => bail!("required_providers.{name}: expected an object"),
            };
            let addr = normalize(&source.unwrap_or_else(|| format!("hashicorp/{name}")));
            check_addr(&addr)?;
            let list = reqs.providers.entry(addr).or_default();
            list.extend(version);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reqs(text: &str) -> Requirements {
        let mut reqs = Requirements::default();
        collect_from_str(text, &mut reqs).unwrap();
        reqs
    }

    #[test]
    fn normalizes_source_addresses() {
        let cases = [
            ("hashicorp/aws", "registry.terraform.io/hashicorp/aws"),
            ("HashiCorp/AWS", "registry.terraform.io/hashicorp/aws"),
            (" hashicorp/aws ", "registry.terraform.io/hashicorp/aws"),
            (
                "registry.terraform.io/hashicorp/aws",
                "registry.terraform.io/hashicorp/aws",
            ),
            ("example.com/acme/foo", "example.com/acme/foo"),
        ];
        for (input, want) in cases {
            assert_eq!(normalize(input), want, "{input:?}");
        }
    }

    #[test]
    fn accepts_only_plain_provider_addresses() {
        let valid = [
            "registry.terraform.io/hashicorp/aws",
            "registry.terraform.io/integrations/github",
            "app.terraform.io/my-org/foo-bar2",
            "localhost:8443/acme/foo",
        ];
        for addr in valid {
            assert!(check_addr(addr).is_ok(), "{addr}");
        }
        let invalid = [
            "registry.terraform.io/hashicorp/aws?include=provider-versions&x=$(id)",
            "registry.terraform.io/hashicorp/../aws",
            "registry.terraform.io/hashicorp/aws/extra",
            "hashicorp/aws",
            "registry.terraform.io//aws",
            "registry.terraform.io/hashicorp/a ws",
            "registry.terraform.io/hashicorp/aws\n",
            "registry.terraform.io/hashicorp/\u{1b}[2J",
            "registry.terraform.io/HashiCorp/aws",
            "registry.terraform.io/hashicorp/a_ws",
            "registry.terraform.io/hashi.corp/aws",
        ];
        for addr in invalid {
            let err = check_addr(addr).unwrap_err().to_string();
            assert!(err.contains("invalid provider address"), "{addr:?}: {err}");
        }
        // 制御文字はエスケープして表示する
        let err = check_addr("registry.terraform.io/hashicorp/\u{1b}[2J").unwrap_err();
        assert!(!err.to_string().contains('\u{1b}'), "{err}");
    }

    #[test]
    fn reads_source_and_version_from_object_syntax() {
        let r = reqs(
            r#"
terraform {
  required_version = ">= 1.5"
  required_providers {
    aws = {
      source                = "hashicorp/aws"
      version               = "~> 6.0"
      configuration_aliases = [aws.west]
    }
  }
}
"#,
        );
        assert_eq!(r.providers.len(), 1);
        assert_eq!(
            r.providers["registry.terraform.io/hashicorp/aws"],
            ["~> 6.0"]
        );
    }

    #[test]
    fn accepts_quoted_object_keys() {
        let r = reqs(
            r#"terraform {
  required_providers {
    random = { "source" = "hashicorp/random", "version" = "~> 3.0" }
  }
}"#,
        );
        assert_eq!(
            r.providers["registry.terraform.io/hashicorp/random"],
            ["~> 3.0"]
        );
    }

    #[test]
    fn defaults_source_to_hashicorp_namespace() {
        let r = reqs(
            r#"terraform {
  required_providers {
    null   = ">= 3.0"
    random = { version = "~> 3.0" }
  }
}"#,
        );
        assert_eq!(
            r.providers["registry.terraform.io/hashicorp/null"],
            [">= 3.0"]
        );
        assert_eq!(
            r.providers["registry.terraform.io/hashicorp/random"],
            ["~> 3.0"]
        );
    }

    #[test]
    fn provider_without_version_is_unconstrained() {
        let r = reqs(
            r#"terraform {
  required_providers {
    local = { source = "hashicorp/local" }
  }
}"#,
        );
        assert!(r.providers["registry.terraform.io/hashicorp/local"].is_empty());
    }

    #[test]
    fn combines_constraints_across_terraform_blocks_and_aliases() {
        let r = reqs(
            r#"
terraform {
  required_providers {
    aws = { source = "hashicorp/aws", version = "~> 6.0" }
  }
}
terraform {
  required_providers {
    amazon = { source = "HashiCorp/aws", version = ">= 6.10" }
  }
}
"#,
        );
        assert_eq!(
            r.providers["registry.terraform.io/hashicorp/aws"],
            ["~> 6.0", ">= 6.10"]
        );
    }

    #[test]
    fn ignores_required_providers_outside_terraform_blocks() {
        let r = reqs(
            r#"
resource "x" "y" {
  required_providers {
    aws = { source = "hashicorp/aws", version = "= 1.0.0" }
  }
}
"#,
        );
        assert!(r.providers.is_empty());
    }

    #[test]
    fn reads_required_version_from_every_terraform_block() {
        let r = reqs(
            r#"
terraform {
  required_version = ">= 1.5"
}
terraform {
  required_version = "< 1.18"
  required_providers {
    aws = { source = "hashicorp/aws" }
  }
}
locals {
  required_version = "ignored"
}
"#,
        );
        assert_eq!(r.terraform, [">= 1.5", "< 1.18"]);
        assert_eq!(r.providers.len(), 1);
    }

    #[test]
    fn rejects_a_non_string_required_version() {
        let mut r = Requirements::default();
        let text = "terraform {\n  required_version = 1\n}\n";
        let err = collect_from_str(text, &mut r).unwrap_err();
        assert!(err.to_string().contains("required_version"), "{err}");
    }

    #[test]
    fn rejects_invalid_required_providers_entries() {
        let mut r = Requirements::default();
        let text = "terraform {\n  required_providers {\n    aws = var.x\n  }\n}\n";
        let err = collect_from_str(text, &mut r).unwrap_err();
        assert!(err.to_string().contains("expected an object"), "{err}");
    }

    #[test]
    fn skips_unparsable_files_only_when_they_cannot_declare_providers() {
        let mut r = Requirements::default();
        collect_from_str("this is { not hcl", &mut r).unwrap();
        assert!(r.providers.is_empty());
        assert!(collect_from_str("required_providers { not hcl", &mut r).is_err());
        assert!(collect_from_str("required_version = { not hcl", &mut r).is_err());
    }
}
