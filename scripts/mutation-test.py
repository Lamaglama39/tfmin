"""Mutation testing: inject one bug at a time and check that `cargo test` catches it.

Usage: python3 scripts/mutation-test.py [START_INDEX]
Every file is restored after each run, even on failure.
"""
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
M = [
    ("src/main.rs", "let ok = release.published_at < cutoff;", "let ok = release.published_at <= cutoff;", "check: release at cutoff counted as ok"),
    ("src/main.rs", "return Ok(ExitCode::FAILURE);", "return Ok(ExitCode::SUCCESS);", "check: too-new exits 0"),
    ("src/main.rs", "ExitCode::from(2)", "ExitCode::from(1)", "errors exit 1 instead of 2"),
    ("src/main.rs", ".filter(|r| r.published_at < cutoff && constraints", ".filter(|r| r.published_at <= cutoff && constraints", "select: release at cutoff allowed"),
    ("src/main.rs", ".filter(|r| r.published_at < cutoff && constraints.allows(&r.version))", ".filter(|r| r.published_at < cutoff)", "select: constraints ignored"),
    ("src/main.rs", ".filter(|r| r.published_at < cutoff && constraints.allows(&r.version))", ".filter(|r| constraints.allows(&r.version))", "select: cutoff ignored"),
    ("src/main.rs", "Some(l) if allowed.clone().any(|v| *v == l) => Some(l),", "Some(l) => Some(l),", "select: keeps locked version even if not allowed"),
    ("src/main.rs", "let locked = current.as_deref().filter(|_| !upgrade);", "let locked = current.as_deref();", "lock --upgrade ignored"),
    ("src/main.rs", "if changed {", "if true {", "lock rewrites unchanged file"),
    ("src/main.rs", "hashes: vec![],\n            },\n        );\n        changed = true;", "hashes: lock.get(addr).map(|e| e.hashes.clone()).unwrap_or_default(),\n            },\n        );\n        changed = true;", "lock keeps stale hashes for a changed version"),
    ("src/config.rs", "(Some(a), Some(b)) => Ok(a.min(b)),", "(Some(a), Some(b)) => Ok(a.max(b)),", "cutoff: looser setting wins"),
    ("src/config.rs", "\"\" | \"d\" => 86_400,", "\"d\" => 86_400,", "age: bare number rejected"),
    ("src/config.rs", "\"m\" => 60,", "\"m\" => 1,", "age: minutes parsed as seconds"),
    ("src/config.rs", ".find(|p| p.is_file())", ".take(1).find(|p| p.is_file())", "config: parent dirs not searched"),
    ("src/config.rs", "toml::Value::Datetime(d) => parse_date(&d.to_string()),", "toml::Value::Datetime(_) => bail!(\"x\"),", "config: unquoted TOML date rejected"),
    ("src/constraint.rs", "Version::new(b.major, b.minor + 1, 0)", "Version::new(b.major + 1, 0, 0)", "~> x.y.z allows minor bumps"),
    ("src/constraint.rs", "if !v.pre.is_empty() && !self.0", "if false && !self.0", "prereleases allowed by ranges"),
    ("src/constraint.rs", "Op::Gt => v > b,", "Op::Gt => v >= b,", "> is >="),
    ("src/constraint.rs", "Op::Lt => v < b,", "Op::Lt => v <= b,", "< is <="),
    ("src/constraint.rs", "Op::Ne => v != b,", "Op::Ne => true,", "!= ignored"),
    ("src/constraint.rs", "self.0.iter().all(|t| t.allows(v))", "self.0.iter().any(|t| t.allows(v)) || self.0.is_empty()", "any term instead of all"),
    ("src/constraint.rs", "if segments > 3\n", "if segments > 4\n", "4-segment versions accepted"),
    ("src/main.rs", "if excluded.contains(addr) {\n            println!(\"skip     {addr} {}\"", "if false {\n            println!(\"skip     {addr} {}\"", "check: exclude ignored"),
    ("src/main.rs", "if excluded.contains(addr) {\n            println!(\"skip      {addr}\");", "if false {\n            println!(\"skip      {addr}\");", "lock: exclude ignored"),
    ("src/lockfile.rs", "\"  version     = {:?}\\n  constraints = {c:?}\"", "\"  version = {:?}\\n  constraints = {c:?}\"", "render: no alignment"),
    ("src/lockfile.rs", "(key, _) => bail!(\"{addr}: unexpected attribute {key:?}\"),", "_ => {}", "parse: unknown attributes silently dropped"),
    ("src/lockfile.rs", "bail!(\"unexpected top-level attribute\");", "", "parse: top-level attributes dropped"),
    ("src/tfconfig.rs", "if !hidden && path", "if path", "hidden .tf files read"),
    ("src/tfconfig.rs", "dirs.push(root.join(module.dir));", "let _ = module;", "modules.json ignored"),
    ("src/tfconfig.rs", "format!(\"registry.terraform.io/{s}\")", "s", "short source not normalized"),
    ("src/tfconfig.rs", "let s = source.trim().to_lowercase();", "let s = source.trim().to_string();", "source case not normalized"),
    ("src/tfconfig.rs", "format!(\"hashicorp/{name}\")", "name.to_string()", "missing source not defaulted"),
    ("src/tfconfig.rs", "list.extend(version);", "", "version constraints dropped"),
    ("src/registry.rs", "version: Version::parse(&i.attributes.version).ok()?,", "version: Version::parse(&i.attributes.version).unwrap(),", "registry: unparsable version panics"),
    ("src/main.rs", "let ok = released < cutoff;", "let ok = released <= cutoff;", "terraform: release at cutoff counted as ok"),
    ("src/main.rs", "if too_new > 0 || !terraform_ok {", "if too_new > 0 {", "terraform: violation does not fail check"),
    ("src/main.rs", "found)\");\n        terraform_guidance(dir, cutoff)?;\n        return Ok(false);", "found)\");\n        terraform_guidance(dir, cutoff)?;\n        return Ok(true);", "terraform: missing .terraform-version passes"),
    ("src/main.rs", "path.display());\n        terraform_guidance(dir, cutoff)?;\n        return Ok(false);", "path.display());\n        terraform_guidance(dir, cutoff)?;\n        return Ok(true);", "terraform: unpinned version passes"),
    ("src/main.rs", "pinned.strip_prefix('v').unwrap_or(pinned)", "pinned", "terraform: v prefix rejected"),
    ("src/main.rs", "config::find_up(dir, TERRAFORM_VERSION_FILE)", "Some(dir.join(TERRAFORM_VERSION_FILE)).filter(|p| p.is_file())", "terraform: parent dirs not searched"),
    ("src/main.rs", "let terraform_ok = if excluded.contains(\"terraform\") {", "let terraform_ok = if false {", "terraform: exclude ignored"),
    ("src/main.rs", "let constraints = Constraints::parse(&required).context(\"required_version\")?;", "let constraints = Constraints::parse::<&str>(&[]).unwrap();", "guidance: required_version ignored"),
    ("src/registry.rs", "        out.extend(page.into_iter()", "        if !out.is_empty() {\n            return Ok(out);\n        }\n        out.extend(page.into_iter()", "releases API: stops after the first page"),
    ("src/registry.rs", "if last.timestamp_created >= after {", "if false {", "releases API: no guard against a stuck cursor"),
    ("src/tfconfig.rs", "reqs.terraform.push(v.clone());", "", "required_version dropped"),
    ("src/registry.rs", '"tfmin/",', '"ureq/",', "requests: generic User-Agent"),
    ("src/main.rs", "let releases = registry::releases(addr)?;\n        let Some(release)", "let _ = registry::releases(addr)?;\n        let releases = registry::releases(addr)?;\n        let Some(release)", "check: duplicate request per provider"),
    ("src/main.rs", "let releases = registry::releases(addr)?;\n        let current", "let _ = registry::releases(addr)?;\n        let releases = registry::releases(addr)?;\n        let current", "lock: duplicate request per provider"),
    ("src/config.rs", "exclude_newer: top.exclude_newer.or(cfg.exclude_newer),", "exclude_newer: cfg.exclude_newer.or(top.exclude_newer),", "config: global exclude-newer beats the project"),
    ("src/config.rs", "min_release_age: top.min_release_age.or(cfg.min_release_age),", "min_release_age: top.min_release_age,", "config: global min-release-age dropped under a project"),
    ("src/config.rs", "exclude: top.exclude.or(cfg.exclude),", "exclude: Some(top.exclude.into_iter().chain(cfg.exclude).flatten().collect()),", "config: exclude lists merged instead of replaced"),
    ("src/config.rs", ".filter(|p| p.is_file());", ".filter(|_| false);", "config: global file ignored"),
    ("src/config.rs", "find_up(dir, FILE_NAME).filter(|p| !same(p));", "find_up(dir, FILE_NAME);", "config: global file read twice under home"),
    ("src/config.rs", "global.as_ref().and_then(|g| g.canonicalize().ok()) == p.canonicalize().ok()", "global.as_ref() == Some(p)", "config: same file not detected through /var -> /private/var"),
    ("src/config.rs", "Some(p) => vec![p.to_path_buf()],", "Some(p) => std::iter::once(p.to_path_buf()).chain(std::env::home_dir().map(|h| h.join(FILE_NAME)).filter(|g| g.is_file())).collect(),", "config: --config also reads the global file"),
    ("src/tfconfig.rs", "            check_addr(&addr)?;\n", "", "security: provider source from .tf not validated"),
    ("src/lockfile.rs", "        crate::tfconfig::check_addr(addr)?;\n", "", "security: lock file address not validated"),
    ("src/lockfile.rs", ".and_then(|()| std::fs::rename(&tmp, &path));", ".and_then(|()| std::fs::copy(&tmp, &path).map(|_| ()));", "security: lock file written through a symlink"),
    ("install.sh", "curl --proto '=https,file' --proto-redir '=https' --tlsv1.2 -fsSL -o \"$tmp/$asset\" ", "curl -fsSL -o \"$tmp/$asset\" ", "install: plain http allowed"),
    ("src/config.rs", ".checked_mul(unit_secs)", ".checked_add(unit_secs)", "age: unit ignored"),
    ("src/registry.rs", 'let at = format!("{after:.3}");', 'let at = format!("{after:.0}");', "releases API: cursor loses milliseconds"),
    ("src/main.rs", ".filter(|old| picked < *old)", ".filter(|old| picked > *old)", "lock: upgrades labelled as downgrades"),
    ("src/main.rs", "                downgraded += 1;\n", "", "lock: no warning after a downgrade"),
    ("install.sh", "aarch64 | arm64) arch=aarch64 ;;", "aarch64) arch=aarch64 ;;", "install: arm64 not mapped"),
    ("install.sh", "Darwin) os=apple-darwin ;;", "Darwin) os=unknown-linux-musl ;;", "install: macOS gets the Linux binary"),
    ("install.sh", '|| fail "checksum mismatch for $asset"', "|| true", "install: checksum not enforced"),
    ("install.sh", "releases/download/v${version#v}", "releases/download/$version", "install: version without v rejected"),
    ("install.sh", "version=${TFMIN_VERSION:-latest}", "version=latest", "install: VERSION ignored"),
    ("install.sh", "install_dir=${TFMIN_INSTALL_DIR:-$HOME/.local/bin}", "install_dir=$HOME/.local/bin", "install: INSTALL_DIR ignored"),
    ("install.sh", '*) echo "add $install_dir to PATH" ;;', "*) ;;", "install: no PATH hint"),
    ("install.sh", '*:$install_dir:*) ;;', '*:$install_dir:*) echo "add $install_dir to PATH" ;;', "install: PATH hint even when on PATH"),
    ("install.sh", 'tar -xzf "$tmp/$asset" -C "$tmp"\n  mkdir -p "$install_dir"', 'mkdir -p "$install_dir"\n  tar -xzf "$tmp/$asset" -C "$install_dir"\n  cp "$install_dir/tfmin" "$tmp/tfmin"', "install: archive unpacked into the install dir"),
]

def cargo_test():
    # 無限ループする変異もあるので、時間切れは「検出できた」として扱う
    try:
        r = subprocess.run(["cargo", "test", "-q"], cwd=ROOT, capture_output=True, text=True, timeout=180)
    except subprocess.TimeoutExpired:
        return "timeout"
    return r.returncode

survived = []
START = int(sys.argv[1]) if len(sys.argv) > 1 else 0
for path, old, new, desc in M[START:]:
    f = ROOT / path
    orig = f.read_text()
    assert orig.count(old) == 1, f"{desc}: pattern found {orig.count(old)} times"
    f.write_text(orig.replace(old, new))
    try:
        code = cargo_test()
    finally:
        f.write_text(orig)
    status = "killed  " if code != 0 else "SURVIVED"
    if code == 0:
        survived.append(desc)
    print(f"{status} {path:<18} {desc}", flush=True)
print(f"\n{len(M) - len(survived)}/{len(M)} mutants killed")
