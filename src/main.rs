mod config;
mod constraint;
mod lockfile;
mod registry;
mod tfconfig;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, SecondsFormat, Utc};
use clap::{Parser, Subcommand};
use config::Config;
use constraint::Constraints;
use registry::Release;
use semver::Version;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Keep Terraform and its providers older than a minimum release age.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Terraform root module directory.
    #[arg(long, global = true, default_value = ".")]
    dir: PathBuf,
    /// Config file [default: .tfmin.toml in --dir or its ancestors].
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    /// Minimum age of a release, e.g. 7d (overrides the config file).
    #[arg(long, global = true)]
    min_release_age: Option<String>,
    /// Reject releases published at or after this date, e.g. 2026-12-05 (overrides the config file).
    #[arg(long, global = true)]
    exclude_newer: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Exit with 1 if Terraform (.terraform-version) or a provider in .terraform.lock.hcl
    /// was published after the cutoff, or Terraform is not pinned.
    Check,
    /// Write the newest allowed provider versions to .terraform.lock.hcl.
    Lock {
        /// Re-select every provider, even when the locked version is still allowed.
        #[arg(long)]
        upgrade: bool,
    },
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<ExitCode> {
    let cli = Cli::parse();
    let (mut cfg, files) = Config::load(cli.config.as_deref(), &cli.dir)?;
    if let Some(age) = cli.min_release_age {
        cfg.min_release_age = Some(age);
    }
    if let Some(date) = cli.exclude_newer {
        cfg.exclude_newer = Some(toml::Value::String(date));
    }
    let cutoff = cfg.cutoff(Utc::now())?;
    let excluded: HashSet<String> = cfg
        .exclude
        .iter()
        .flatten()
        .map(|s| tfconfig::normalize(s))
        .collect();
    for file in &files {
        println!("config: {}", file.display());
    }
    println!(
        "cutoff: {} (only releases published before this are allowed)",
        cutoff.to_rfc3339_opts(SecondsFormat::Secs, true)
    );
    match cli.command {
        Command::Check => check(&cli.dir, cutoff, &excluded),
        Command::Lock { upgrade } => lock(&cli.dir, cutoff, &excluded, upgrade),
    }
}

fn check(dir: &Path, cutoff: DateTime<Utc>, excluded: &HashSet<String>) -> Result<ExitCode> {
    let Some(lock) = lockfile::read(dir)? else {
        bail!("{} not found in {}", lockfile::FILE_NAME, dir.display());
    };
    let terraform_ok = if excluded.contains("terraform") {
        println!("skip     terraform");
        true
    } else {
        check_terraform(dir, cutoff)?
    };
    let mut too_new = 0;
    for (addr, entry) in &lock {
        if excluded.contains(addr) {
            println!("skip     {addr} {}", entry.version);
            continue;
        }
        let version = Version::parse(&entry.version).with_context(|| addr.clone())?;
        let releases = registry::releases(addr)?;
        let Some(release) = releases.iter().find(|r| r.version == version) else {
            bail!("{addr} {version}: not found in the registry");
        };
        let ok = release.published_at < cutoff;
        if !ok {
            too_new += 1;
        }
        println!(
            "{} {addr} {version} (published {})",
            if ok { "ok      " } else { "TOO NEW " },
            release
                .published_at
                .to_rfc3339_opts(SecondsFormat::Secs, true)
        );
    }
    if too_new > 0 {
        eprintln!("{too_new} provider(s) were published after the cutoff; run `tfmin lock`");
    }
    if too_new > 0 || !terraform_ok {
        return Ok(ExitCode::FAILURE);
    }
    Ok(ExitCode::SUCCESS)
}

const TERRAFORM_VERSION_FILE: &str = ".terraform-version";

/// Checks the Terraform version pinned in `.terraform-version` without running terraform.
/// Returns false, after printing what to do, when it is too new or not pinned.
fn check_terraform(dir: &Path, cutoff: DateTime<Utc>) -> Result<bool> {
    // 改ざんされたバイナリを実行しないよう、terraform version ではなくインストール前の宣言を確認する
    let Some(path) = config::find_up(dir, TERRAFORM_VERSION_FILE) else {
        println!("UNPINNED terraform (no {TERRAFORM_VERSION_FILE} found)");
        terraform_guidance(dir, cutoff)?;
        return Ok(false);
    };
    let text = std::fs::read_to_string(&path)?;
    let pinned = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let Ok(version) = Version::parse(pinned.strip_prefix('v').unwrap_or(pinned)) else {
        println!("UNPINNED terraform {pinned:?} (from {})", path.display());
        terraform_guidance(dir, cutoff)?;
        return Ok(false);
    };
    let released = registry::terraform_release(&version)
        .with_context(|| format!("looking up Terraform {version} from {}", path.display()))?;
    let ok = released < cutoff;
    println!(
        "{} terraform {version} (released {}, from {})",
        if ok { "ok      " } else { "TOO NEW " },
        released.to_rfc3339_opts(SecondsFormat::Secs, true),
        path.display()
    );
    if !ok {
        terraform_guidance(dir, cutoff)?;
    }
    Ok(ok)
}

fn terraform_guidance(dir: &Path, cutoff: DateTime<Utc>) -> Result<()> {
    let required = tfconfig::collect(dir)?.terraform;
    let constraints = Constraints::parse(&required).context("required_version")?;
    let releases = registry::terraform_releases_before(cutoff)?;
    let file = dir.join(TERRAFORM_VERSION_FILE);
    eprintln!(
        "Terraform itself is not covered by {}. Do not install or run it until it is pinned to an allowed release.",
        lockfile::FILE_NAME
    );
    let Some(v) = select(&releases, &constraints, cutoff, None) else {
        eprintln!(
            "No Terraform release before the cutoff satisfies required_version {required:?}."
        );
        return Ok(());
    };
    eprintln!(
        "Newest allowed Terraform release{}: {v}\n\
         \x20 - write it to {} (read by tfenv and tfswitch; for mise run\n\
         \x20   `mise settings add idiomatic_version_file_enable_tools terraform`)\n\
         \x20 - pass it to hashicorp/setup-terraform as terraform_version\n\
         \x20 - or add \"terraform\" to exclude if Terraform is pinned and checked elsewhere",
        if required.is_empty() {
            ""
        } else {
            " satisfying required_version"
        },
        file.display()
    );
    Ok(())
}

fn lock(
    dir: &Path,
    cutoff: DateTime<Utc>,
    excluded: &HashSet<String>,
    upgrade: bool,
) -> Result<ExitCode> {
    let reqs = tfconfig::collect(dir)?.providers;
    if reqs.is_empty() {
        bail!("no required_providers found in {}", dir.display());
    }
    let mut lock = lockfile::read(dir)?.unwrap_or_default();
    let mut changed = false;
    for (addr, sources) in &reqs {
        if excluded.contains(addr) {
            println!("skip     {addr}");
            continue;
        }
        let constraints = Constraints::parse(sources).with_context(|| addr.clone())?;
        let releases = registry::releases(addr)?;
        let current = lock.get(addr).map(|e| e.version.clone());
        let locked = current.as_deref().filter(|_| !upgrade);
        let picked = select(&releases, &constraints, cutoff, locked)
            .with_context(|| {
                format!("{addr}: no release matching {sources:?} was published before the cutoff")
            })?
            .to_string();
        if current.as_deref() == Some(picked.as_str()) {
            println!("keep     {addr} {picked}");
            continue;
        }
        println!(
            "update   {addr} {} -> {picked}",
            current.as_deref().unwrap_or("(none)")
        );
        // version だけを書くと、terraform init がそのバージョンを入れて constraints と hashes を補う
        lock.insert(
            addr.clone(),
            lockfile::Entry {
                version: picked,
                constraints: None,
                hashes: vec![],
            },
        );
        changed = true;
    }
    if changed {
        lockfile::write(dir, &lock)?;
        println!(
            "wrote {}; run `terraform init` (or `terraform providers lock -platform=...`) to record hashes",
            dir.join(lockfile::FILE_NAME).display()
        );
    }
    Ok(ExitCode::SUCCESS)
}

/// Returns the locked version if it is still allowed, otherwise the newest allowed release.
fn select(
    releases: &[Release],
    constraints: &Constraints,
    cutoff: DateTime<Utc>,
    locked: Option<&str>,
) -> Option<Version> {
    let allowed = releases
        .iter()
        .filter(|r| r.published_at < cutoff && constraints.allows(&r.version))
        .map(|r| &r.version);
    let locked = locked.and_then(|l| Version::parse(l).ok());
    match locked {
        Some(l) if allowed.clone().any(|v| *v == l) => Some(l),
        _ => allowed.max().cloned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn releases() -> Vec<Release> {
        [
            ("6.73.0", "2026-11-11T21:33:11Z"),
            ("6.74.0", "2026-11-23T23:04:55Z"),
            ("6.75.0", "2026-12-03T20:04:31Z"),
            ("7.0.0-beta1", "2026-11-01T00:00:00Z"),
            ("6.76.0", "2026-12-06T00:00:00Z"),
        ]
        .into_iter()
        .map(|(v, d)| Release {
            version: Version::parse(v).unwrap(),
            published_at: config::parse_date(d).unwrap(),
        })
        .collect()
    }

    fn pick(constraint: &str, cutoff: &str, locked: Option<&str>) -> Option<String> {
        select(
            &releases(),
            &Constraints::parse(&[constraint]).unwrap(),
            config::parse_date(cutoff).unwrap(),
            locked,
        )
        .map(|v| v.to_string())
    }

    #[test]
    fn picks_the_newest_release_published_before_the_cutoff() {
        assert_eq!(
            pick("~> 6.0", "2026-12-05", None).as_deref(),
            Some("6.75.0")
        );
        assert_eq!(
            pick("~> 6.0", "2026-12-01", None).as_deref(),
            Some("6.74.0")
        );
        assert_eq!(
            pick("~> 6.0", "2099-01-01", None).as_deref(),
            Some("6.76.0")
        );
    }

    #[test]
    fn a_release_published_exactly_at_the_cutoff_is_rejected() {
        let at = "2026-12-03T20:04:31Z";
        assert_eq!(pick("", at, None).as_deref(), Some("6.74.0"));
        assert_eq!(
            pick("", "2026-12-03T20:04:32Z", None).as_deref(),
            Some("6.75.0")
        );
    }

    #[test]
    fn constraints_and_cutoff_both_apply() {
        assert_eq!(
            pick("< 6.74", "2026-12-05", None).as_deref(),
            Some("6.73.0")
        );
        assert_eq!(pick("= 6.76.0", "2026-12-05", None), None);
        assert_eq!(pick("~> 6.0", "2026-01-01", None), None);
    }

    #[test]
    fn prereleases_are_not_picked_unless_requested_exactly() {
        assert_eq!(pick(">= 6.0", "2026-11-05", None), None);
        assert_eq!(
            pick("= 7.0.0-beta1", "2026-11-05", None).as_deref(),
            Some("7.0.0-beta1")
        );
    }

    #[test]
    fn keeps_a_locked_version_that_is_still_allowed() {
        assert_eq!(
            pick("~> 6.0", "2026-12-05", Some("6.73.0")).as_deref(),
            Some("6.73.0")
        );
    }

    #[test]
    fn replaces_a_locked_version_that_is_too_new() {
        assert_eq!(
            pick("~> 6.0", "2026-12-05", Some("6.76.0")).as_deref(),
            Some("6.75.0")
        );
    }

    #[test]
    fn replaces_a_locked_version_that_violates_the_constraints() {
        assert_eq!(
            pick("~> 6.74", "2026-12-05", Some("6.73.0")).as_deref(),
            Some("6.75.0")
        );
    }

    #[test]
    fn replaces_a_locked_version_missing_from_the_registry_or_unparsable() {
        assert_eq!(
            pick("~> 6.0", "2026-12-05", Some("6.70.0")).as_deref(),
            Some("6.75.0")
        );
        assert_eq!(
            pick("~> 6.0", "2026-12-05", Some("not-a-version")).as_deref(),
            Some("6.75.0")
        );
    }
}
