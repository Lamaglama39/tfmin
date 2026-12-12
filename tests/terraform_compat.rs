//! Differential tests against a real `terraform` binary (needs `terraform` and `zip` on PATH).
//!
//! Terraform installs a fake provider from a local filesystem mirror, so no network is used.
//! Run with `cargo test -- --ignored`.

mod common;

use common::*;
use std::path::{Path, PathBuf};
use std::process::Command;

const ADDR: &str = "registry.terraform.io/test/dummy";

/// Versions available in the mirror and the mock registry.
const VERSIONS: &[&str] = &[
    "0.9.0",
    "1.0.0",
    "1.0.5",
    "1.1.0",
    "1.2.0-beta1",
    "1.2.0",
    "1.10.0",
    "2.0.0",
    "2.1.0-rc1",
    "3.0.0",
];

struct Env {
    cli_config: PathBuf,
}

/// Builds a filesystem mirror with one fake package per version for the current platform.
fn mirror(name: &str) -> Env {
    let root = workdir(name);
    let out = Command::new("terraform")
        .args(["version", "-json"])
        .output()
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let platform = json["platform"].as_str().unwrap().to_string();
    let pkg_dir = root.join("mirror/registry.terraform.io/test/dummy");
    std::fs::create_dir_all(&pkg_dir).unwrap();
    for v in VERSIONS {
        let stage = root.join(format!("stage/{v}"));
        let exe = stage.join(format!("terraform-provider-dummy_v{v}"));
        write(
            &stage,
            exe.file_name().unwrap().to_str().unwrap(),
            "#!/bin/sh\nexit 1\n",
        );
        let zip = pkg_dir.join(format!("terraform-provider-dummy_{v}_{platform}.zip"));
        let ok = Command::new("zip")
            .arg("-qj")
            .arg(&zip)
            .arg(&exe)
            .status()
            .unwrap();
        assert!(ok.success());
    }
    let cli_config = root.join("terraformrc");
    let mirror = root.join("mirror");
    write(
        &root,
        "terraformrc",
        &format!(
            "provider_installation {{\n  filesystem_mirror {{\n    path    = {:?}\n    include = [\"registry.terraform.io/test/*\"]\n  }}\n}}\n",
            mirror.display().to_string()
        ),
    );
    Env { cli_config }
}

fn terraform(env: &Env, dir: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new("terraform")
        .args(args)
        .args(["-input=false", "-no-color"])
        .current_dir(dir)
        .env("TF_CLI_CONFIG_FILE", &env.cli_config)
        .env_remove("TF_PLUGIN_CACHE_DIR")
        .env_remove("TF_DATA_DIR")
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    (out.status.success(), text)
}

fn locked_version(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join(".terraform.lock.hcl")).ok()?;
    let line = text
        .lines()
        .find(|l| l.trim_start().starts_with("version"))?;
    Some(line.split('"').nth(1)?.to_string())
}

fn main_tf(constraint: &str) -> String {
    let version = if constraint.is_empty() {
        String::new()
    } else {
        format!(", version = {constraint:?}")
    };
    format!(
        "terraform {{\n  required_providers {{\n    dummy = {{ source = \"test/dummy\"{version} }}\n  }}\n}}\n"
    )
}

fn clean(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(".terraform.lock.hcl"));
    let _ = std::fs::remove_dir_all(dir.join(".terraform"));
}

fn old_registry() -> String {
    let releases: Vec<(&str, &str)> = VERSIONS
        .iter()
        .map(|v| (*v, "2020-01-01T00:00:00Z"))
        .collect();
    registry(&[("test/dummy", provider_json(&releases))])
}

/// For every constraint, the version `lock` picks must equal the one `terraform init` picks
/// (with no cutoff in effect), and `terraform init` must accept the lock file `lock` wrote.
#[test]
#[ignore = "needs terraform and zip"]
fn lock_selects_the_same_version_as_terraform_for_every_constraint() {
    let env = mirror("compat_constraints");
    let dir = workdir("compat_constraints_project");
    // ここでは Terraform 本体ではなくプロバイダーの選択を比べる
    write(&dir, ".tfmin.toml", "exclude = [\"terraform\"]\n");
    let reg = old_registry();
    let constraints = [
        "",
        "1.0.5",
        "= 1.0.5",
        "=1.0.5",
        "!= 3.0.0",
        "> 1.0.0, < 1.1.0",
        ">= 1.1",
        ">=1.1,<2",
        "< 2.0.0",
        "<= 1.2",
        "< 1.0",
        "~> 1.0",
        "~> 1.0.0",
        "~> 1",
        "~> 1.1",
        "~> 1.2.0",
        "~> 0.9",
        "~> 2.0",
        ">= 1.0, < 1.10",
        "!= 2.0.0, ~> 2.0",
        "= 1.2.0-beta1",
        "1.2.0-beta1",
        ">= 1.2.0-beta1",
        "~> 2.1.0-rc1",
        "> 3.0.0",
    ];
    let mut mismatches = Vec::new();
    for c in constraints {
        write(&dir, "main.tf", &main_tf(c));

        clean(&dir);
        let (tf_ok, tf_out) = terraform(&env, &dir, &["init", "-backend=false"]);
        let tf_pick = tf_ok.then(|| locked_version(&dir)).flatten();

        clean(&dir);
        let r = run(&dir, &reg, &["lock", "--exclude-newer", "2099-01-01"]);
        let our_pick = (r.code == 0).then(|| locked_version(&dir)).flatten();

        println!("{c:<20} terraform={tf_pick:<10?} tfmin={our_pick:?}");
        if tf_pick != our_pick {
            mismatches.push(format!(
                "{c:?}: terraform={tf_pick:?} tfmin={our_pick:?}\n{tf_out}{}",
                r.stderr
            ));
            continue;
        }
        if our_pick.is_none() {
            continue;
        }
        // terraform init は lock が書いた version だけのエントリーをそのまま使い、hashes を補う
        let (ok, out) = terraform(&env, &dir, &["init", "-backend=false"]);
        assert!(ok, "{c:?}: terraform init rejected our lock file:\n{out}");
        assert!(
            out.contains("Reusing previous version of test/dummy"),
            "{c:?}:\n{out}"
        );
        assert_eq!(locked_version(&dir), our_pick, "{c:?}");
        let written = std::fs::read_to_string(dir.join(".terraform.lock.hcl")).unwrap();
        assert!(
            written.contains("h1:"),
            "{c:?}: hashes recorded:\n{written}"
        );

        // terraform が書き直したロックファイルを読めて、変更しないこと
        let r = run(&dir, &reg, &["lock", "--exclude-newer", "2099-01-01"]);
        assert_eq!(r.code, 0, "{c:?}: {}", r.stderr);
        let again = std::fs::read_to_string(dir.join(".terraform.lock.hcl")).unwrap();
        assert_eq!(
            again, written,
            "{c:?}: lock rewrote a terraform-written file"
        );
        let r = run(&dir, &reg, &["check", "--exclude-newer", "2099-01-01"]);
        assert_eq!(r.code, 0, "{c:?}: {}{}", r.stdout, r.stderr);
    }
    assert!(
        mismatches.is_empty(),
        "{} mismatch(es):\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

/// Constraints from a local child module are combined the same way Terraform combines them.
#[test]
#[ignore = "needs terraform and zip"]
fn lock_combines_child_module_constraints_like_terraform() {
    let env = mirror("compat_modules");
    let dir = workdir("compat_modules_project");
    let reg = old_registry();
    write(
        &dir,
        "main.tf",
        &(main_tf("~> 1.0") + "module \"child\" {\n  source = \"./child\"\n}\n"),
    );
    write(&dir, "child/main.tf", &main_tf("< 1.2"));

    let (ok, out) = terraform(&env, &dir, &["init", "-backend=false"]);
    assert!(ok, "{out}");
    let tf_pick = locked_version(&dir);
    assert_eq!(tf_pick.as_deref(), Some("1.1.0"));

    // terraform init が作った modules.json を使い、ロックファイルなしの状態から選び直す
    std::fs::remove_file(dir.join(".terraform.lock.hcl")).unwrap();
    let r = run(&dir, &reg, &["lock", "--exclude-newer", "2099-01-01"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert_eq!(locked_version(&dir), tf_pick);
}

/// The full workflow: lock -> init installs the old version -> init -upgrade sneaks in a new one
/// -> check fails -> lock rolls it back -> init installs the old version again.
#[test]
#[ignore = "needs terraform and zip"]
fn terraform_installs_what_lock_picked_and_check_catches_init_upgrade() {
    let env = mirror("compat_workflow");
    let dir = workdir("compat_workflow_project");
    let mut releases: Vec<(&str, &str)> = VERSIONS
        .iter()
        .map(|v| (*v, "2020-01-01T00:00:00Z"))
        .collect();
    // 3.0.0 だけ基準日より後に公開されたことにする
    releases.last_mut().unwrap().1 = "2026-12-06T00:00:00Z";
    let reg = registry(&[("test/dummy", provider_json(&releases))]);
    write(&dir, "main.tf", &main_tf(">= 1.0"));
    write(
        &dir,
        ".tfmin.toml",
        "exclude-newer = 2026-12-05\nexclude = [\"terraform\"]\n",
    );

    let r = run(&dir, &reg, &["lock"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert_eq!(locked_version(&dir).as_deref(), Some("2.0.0"));

    let (ok, out) = terraform(&env, &dir, &["init", "-backend=false"]);
    assert!(ok, "{out}");
    assert!(out.contains("Installing test/dummy v2.0.0"), "{out}");
    assert_eq!(run(&dir, &reg, &["check"]).code, 0);

    let (ok, out) = terraform(&env, &dir, &["init", "-backend=false", "-upgrade"]);
    assert!(ok, "{out}");
    assert_eq!(locked_version(&dir).as_deref(), Some("3.0.0"));
    let r = run(&dir, &reg, &["check"]);
    assert_eq!(r.code, 1, "{}", r.stdout);
    assert!(
        r.stdout.contains(&format!("TOO NEW  {ADDR} 3.0.0")),
        "{}",
        r.stdout
    );

    let r = run(&dir, &reg, &["lock"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(
        r.stdout
            .contains(&format!(
                "downgrade {ADDR} 3.0.0 -> 2.0.0 (3.0.0 was published after the cutoff, at 2026-12-06T00:00:00Z)"
            )),
        "{}",
        r.stdout
    );
    // 3.0.0 の hashes は 2.0.0 には使えないので消し、terraform init に記録し直させる
    assert_eq!(
        block(&dir),
        format!("provider \"{ADDR}\" {{\n  version = \"2.0.0\"\n}}\n")
    );
    let (ok, out) = terraform(&env, &dir, &["init", "-backend=false"]);
    assert!(ok, "{out}");
    assert!(out.contains("Installing test/dummy v2.0.0"), "{out}");
    assert!(block(&dir).contains("h1:"), "{}", block(&dir));
    assert_eq!(run(&dir, &reg, &["check"]).code, 0);
}

/// The provider block for `ADDR` in the lock file in `dir`.
fn block(dir: &Path) -> String {
    let text = std::fs::read_to_string(dir.join(".terraform.lock.hcl")).unwrap();
    let start = text.find(&format!("provider \"{ADDR}\"")).unwrap();
    let end = start + text[start..].find("\n}\n").unwrap() + 3;
    text[start..end].to_string()
}

/// `lock` keeps a Terraform-written entry (with hashes) byte for byte while it is allowed.
/// `lock --upgrade` moves it to the newest allowed version as a version-only entry, `terraform init`
/// installs that version and records hashes again, and after that neither command changes the file.
/// Also pins down what `terraform init -lockfile=readonly` (the CI step) does at each point.
#[test]
#[ignore = "needs terraform and zip"]
fn lock_keeps_hashes_and_upgrade_hands_hash_recording_back_to_terraform_init() {
    let env = mirror("compat_upgrade");
    let dir = workdir("compat_upgrade_project");
    let mut releases: Vec<(&str, &str)> = VERSIONS
        .iter()
        .map(|v| (*v, "2020-01-01T00:00:00Z"))
        .collect();
    // 3.0.0 だけ基準日より後に公開されたことにする
    releases.last_mut().unwrap().1 = "2026-12-06T00:00:00Z";
    let reg = registry(&[("test/dummy", provider_json(&releases))]);
    write(
        &dir,
        ".tfmin.toml",
        "exclude-newer = 2026-12-05\nexclude = [\"terraform\"]\n",
    );

    // Terraform が 1.0.5 をロックし、hashes を記録する。その後 required_providers を緩める
    write(&dir, "main.tf", &main_tf("1.0.5"));
    let (ok, out) = terraform(&env, &dir, &["init", "-backend=false"]);
    assert!(ok, "{out}");
    write(&dir, "main.tf", &main_tf(">= 1.0"));
    let (ok, out) = terraform(&env, &dir, &["init", "-backend=false"]);
    assert!(ok, "{out}");
    let by_terraform = std::fs::read_to_string(dir.join(".terraform.lock.hcl")).unwrap();
    assert!(
        block(&dir).contains("version     = \"1.0.5\""),
        "{by_terraform}"
    );
    assert!(block(&dir).contains("h1:"), "{by_terraform}");

    // lock: 1.0.5 は制約も基準日も満たすので、hashes を含めて1文字も変えない
    let r = run(&dir, &reg, &["lock"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(
        r.stdout.contains(&format!("keep      {ADDR} 1.0.5")),
        "{}",
        r.stdout
    );
    let after_lock = std::fs::read_to_string(dir.join(".terraform.lock.hcl")).unwrap();
    assert_eq!(after_lock, by_terraform);
    let (ok, out) = terraform(
        &env,
        &dir,
        &["init", "-backend=false", "-lockfile=readonly"],
    );
    assert!(ok, "{out}");
    assert!(!out.contains("Provider lock file not updated"), "{out}");

    // lock --upgrade: 基準日前の最新 2.0.0 にし、version だけのエントリーにする（3.0.0 は選ばない）
    let r = run(&dir, &reg, &["lock", "--upgrade"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(
        r.stdout
            .contains(&format!("update    {ADDR} 1.0.5 -> 2.0.0")),
        "{}",
        r.stdout
    );
    assert_eq!(
        block(&dir),
        format!("provider \"{ADDR}\" {{\n  version = \"2.0.0\"\n}}\n")
    );

    // この状態で readonly を実行すると、Terraform はハッシュを照合できないまま 2.0.0 を入れ、
    // 警告だけ出して成功する。ロックファイルは書き換わらない。だから手元で terraform init してからコミットする
    let (ok, out) = terraform(
        &env,
        &dir,
        &["init", "-backend=false", "-lockfile=readonly"],
    );
    assert!(ok, "{out}");
    assert!(out.contains("Provider lock file not updated"), "{out}");
    assert!(!block(&dir).contains("h1:"));

    // terraform init が 2.0.0 を使い、constraints と hashes を記録し直す
    let (ok, out) = terraform(&env, &dir, &["init", "-backend=false"]);
    assert!(ok, "{out}");
    assert!(
        out.contains("Reusing previous version of test/dummy"),
        "{out}"
    );
    let recorded = std::fs::read_to_string(dir.join(".terraform.lock.hcl")).unwrap();
    assert!(
        block(&dir).contains("version     = \"2.0.0\""),
        "{recorded}"
    );
    assert!(
        // Terraform は制約を正規化して書く
        block(&dir).contains("constraints = \">= 1.0.0\""),
        "{recorded}"
    );
    assert!(block(&dir).contains("h1:"), "{recorded}");

    // 2.0.0 が許可される最新なので、lock も lock --upgrade も変更しない（hashes も残る）
    for args in [&["lock"][..], &["lock", "--upgrade"][..]] {
        let r = run(&dir, &reg, args);
        assert_eq!(r.code, 0, "{args:?}: {}", r.stderr);
        assert!(
            r.stdout.contains(&format!("keep      {ADDR} 2.0.0")),
            "{args:?}: {}",
            r.stdout
        );
        let again = std::fs::read_to_string(dir.join(".terraform.lock.hcl")).unwrap();
        assert_eq!(again, recorded, "{args:?}");
    }
    let (ok, out) = terraform(
        &env,
        &dir,
        &["init", "-backend=false", "-lockfile=readonly"],
    );
    assert!(ok, "{out}");
    assert!(!out.contains("Provider lock file not updated"), "{out}");
    assert_eq!(run(&dir, &reg, &["check"]).code, 0);
}
