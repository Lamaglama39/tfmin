//! Black-box tests of the binary against a mock Terraform Registry.

mod common;

use common::*;
use std::path::Path;

const AWS: &str = "registry.terraform.io/hashicorp/aws";
const NULL: &str = "registry.terraform.io/hashicorp/null";
const RANDOM: &str = "registry.terraform.io/hashicorp/random";

fn aws_json() -> String {
    provider_json(&[
        ("5.99.0", "2026-06-01T00:00:00Z"),
        ("6.74.0", "2026-11-23T23:04:55Z"),
        ("6.75.0", "2026-12-03T20:04:31Z"),
        ("6.76.0", "2026-12-06T00:00:00Z"),
        ("7.0.0", "2026-11-30T00:00:00Z"),
    ])
}

fn local_json() -> String {
    provider_json(&[
        ("2.9.0", "2026-05-13T08:43:36Z"),
        ("2.9.1", "2026-09-10T15:54:56Z"),
    ])
}

fn random_json() -> String {
    provider_json(&[
        ("3.8.1", "2026-01-27T15:47:57Z"),
        ("3.9.0", "2026-05-13T08:00:00Z"),
        ("3.9.1", "2026-09-11T00:00:00Z"),
    ])
}

/// Registry knowing aws, local, null (real data) and random.
fn full_registry() -> String {
    registry(&[
        ("hashicorp/aws", aws_json()),
        ("hashicorp/local", local_json()),
        ("hashicorp/null", real_null_json()),
        ("hashicorp/random", random_json()),
    ])
}

const AWS_AND_NULL_TF: &str = r#"terraform {
  required_providers {
    aws  = { source = "hashicorp/aws", version = "~> 6.0" }
    null = { source = "hashicorp/null" }
  }
}
"#;

/// Matches the providers of `real_lock_file()`.
const FIXTURE_TF: &str = r#"terraform {
  required_providers {
    local  = { source = "hashicorp/local", version = "~> 2.0" }
    null   = { source = "hashicorp/null", version = ">= 3.0" }
    random = { source = "hashicorp/random", version = "~> 3.0" }
  }
}
"#;

fn config(dir: &Path, toml: &str) {
    write(dir, ".tfmin.toml", toml);
}

fn version_only(addr: &str, version: &str) -> String {
    format!("provider \"{addr}\" {{\n  version = \"{version}\"\n}}\n")
}

/// Replaces the whole `provider "addr" { ... }` block in a lock file.
fn replace_block(lock: &str, addr: &str, block: &str) -> String {
    let start = lock.find(&format!("provider \"{addr}\" {{")).unwrap();
    let end = start + lock[start..].find("\n}\n").unwrap() + 3;
    format!("{}{block}{}", &lock[..start], &lock[end..])
}

// ---------------------------------------------------------------- lock

#[test]
fn lock_writes_the_newest_allowed_version_of_each_provider() {
    let dir = workdir("lock_writes_newest");
    config(&dir, "exclude-newer = 2026-12-05\n");
    write(&dir, "main.tf", AWS_AND_NULL_TF);
    let r = run(&dir, &full_registry(), &["lock"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    // 6.76.0 は基準日より後、7.0.0 は制約外、null は実データの最新 3.3.2
    let want = format!(
        "# This file is maintained automatically by \"terraform init\".\n\
         # Manual edits may be lost in future updates.\n\n{}\n{}",
        version_only(AWS, "6.75.0"),
        version_only(NULL, "3.3.2")
    );
    assert_eq!(read(&dir, ".terraform.lock.hcl"), want);
    assert!(
        r.stdout.contains("cutoff: 2026-12-05T00:00:00Z"),
        "{}",
        r.stdout
    );
    assert!(
        r.stdout
            .contains(&format!("update    {AWS} (none) -> 6.75.0")),
        "{}",
        r.stdout
    );
    assert!(
        r.stdout
            .contains(&format!("update    {NULL} (none) -> 3.3.2")),
        "{}",
        r.stdout
    );
}

#[test]
fn lock_never_picks_a_prerelease_from_real_registry_data() {
    let dir = workdir("lock_no_prerelease");
    // 3.2.4-alpha.2 (2025-03-27) は基準日より前だが、プレリリースなので選ばれない
    config(&dir, "exclude-newer = 2025-04-01\n");
    write(
        &dir,
        "main.tf",
        "terraform {\n  required_providers {\n    null = { source = \"hashicorp/null\" }\n  }\n}\n",
    );
    let r = run(&dir, &full_registry(), &["lock"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(read(&dir, ".terraform.lock.hcl").contains(&version_only(NULL, "3.2.3")));
}

#[test]
fn lock_ignores_registry_versions_that_are_not_semver() {
    let dir = workdir("lock_non_semver");
    config(&dir, "exclude-newer = 2026-12-05\n");
    write(
        &dir,
        "main.tf",
        "terraform {\n  required_providers {\n    odd = { source = \"acme/odd\" }\n  }\n}\n",
    );
    let reg = registry(&[(
        "acme/odd",
        provider_json(&[
            ("1.0.0", "2020-01-01T00:00:00Z"),
            ("2.0", "2020-02-01T00:00:00Z"),
            ("latest", "2020-03-01T00:00:00Z"),
        ]),
    )]);
    let r = run(&dir, &reg, &["lock"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(
        read(&dir, ".terraform.lock.hcl")
            .contains(&version_only("registry.terraform.io/acme/odd", "1.0.0"))
    );
}

#[test]
fn lock_keeps_allowed_versions_and_leaves_the_file_byte_identical() {
    let dir = workdir("lock_keeps");
    config(&dir, "exclude-newer = 2026-06-01\n");
    write(&dir, "main.tf", FIXTURE_TF);
    write(&dir, ".terraform.lock.hcl", &real_lock_file());
    let r = run(&dir, &full_registry(), &["lock"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert_eq!(read(&dir, ".terraform.lock.hcl"), real_lock_file());
    assert_eq!(r.stdout.matches("keep      ").count(), 3, "{}", r.stdout);
    assert!(!r.stdout.contains("wrote"), "{}", r.stdout);
}

#[test]
fn lock_replaces_only_too_new_entries_and_preserves_the_rest_byte_for_byte() {
    let dir = workdir("lock_replaces_too_new");
    config(&dir, "exclude-newer = 2026-06-01\n");
    write(&dir, "main.tf", FIXTURE_TF);
    // null だけを基準日より後の 3.3.2 にしたロックファイル（terraform init -upgrade 後を想定）
    let null_block = format!(
        "provider \"{NULL}\" {{\n  version     = \"3.3.2\"\n  constraints = \">= 3.0.0\"\n  hashes = [\n    \"h1:x=\",\n  ]\n}}\n"
    );
    let too_new = replace_block(&real_lock_file(), NULL, &null_block);
    write(&dir, ".terraform.lock.hcl", &too_new);
    let r = run(&dir, &full_registry(), &["lock"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    let want = replace_block(&real_lock_file(), NULL, &version_only(NULL, "3.3.0"));
    assert_eq!(read(&dir, ".terraform.lock.hcl"), want);
    // 下げたことと理由を表示し、ハッシュを記録し直すよう警告する
    assert!(
        r.stdout.contains(&format!(
            "downgrade {NULL} 3.3.2 -> 3.3.0 (3.3.2 was published after the cutoff, at 2026-09-10T15:58:55Z)"
        )),
        "{}",
        r.stdout
    );
    assert!(
        r.stderr.contains(
            "warning: 1 provider(s) were downgraded and their hashes removed; run `terraform init`"
        ),
        "{}",
        r.stderr
    );
}

#[test]
fn lock_labels_a_downgrade_caused_by_constraints_and_plain_updates_differently() {
    let dir = workdir("lock_downgrade_constraints");
    config(
        &dir,
        "exclude-newer = 2026-12-05
",
    );
    // 6.75.0 をロックした後、required_providers を < 6.75 に締めた想定
    write(
        &dir,
        "main.tf",
        "terraform {\n  required_providers {\n    aws = { source = \"hashicorp/aws\", version = \"< 6.75\" }\n    null = { source = \"hashicorp/null\" }\n    random = { source = \"hashicorp/random\" }\n  }\n}\n",
    );
    // random は Registry にないバージョン（取り下げられた想定）
    write(
        &dir,
        ".terraform.lock.hcl",
        &[
            version_only(AWS, "6.75.0"),
            version_only(NULL, "3.3.0"),
            version_only(RANDOM, "9.9.9"),
        ]
        .join("\n"),
    );
    let r = run(&dir, &full_registry(), &["lock", "--upgrade"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(
        r.stdout.contains(&format!(
            "downgrade {AWS} 6.75.0 -> 6.74.0 (6.75.0 does not match [\"< 6.75\"])"
        )),
        "{}",
        r.stdout
    );
    // 上げるのは update のまま
    assert!(
        r.stdout
            .contains(&format!("update    {NULL} 3.3.0 -> 3.3.2")),
        "{}",
        r.stdout
    );
    assert!(
        r.stdout.contains(&format!(
            "downgrade {RANDOM} 9.9.9 -> 3.9.1 (9.9.9 is not in the registry)"
        )),
        "{}",
        r.stdout
    );
    assert!(
        r.stderr.contains("warning: 2 provider(s) were downgraded"),
        "{}",
        r.stderr
    );
}

#[test]
fn lock_upgrade_reselects_versions_that_are_still_allowed() {
    let dir = workdir("lock_upgrade");
    config(&dir, "exclude-newer = 2026-06-01\n");
    write(&dir, "main.tf", FIXTURE_TF);
    write(&dir, ".terraform.lock.hcl", &real_lock_file());
    let r = run(&dir, &full_registry(), &["lock", "--upgrade"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    let lock = read(&dir, ".terraform.lock.hcl");
    // random 3.8.1 -> 3.9.0（3.9.1 は基準日より後）。local と null は既に最新の許可版
    assert!(
        lock.contains(&version_only(
            "registry.terraform.io/hashicorp/random",
            "3.9.0"
        )),
        "{lock}"
    );
    assert!(
        lock.contains("version     = \"2.9.0\""),
        "local keeps its hashes: {lock}"
    );
    assert!(
        lock.contains("version     = \"3.3.0\""),
        "null keeps its hashes: {lock}"
    );
}

#[test]
fn lock_applies_constraints_from_modules_listed_in_modules_json() {
    let dir = workdir("lock_modules");
    config(&dir, "exclude-newer = 2026-12-05\n");
    write(
        &dir,
        "main.tf",
        "terraform {\n  required_providers {\n    aws = { source = \"hashicorp/aws\", version = \"~> 6.0\" }\n  }\n}\n",
    );
    write(
        &dir,
        "modules/child/main.tf",
        "terraform {\n  required_providers {\n    aws = { source = \"hashicorp/aws\", version = \">= 6.0\" }\n  }\n}\n",
    );
    write(
        &dir,
        ".terraform/modules/remote/main.tf",
        "terraform {\n  required_providers {\n    aws = { source = \"hashicorp/aws\", version = \"< 6.75\" }\n  }\n}\n",
    );
    let manifest = r#"{"Modules":[{"Key":"","Source":"","Dir":"."},{"Key":"child","Source":"./modules/child","Dir":"modules/child"},{"Key":"remote","Source":"registry.terraform.io/x/y/aws","Version":"1.0.0","Dir":".terraform/modules/remote"}]}"#;
    write(&dir, ".terraform/modules/modules.json", manifest);
    let reg = full_registry();
    let r = run(&dir, &reg, &["lock"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(read(&dir, ".terraform.lock.hcl").contains(&version_only(AWS, "6.74.0")));

    // modules.json がなければ子モジュールの制約は効かない（制約の出どころの確認）
    std::fs::remove_file(dir.join(".terraform/modules/modules.json")).unwrap();
    let r = run(&dir, &reg, &["lock", "--upgrade"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(read(&dir, ".terraform.lock.hcl").contains(&version_only(AWS, "6.75.0")));
}

#[test]
fn lock_reports_a_broken_modules_json() {
    let dir = workdir("lock_broken_modules_json");
    config(&dir, "exclude-newer = 2026-12-05\n");
    write(&dir, "main.tf", AWS_AND_NULL_TF);
    write(&dir, ".terraform/modules/modules.json", "{");
    let r = run(&dir, &full_registry(), &["lock"]);
    assert_eq!(r.code, 2);
    assert!(r.stderr.contains("modules.json"), "{}", r.stderr);
}

#[test]
fn lock_reads_only_visible_tf_files() {
    let dir = workdir("lock_visible_tf_only");
    config(&dir, "exclude-newer = 2026-12-05\n");
    write(&dir, "main.tf", AWS_AND_NULL_TF);
    // どれかを読んでしまうと aws が 6.74.0 になる、または構文エラーで失敗する
    let pin = "terraform {\n  required_providers {\n    aws = { source = \"hashicorp/aws\", version = \"= 6.74.0\" }\n  }\n}\n";
    write(&dir, ".hidden.tf", pin);
    write(&dir, "pin.tf.json", pin);
    write(&dir, "pin.tfvars", pin);
    write(&dir, "sub/pin.tf", pin);
    let r = run(&dir, &full_registry(), &["lock"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(read(&dir, ".terraform.lock.hcl").contains(&version_only(AWS, "6.75.0")));
}

#[test]
fn lock_keeps_entries_for_providers_that_are_no_longer_required() {
    let dir = workdir("lock_keeps_unrelated");
    config(&dir, "exclude-newer = 2026-12-05\n");
    write(&dir, "main.tf", AWS_AND_NULL_TF);
    let old = version_only("registry.terraform.io/hashicorp/old", "1.0.0");
    write(&dir, ".terraform.lock.hcl", &old);
    let r = run(&dir, &full_registry(), &["lock"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(read(&dir, ".terraform.lock.hcl").contains(&old));
}

#[test]
fn lock_skips_excluded_providers_without_contacting_the_registry() {
    let dir = workdir("lock_excluded");
    config(
        &dir,
        "exclude-newer = 2026-12-05\nexclude = [\"hashicorp/null\", \"Example.com/acme/private\"]\n",
    );
    write(
        &dir,
        "main.tf",
        "terraform {\n  required_providers {\n    aws     = { source = \"hashicorp/aws\", version = \"~> 6.0\" }\n    null    = { source = \"hashicorp/null\" }\n    private = { source = \"example.com/acme/private\" }\n  }\n}\n",
    );
    // null を問い合わせると 404 で失敗するレジストリ
    let reg = registry(&[("hashicorp/aws", aws_json())]);
    let r = run(&dir, &reg, &["lock"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    let lock = read(&dir, ".terraform.lock.hcl");
    assert!(lock.contains(&version_only(AWS, "6.75.0")));
    assert!(
        !lock.contains("null") && !lock.contains("private"),
        "{lock}"
    );
    assert!(
        r.stdout.contains(&format!("skip      {NULL}")),
        "{}",
        r.stdout
    );
    assert!(
        r.stdout.contains("skip      example.com/acme/private"),
        "{}",
        r.stdout
    );
}

#[test]
fn lock_fails_without_writing_anything_when_a_provider_has_no_allowed_release() {
    let dir = workdir("lock_no_match");
    config(&dir, "exclude-newer = 2026-12-05\n");
    // aws の 6.76.0 は基準日より後。null は問題ないが、途中まで書き込まないことを確認する
    write(
        &dir,
        "main.tf",
        "terraform {\n  required_providers {\n    aws  = { source = \"hashicorp/aws\", version = \"= 6.76.0\" }\n    null = { source = \"hashicorp/null\" }\n  }\n}\n",
    );
    let r = run(&dir, &full_registry(), &["lock"]);
    assert_eq!(r.code, 2);
    assert!(r.stderr.contains("no release matching"), "{}", r.stderr);
    assert!(!dir.join(".terraform.lock.hcl").exists());

    write(&dir, ".terraform.lock.hcl", &version_only(NULL, "3.2.0"));
    let r = run(&dir, &full_registry(), &["lock", "--upgrade"]);
    assert_eq!(r.code, 2);
    assert_eq!(
        read(&dir, ".terraform.lock.hcl"),
        version_only(NULL, "3.2.0")
    );
}

#[test]
fn lock_fails_when_no_required_providers_are_declared() {
    let dir = workdir("lock_no_requirements");
    config(&dir, "exclude-newer = 2026-12-05\n");
    write(&dir, "main.tf", "resource \"null_resource\" \"x\" {}\n");
    let r = run(&dir, &full_registry(), &["lock"]);
    assert_eq!(r.code, 2);
    assert!(r.stderr.contains("no required_providers"), "{}", r.stderr);
}

#[test]
fn lock_fails_on_invalid_version_constraints() {
    let dir = workdir("lock_bad_constraint");
    config(&dir, "exclude-newer = 2026-12-05\n");
    write(
        &dir,
        "main.tf",
        "terraform {\n  required_providers {\n    aws = { source = \"hashicorp/aws\", version = \"latest\" }\n  }\n}\n",
    );
    let r = run(&dir, &full_registry(), &["lock"]);
    assert_eq!(r.code, 2);
    assert!(
        r.stderr.contains("invalid constraint \"latest\""),
        "{}",
        r.stderr
    );
}

#[test]
fn lock_fails_for_providers_outside_registry_terraform_io() {
    let dir = workdir("lock_other_host");
    config(&dir, "exclude-newer = 2026-12-05\n");
    write(
        &dir,
        "main.tf",
        "terraform {\n  required_providers {\n    foo = { source = \"example.com/acme/foo\" }\n  }\n}\n",
    );
    let r = run(&dir, &full_registry(), &["lock"]);
    assert_eq!(r.code, 2);
    assert!(r.stderr.contains("add it to `exclude`"), "{}", r.stderr);
}

#[test]
fn lock_fails_when_the_registry_does_not_know_the_provider() {
    let dir = workdir("lock_unknown_provider");
    config(&dir, "exclude-newer = 2026-12-05\n");
    write(
        &dir,
        "main.tf",
        "terraform {\n  required_providers {\n    nope = { source = \"hashicorp/nope\" }\n  }\n}\n",
    );
    let r = run(&dir, &full_registry(), &["lock"]);
    assert_eq!(r.code, 2);
    assert!(
        r.stderr.contains("/v2/providers/hashicorp/nope"),
        "{}",
        r.stderr
    );
    assert!(r.stderr.contains("404"), "{}", r.stderr);
}

#[test]
fn lock_fails_on_a_lock_file_it_cannot_parse() {
    let dir = workdir("lock_bad_lock_file");
    config(&dir, "exclude-newer = 2026-12-05\n");
    write(&dir, "main.tf", AWS_AND_NULL_TF);
    write(
        &dir,
        ".terraform.lock.hcl",
        "provider \"x\" {\n  version = \"1.0.0\"\n  surprise = true\n}\n",
    );
    let r = run(&dir, &full_registry(), &["lock"]);
    assert_eq!(r.code, 2);
    assert!(r.stderr.contains(".terraform.lock.hcl"), "{}", r.stderr);
    assert!(
        read(&dir, ".terraform.lock.hcl").contains("surprise"),
        "file must not be rewritten"
    );
}

// ---------------------------------------------------------------- check

#[test]
fn check_passes_when_every_locked_version_is_older_than_the_cutoff() {
    let dir = workdir("check_passes");
    config(
        &dir,
        "exclude-newer = 2026-06-01\nexclude = [\"terraform\"]\n",
    );
    write(&dir, ".terraform.lock.hcl", &real_lock_file());
    let r = run(&dir, &full_registry(), &["check"]);
    assert_eq!(r.code, 0, "{}{}", r.stdout, r.stderr);
    assert!(
        r.stdout.contains(&format!(
            "ok       {NULL} 3.3.0 (published 2026-05-13T08:16:04Z)"
        )),
        "{}",
        r.stdout
    );
    assert_eq!(r.stdout.matches("ok       ").count(), 3, "{}", r.stdout);
}

#[test]
fn check_fails_with_exit_code_1_and_lists_every_too_new_provider() {
    let dir = workdir("check_fails");
    config(
        &dir,
        "exclude-newer = 2026-06-01\nexclude = [\"terraform\"]\n",
    );
    let lock = real_lock_file()
        .replace("version     = \"2.9.0\"", "version     = \"2.9.1\"")
        .replace("version     = \"3.3.0\"", "version     = \"3.3.2\"");
    write(&dir, ".terraform.lock.hcl", &lock);
    let r = run(&dir, &full_registry(), &["check"]);
    assert_eq!(r.code, 1, "{}{}", r.stdout, r.stderr);
    assert!(
        r.stdout.contains(
            "TOO NEW  registry.terraform.io/hashicorp/local 2.9.1 (published 2026-09-10T15:54:56Z)"
        ),
        "{}",
        r.stdout
    );
    assert!(
        r.stdout.contains(&format!(
            "TOO NEW  {NULL} 3.3.2 (published 2026-09-10T15:58:55Z)"
        )),
        "{}",
        r.stdout
    );
    assert!(
        r.stdout
            .contains("ok       registry.terraform.io/hashicorp/random 3.8.1"),
        "{}",
        r.stdout
    );
    assert!(
        r.stderr
            .contains("2 provider(s) were published after the cutoff"),
        "{}",
        r.stderr
    );
}

#[test]
fn check_treats_a_release_published_exactly_at_the_cutoff_as_too_new() {
    let dir = workdir("check_boundary");
    config(&dir, "exclude = [\"terraform\"]\n");
    write(&dir, ".terraform.lock.hcl", &version_only(NULL, "3.3.0"));
    let reg = full_registry();
    let r = run(
        &dir,
        &reg,
        &["check", "--exclude-newer", "2026-05-13T08:16:04Z"],
    );
    assert_eq!(r.code, 1, "{}", r.stdout);
    let r = run(
        &dir,
        &reg,
        &["check", "--exclude-newer", "2026-05-13T08:16:05Z"],
    );
    assert_eq!(r.code, 0, "{}", r.stdout);
}

#[test]
fn check_skips_excluded_providers_without_contacting_the_registry() {
    let dir = workdir("check_excluded");
    config(
        &dir,
        "exclude-newer = 2026-06-01\nexclude = [\"example.com/acme/private\", \"terraform\"]\n",
    );
    write(
        &dir,
        ".terraform.lock.hcl",
        &version_only("example.com/acme/private", "9.9.9"),
    );
    let r = run(&dir, &registry(&[]), &["check"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(
        r.stdout.contains("skip     example.com/acme/private 9.9.9"),
        "{}",
        r.stdout
    );
}

#[test]
fn check_fails_with_exit_code_2_on_errors() {
    let reg = full_registry();
    let cases = [
        ("missing lock file", None, ".terraform.lock.hcl not found"),
        (
            "version not in the registry",
            Some(version_only(NULL, "3.0.99")),
            "3.0.99: not found in the registry",
        ),
        (
            "version that is not semver",
            Some(version_only(NULL, "latest")),
            "registry.terraform.io/hashicorp/null",
        ),
        (
            "provider outside registry.terraform.io",
            Some(version_only("example.com/acme/foo", "1.0.0")),
            "add it to `exclude`",
        ),
        (
            "provider unknown to the registry",
            Some(version_only(
                "registry.terraform.io/hashicorp/nope",
                "1.0.0",
            )),
            "404",
        ),
    ];
    for (i, (name, lock, want)) in cases.into_iter().enumerate() {
        let dir = workdir(&format!("check_errors_{i}"));
        config(
            &dir,
            "exclude-newer = 2026-06-01\nexclude = [\"terraform\"]\n",
        );
        if let Some(lock) = lock {
            write(&dir, ".terraform.lock.hcl", &lock);
        }
        let r = run(&dir, &reg, &["check"]);
        assert_eq!(r.code, 2, "{name}: {}", r.stdout);
        assert!(r.stderr.contains(want), "{name}: {}", r.stderr);
    }
}

// ---------------------------------------------------------------- config

#[test]
fn config_file_is_found_in_a_parent_directory() {
    let root = workdir("config_parent");
    config(
        &root,
        "exclude-newer = 2026-06-01\nexclude = [\"terraform\"]\n",
    );
    let dir = root.join("envs/prod");
    write(&dir, ".terraform.lock.hcl", &version_only(NULL, "3.3.0"));
    let r = run(&dir, &full_registry(), &["check"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(
        r.stdout.contains("cutoff: 2026-06-01T00:00:00Z"),
        "{}",
        r.stdout
    );
}

#[test]
fn the_nearest_config_file_wins() {
    let root = workdir("config_nearest");
    config(
        &root,
        "exclude-newer = 2020-01-01\nexclude = [\"terraform\"]\n",
    );
    let dir = root.join("envs/prod");
    config(
        &dir,
        "exclude-newer = 2026-06-01\nexclude = [\"terraform\"]\n",
    );
    write(&dir, ".terraform.lock.hcl", &version_only(NULL, "3.3.0"));
    let r = run(&dir, &full_registry(), &["check"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
}

#[test]
fn dir_flag_selects_the_terraform_directory_and_its_config() {
    let root = workdir("config_dir_flag");
    let dir = root.join("infra");
    config(
        &dir,
        "exclude-newer = 2026-06-01\nexclude = [\"terraform\"]\n",
    );
    write(&dir, ".terraform.lock.hcl", &version_only(NULL, "3.3.0"));
    let r = run(&root, &full_registry(), &["check", "--dir", "infra"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(
        r.stdout.contains("cutoff: 2026-06-01T00:00:00Z"),
        "{}",
        r.stdout
    );
}

#[test]
fn config_flag_loads_an_explicit_file() {
    let dir = workdir("config_flag");
    write(
        &dir,
        "custom.toml",
        "exclude-newer = 2026-06-01\nexclude = [\"terraform\"]\n",
    );
    write(&dir, ".terraform.lock.hcl", &version_only(NULL, "3.3.0"));
    let r = run(
        &dir,
        &full_registry(),
        &["check", "--config", "custom.toml"],
    );
    assert_eq!(r.code, 0, "{}", r.stderr);
    let r = run(
        &dir,
        &full_registry(),
        &["check", "--config", "missing.toml"],
    );
    assert_eq!(r.code, 2);
    assert!(r.stderr.contains("missing.toml"), "{}", r.stderr);
}

#[test]
fn cli_flags_override_the_config_file_key_by_key() {
    let dir = workdir("config_override");
    config(
        &dir,
        "exclude-newer = 2026-06-01\nexclude = [\"terraform\"]\n",
    );
    write(&dir, ".terraform.lock.hcl", &version_only(NULL, "3.3.2"));
    let reg = full_registry();
    assert_eq!(run(&dir, &reg, &["check"]).code, 1);
    let r = run(&dir, &reg, &["check", "--exclude-newer", "2026-12-05"]);
    assert_eq!(r.code, 0, "{}", r.stdout);
    // フラグで上書きしなかった exclude-newer は残り、厳しい方が使われる
    let r = run(&dir, &reg, &["check", "--min-release-age", "1d"]);
    assert_eq!(r.code, 1, "{}", r.stdout);
    assert!(
        r.stdout.contains("cutoff: 2026-06-01T00:00:00Z"),
        "{}",
        r.stdout
    );
}

#[test]
fn min_release_age_is_measured_from_now() {
    let dir = workdir("config_age_now");
    config(&dir, "exclude = [\"terraform\"]\n");
    let reg = registry(&[(
        "acme/clock",
        provider_json(&[
            ("1.0.0", "2020-01-01T00:00:00Z"),
            ("2.0.0", "2099-01-01T00:00:00Z"),
        ]),
    )]);
    let addr = "registry.terraform.io/acme/clock";
    write(&dir, ".terraform.lock.hcl", &version_only(addr, "1.0.0"));
    assert_eq!(
        run(&dir, &reg, &["check", "--min-release-age", "30d"]).code,
        0
    );
    assert_eq!(
        run(&dir, &reg, &["check", "--min-release-age", "100000d"]).code,
        1
    );
    write(&dir, ".terraform.lock.hcl", &version_only(addr, "2.0.0"));
    assert_eq!(
        run(&dir, &reg, &["check", "--min-release-age", "0d"]).code,
        1
    );
}

#[test]
fn configuration_errors_exit_with_code_2() {
    let reg = full_registry();
    let cases = [
        (
            "no cutoff configured",
            None,
            vec![],
            "neither min-release-age nor exclude-newer",
        ),
        (
            "unknown key",
            Some("minimum-release-age = \"7d\"\n"),
            vec![],
            "unknown field",
        ),
        (
            "bad age",
            Some("min-release-age = \"7 days\"\n"),
            vec![],
            "invalid min-release-age",
        ),
        (
            "bad date",
            Some("exclude-newer = \"12/05\"\n"),
            vec![],
            "invalid exclude-newer",
        ),
        (
            "bad flag",
            None,
            vec!["--min-release-age", "soon"],
            "invalid min-release-age",
        ),
        (
            "huge age",
            None,
            vec!["--min-release-age", "9999999999999d"],
            "too large",
        ),
    ];
    for (i, (name, toml, flags, want)) in cases.into_iter().enumerate() {
        let dir = workdir(&format!("config_errors_{i}"));
        if let Some(toml) = toml {
            config(&dir, toml);
        }
        write(&dir, ".terraform.lock.hcl", &version_only(NULL, "3.3.0"));
        let mut args = vec!["check"];
        args.extend(flags);
        let r = run(&dir, &reg, &args);
        assert_eq!(r.code, 2, "{name}");
        assert!(r.stderr.contains(want), "{name}: {}", r.stderr);
    }
}

// ---------------------------------------------------------------- terraform itself

/// Terraform releases as the Releases API reports them (20 per page, newest first).
/// 1.16.7 is a backport released after 1.17.0. Before the 2026-12-05 cutoff, page 1 holds the five
/// recent releases and 1.0.29-1.0.15, and page 2 holds 1.0.14-1.0.0 and 1.15.0, whose old
/// timestamp puts it last although it is the highest 1.x below 1.16.
fn terraform_releases() -> Vec<(String, String)> {
    let mut r: Vec<(String, String)> = [
        ("1.16.6", "2026-10-01T00:00:00.000Z"),
        ("1.17.0", "2026-10-21T17:33:56.648Z"),
        ("1.16.7", "2026-10-22T09:31:21.176Z"),
        ("1.17.3", "2026-12-02T13:43:53.934Z"),
        ("1.18.0-beta1", "2026-12-03T00:00:00.000Z"),
        ("1.17.4", "2026-12-06T00:00:00.000Z"),
        ("1.15.0", "2020-06-01T00:00:00.000Z"),
    ]
    .iter()
    .map(|(v, at)| (v.to_string(), at.to_string()))
    .collect();
    for i in 0..30 {
        r.push((
            format!("1.0.{i}"),
            format!("2021-01-{:02}T00:00:00.000Z", i + 1),
        ));
    }
    r
}

/// A mock serving the Terraform releases above and null 3.3.0 for the lock file.
fn terraform_mock() -> String {
    let releases = terraform_releases();
    let refs: Vec<(&str, &str)> = releases
        .iter()
        .map(|(v, at)| (v.as_str(), at.as_str()))
        .collect();
    mock(&[("hashicorp/null", real_null_json())], &refs)
}

/// A Terraform directory with an allowed provider, so only Terraform itself can fail.
fn terraform_dir(name: &str, terraform_version: Option<&str>) -> std::path::PathBuf {
    let dir = workdir(name);
    config(&dir, "exclude-newer = 2026-12-05\n");
    write(&dir, ".terraform.lock.hcl", &version_only(NULL, "3.3.0"));
    if let Some(v) = terraform_version {
        write(&dir, ".terraform-version", v);
    }
    dir
}

#[test]
fn check_passes_when_the_pinned_terraform_is_older_than_the_cutoff() {
    let dir = terraform_dir("tf_ok", Some("1.17.3\n"));
    let r = run(&dir, &terraform_mock(), &["check"]);
    assert_eq!(r.code, 0, "{}{}", r.stdout, r.stderr);
    assert!(
        r.stdout
            .contains("ok       terraform 1.17.3 (released 2026-12-02T13:43:53Z, from "),
        "{}",
        r.stdout
    );
    assert!(r.stderr.is_empty(), "{}", r.stderr);
}

#[test]
fn check_fails_when_the_pinned_terraform_is_too_new_and_names_the_newest_allowed_release() {
    let dir = terraform_dir("tf_too_new", Some("1.17.4\n"));
    let r = run(&dir, &terraform_mock(), &["check"]);
    assert_eq!(r.code, 1, "{}{}", r.stdout, r.stderr);
    assert!(
        r.stdout
            .contains("TOO NEW  terraform 1.17.4 (released 2026-12-06T00:00:00Z"),
        "{}",
        r.stdout
    );
    // 1.18.0-beta1 は基準日より前でもプレリリースなので案内しない
    assert!(
        r.stderr
            .contains("Newest allowed Terraform release: 1.17.3\n"),
        "{}",
        r.stderr
    );
    assert!(
        r.stderr.contains("Do not install or run it"),
        "{}",
        r.stderr
    );
    assert!(
        r.stdout.contains(&format!("ok       {NULL} 3.3.0")),
        "providers are still checked: {}",
        r.stdout
    );
}

#[test]
fn check_fails_when_terraform_is_not_pinned() {
    let reg = terraform_mock();
    let cases = [
        (None, "UNPINNED terraform (no .terraform-version found)"),
        (Some("latest\n"), "UNPINNED terraform \"latest\""),
        (
            Some("latest:^1.16\n"),
            "UNPINNED terraform \"latest:^1.16\"",
        ),
        (
            Some("min-required\n"),
            "UNPINNED terraform \"min-required\"",
        ),
        (Some("1.17\n"), "UNPINNED terraform \"1.17\""),
        (Some("\n"), "UNPINNED terraform \"\""),
    ];
    for (i, (content, want)) in cases.into_iter().enumerate() {
        let dir = terraform_dir(&format!("tf_unpinned_{i}"), content);
        let r = run(&dir, &reg, &["check"]);
        assert_eq!(r.code, 1, "{content:?}: {}", r.stdout);
        assert!(r.stdout.contains(want), "{content:?}: {}", r.stdout);
        assert!(
            r.stderr
                .contains("Newest allowed Terraform release: 1.17.3"),
            "{content:?}: {}",
            r.stderr
        );
    }
}

#[test]
fn check_reads_terraform_version_from_parent_dirs_with_v_prefix_and_crlf() {
    let root = workdir("tf_parent");
    write(&root, ".terraform-version", "v1.17.3\r\n");
    let dir = root.join("envs/prod");
    config(&dir, "exclude-newer = 2026-12-05\n");
    write(&dir, ".terraform.lock.hcl", &version_only(NULL, "3.3.0"));
    let reg = terraform_mock();
    let r = run(&dir, &reg, &["check"]);
    assert_eq!(r.code, 0, "{}{}", r.stdout, r.stderr);
    // macOS では一時ディレクトリが /private/var に解決されるので、末尾で比べる
    assert!(
        r.stdout.contains("tf_parent/.terraform-version)"),
        "{}",
        r.stdout
    );

    // 近い方のファイルが優先される
    write(&dir, ".terraform-version", "1.17.4\n");
    assert_eq!(run(&dir, &reg, &["check"]).code, 1);
}

#[test]
fn check_treats_terraform_released_exactly_at_the_cutoff_as_too_new() {
    let dir = terraform_dir("tf_boundary", Some("1.17.3\n"));
    let reg = terraform_mock();
    let r = run(
        &dir,
        &reg,
        &["check", "--exclude-newer", "2026-12-02T13:43:53.934Z"],
    );
    assert_eq!(r.code, 1, "{}", r.stdout);
    let r = run(
        &dir,
        &reg,
        &["check", "--exclude-newer", "2026-12-02T13:43:53.935Z"],
    );
    assert_eq!(r.code, 0, "{}", r.stdout);
}

#[test]
fn guidance_picks_the_highest_version_satisfying_required_version_across_all_pages() {
    let reg = terraform_mock();
    let cases = [
        // 1.16.7 は 1.17.0 より後に出たバックポート
        (
            "~> 1.16.0",
            "2026-12-05",
            "Newest allowed Terraform release satisfying required_version: 1.16.7\n",
        ),
        (
            "~> 1.16.0",
            "2026-10-22",
            "Newest allowed Terraform release satisfying required_version: 1.16.6\n",
        ),
        // 1.0.9 は2ページ目にしかない
        (
            "< 1.0.10",
            "2026-12-05",
            "Newest allowed Terraform release satisfying required_version: 1.0.9\n",
        ),
        // 1ページ目にも候補（1.0.29）があるが、最大は2ページ目の 1.15.0
        (
            "< 1.16",
            "2026-12-05",
            "Newest allowed Terraform release satisfying required_version: 1.15.0\n",
        ),
        (
            "> 9.0",
            "2026-12-05",
            "No Terraform release before the cutoff satisfies required_version [\"> 9.0\"].",
        ),
    ];
    for (i, (required, cutoff, want)) in cases.into_iter().enumerate() {
        let dir = terraform_dir(&format!("tf_guidance_{i}"), Some("latest\n"));
        write(
            &dir,
            "versions.tf",
            &format!("terraform {{\n  required_version = {required:?}\n}}\n"),
        );
        let r = run(&dir, &reg, &["check", "--exclude-newer", cutoff]);
        assert_eq!(r.code, 1, "{required} {cutoff}");
        assert!(r.stderr.contains(want), "{required} {cutoff}: {}", r.stderr);
    }
}

#[test]
fn guidance_combines_required_version_of_child_modules() {
    let dir = terraform_dir("tf_guidance_modules", Some("latest\n"));
    write(
        &dir,
        "versions.tf",
        "terraform {\n  required_version = \">= 1.16\"\n}\n",
    );
    write(
        &dir,
        "modules/child/main.tf",
        "terraform {\n  required_version = \"< 1.17\"\n}\n",
    );
    write(
        &dir,
        ".terraform/modules/modules.json",
        r#"{"Modules":[{"Key":"child","Source":"./modules/child","Dir":"modules/child"}]}"#,
    );
    let r = run(&dir, &terraform_mock(), &["check"]);
    assert_eq!(r.code, 1);
    assert!(
        r.stderr.contains("satisfying required_version: 1.16.7\n"),
        "{}",
        r.stderr
    );
}

#[test]
fn check_reports_terraform_and_provider_violations_together() {
    let dir = terraform_dir("tf_and_providers", Some("1.17.4\n"));
    write(&dir, ".terraform.lock.hcl", &version_only(NULL, "3.3.2"));
    let r = run(
        &dir,
        &terraform_mock(),
        &["check", "--exclude-newer", "2026-06-01"],
    );
    assert_eq!(r.code, 1);
    assert!(
        r.stdout.contains("TOO NEW  terraform 1.17.4"),
        "{}",
        r.stdout
    );
    assert!(
        r.stdout.contains(&format!("TOO NEW  {NULL} 3.3.2")),
        "{}",
        r.stdout
    );
}

#[test]
fn check_skips_terraform_when_excluded_without_contacting_the_releases_api() {
    let dir = terraform_dir("tf_excluded", None);
    config(
        &dir,
        "exclude-newer = 2026-12-05\nexclude = [\"terraform\"]\n",
    );
    let r = run(
        &dir,
        &registry(&[("hashicorp/null", real_null_json())]),
        &["check"],
    );
    assert_eq!(r.code, 0, "{}{}", r.stdout, r.stderr);
    assert!(r.stdout.contains("skip     terraform\n"), "{}", r.stdout);
}

#[test]
fn check_fails_with_exit_code_2_when_the_pinned_terraform_does_not_exist() {
    let dir = terraform_dir("tf_missing_release", Some("1.99.0\n"));
    let r = run(&dir, &terraform_mock(), &["check"]);
    assert_eq!(r.code, 2);
    assert!(
        r.stderr.contains("looking up Terraform 1.99.0"),
        "{}",
        r.stderr
    );
    assert!(r.stderr.contains("404"), "{}", r.stderr);
}

#[test]
fn check_fails_instead_of_looping_when_the_releases_api_does_not_page() {
    let dir = terraform_dir("tf_no_paging", Some("latest\n"));
    // after を無視して毎回同じページを返す壊れた API
    let reg = serve(|path| {
        if path.starts_with("/v1/releases/terraform?") {
            Some(r#"[{"version":"1.17.3","timestamp_created":"2026-12-02T13:43:53.934Z"}]"#.into())
        } else {
            None
        }
    });
    let r = run(&dir, &reg, &["check"]);
    assert_eq!(r.code, 2);
    assert!(r.stderr.contains("did not page past"), "{}", r.stderr);
}

#[test]
fn lock_ignores_terraform_itself() {
    let dir = workdir("tf_lock_ignores");
    config(&dir, "exclude-newer = 2026-12-05\n");
    write(&dir, "main.tf", AWS_AND_NULL_TF);
    write(&dir, ".terraform-version", "latest\n");
    let r = run(&dir, &full_registry(), &["lock"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(!r.stdout.contains("UNPINNED"), "{}", r.stdout);
    assert!(!r.stderr.contains("Terraform itself"), "{}", r.stderr);
}

// ---------------------------------------------------------------- requests to HashiCorp

/// Request paths in the order received; asserts that each one identifies this tool.
fn paths(requests: &Requests) -> Vec<String> {
    let requests = requests.lock().unwrap();
    for (path, user_agent) in requests.iter() {
        assert!(user_agent.starts_with("tfmin/"), "{path}: {user_agent:?}");
    }
    requests.iter().map(|(path, _)| path.clone()).collect()
}

fn terraform_refs(releases: &[(String, String)]) -> Vec<(&str, &str)> {
    releases
        .iter()
        .map(|(v, at)| (v.as_str(), at.as_str()))
        .collect()
}

#[test]
fn check_sends_one_request_per_provider_and_one_for_terraform() {
    let dir = workdir("requests_check");
    config(&dir, "exclude-newer = 2026-12-05\n");
    write(&dir, ".terraform.lock.hcl", &real_lock_file());
    write(&dir, ".terraform-version", "1.17.3\n");
    let releases = terraform_releases();
    let (reg, requests) = mock_recording(
        &[
            ("hashicorp/local", local_json()),
            ("hashicorp/null", real_null_json()),
            ("hashicorp/random", random_json()),
        ],
        &terraform_refs(&releases),
    );
    let r = run(&dir, &reg, &["check"]);
    assert_eq!(r.code, 0, "{}{}", r.stdout, r.stderr);
    assert_eq!(
        paths(&requests),
        [
            "/v1/releases/terraform/1.17.3",
            "/v2/providers/hashicorp/local?include=provider-versions",
            "/v2/providers/hashicorp/null?include=provider-versions",
            "/v2/providers/hashicorp/random?include=provider-versions",
        ]
    );
}

#[test]
fn guidance_reads_each_page_of_the_releases_api_once() {
    let dir = terraform_dir("requests_guidance", Some("latest\n"));
    let releases = terraform_releases();
    let (reg, requests) = mock_recording(
        &[("hashicorp/null", real_null_json())],
        &terraform_refs(&releases),
    );
    let r = run(&dir, &reg, &["check"]);
    assert_eq!(r.code, 1, "{}{}", r.stdout, r.stderr);
    // 基準日前の36件は20件と16件の2ページで、空の3ページ目で終わりと分かる
    let pages: Vec<_> = paths(&requests)
        .into_iter()
        .filter(|p| p.starts_with("/v1/releases/terraform?"))
        .collect();
    assert_eq!(
        pages,
        [
            "/v1/releases/terraform?limit=20&after=2026-12-05T00:00:00.000Z",
            "/v1/releases/terraform?limit=20&after=2021-01-16T00:00:00.000Z",
            "/v1/releases/terraform?limit=20&after=2020-06-01T00:00:00.000Z",
        ]
    );
}

#[test]
fn lock_requests_each_provider_once_even_when_several_modules_require_it() {
    let dir = workdir("requests_lock");
    config(&dir, "exclude-newer = 2026-12-05\n");
    write(&dir, "main.tf", AWS_AND_NULL_TF);
    write(&dir, "modules/child/main.tf", AWS_AND_NULL_TF);
    let manifest = r#"{"Modules":[{"Key":"","Source":"","Dir":"."},{"Key":"child","Source":"./modules/child","Dir":"modules/child"}]}"#;
    write(&dir, ".terraform/modules/modules.json", manifest);
    let (reg, requests) = mock_recording(
        &[
            ("hashicorp/aws", aws_json()),
            ("hashicorp/null", real_null_json()),
        ],
        &[],
    );
    let r = run(&dir, &reg, &["lock"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert_eq!(
        paths(&requests),
        [
            "/v2/providers/hashicorp/aws?include=provider-versions",
            "/v2/providers/hashicorp/null?include=provider-versions",
        ]
    );
}

// ---------------------------------------------------------------- global config

const CONFIG_FILE: &str = ".tfmin.toml";

/// `root/home/.tfmin.toml` holding `global`, and a project with an allowed provider
/// outside that home.
fn global_setup(name: &str, global: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let root = workdir(name);
    let home = root.join("home");
    config(&home, global);
    let dir = root.join("project");
    write(&dir, ".terraform.lock.hcl", &version_only(NULL, "3.3.0"));
    (home, dir)
}

fn config_lines(stdout: &str) -> Vec<&str> {
    stdout
        .lines()
        .filter(|l| l.starts_with("config: "))
        .collect()
}

#[test]
fn global_config_applies_when_the_project_has_none() {
    let (home, dir) = global_setup(
        "global_only",
        "exclude-newer = 2026-06-01\nexclude = [\"terraform\"]\n",
    );
    let r = run_with_home(&dir, &full_registry(), &["check"], &home);
    assert_eq!(r.code, 0, "{}{}", r.stdout, r.stderr);
    assert_eq!(
        config_lines(&r.stdout),
        [format!("config: {}", home.join(CONFIG_FILE).display())]
    );
    assert!(
        r.stdout.contains("cutoff: 2026-06-01T00:00:00Z"),
        "{}",
        r.stdout
    );
    assert!(r.stdout.contains("skip     terraform"), "{}", r.stdout);
}

#[test]
fn project_config_overrides_the_global_one_key_by_key() {
    let (home, dir) = global_setup(
        "global_merge",
        "exclude-newer = 2020-01-01\nexclude = [\"terraform\"]\n",
    );
    // exclude-newer はプロジェクトの値、書かれていない exclude はグローバルの値を使う
    config(&dir, "exclude-newer = 2026-06-01\n");
    let r = run_with_home(&dir, &full_registry(), &["check"], &home);
    assert_eq!(r.code, 0, "{}{}", r.stdout, r.stderr);
    assert!(
        r.stdout.contains("cutoff: 2026-06-01T00:00:00Z"),
        "{}",
        r.stdout
    );
    assert!(r.stdout.contains("skip     terraform"), "{}", r.stdout);
    let lines = config_lines(&r.stdout);
    assert_eq!(lines.len(), 2, "{}", r.stdout);
    assert!(
        lines[0].ends_with(&format!("project/{CONFIG_FILE}")),
        "{lines:?}"
    );
    assert!(
        lines[1].ends_with(&format!("home/{CONFIG_FILE}")),
        "{lines:?}"
    );

    // exclude はリストごと置き換わり、グローバルの "terraform" は引き継がない
    config(&dir, "exclude-newer = 2026-06-01\nexclude = []\n");
    let r = run_with_home(&dir, &full_registry(), &["check"], &home);
    assert_eq!(r.code, 1, "{}{}", r.stdout, r.stderr);
    assert!(r.stdout.contains("UNPINNED terraform"), "{}", r.stdout);
}

#[test]
fn global_config_found_from_a_project_under_home_is_read_once() {
    let root = workdir("global_under_home");
    let home = root.join("home");
    config(
        &home,
        "exclude-newer = 2026-06-01\nexclude = [\"terraform\"]\n",
    );
    let dir = home.join("src/infra");
    write(&dir, ".terraform.lock.hcl", &version_only(NULL, "3.3.0"));
    let r = run_with_home(&dir, &full_registry(), &["check"], &home);
    assert_eq!(r.code, 0, "{}{}", r.stdout, r.stderr);
    // macOS では /var と /private/var のように表記が違っても同じファイルと判定する
    let lines = config_lines(&r.stdout);
    assert_eq!(lines.len(), 1, "{}", r.stdout);
    assert!(
        lines[0].ends_with(&format!("home/{CONFIG_FILE}")),
        "{lines:?}"
    );
}

#[test]
fn config_flag_ignores_the_global_config() {
    let (home, dir) = global_setup("global_config_flag", "min-release-age = \"36500d\"\n");
    write(
        &dir,
        "custom.toml",
        "exclude-newer = 2026-06-01\nexclude = [\"terraform\"]\n",
    );
    // 100年前を基準にするグローバル設定が混ざると、null 3.3.0 が新しすぎて失敗する
    let args = ["check", "--config", "custom.toml"];
    let r = run_with_home(&dir, &full_registry(), &args, &home);
    assert_eq!(r.code, 0, "{}{}", r.stdout, r.stderr);
    assert_eq!(config_lines(&r.stdout), ["config: custom.toml"]);
    // --config がなければグローバル設定が効く（前提の確認）
    let r = run_with_home(&dir, &full_registry(), &["check"], &home);
    assert_eq!(r.code, 1, "{}{}", r.stdout, r.stderr);
}

#[test]
fn a_broken_global_config_is_an_error() {
    let (home, dir) = global_setup("global_broken", "min-release-age = 7\n");
    let r = run_with_home(&dir, &full_registry(), &["check"], &home);
    assert_eq!(r.code, 2);
    let path = home.join(CONFIG_FILE).display().to_string();
    assert!(r.stderr.contains(&path), "{}", r.stderr);
}

#[test]
fn global_settings_the_project_does_not_set_still_apply() {
    // グローバルの min-release-age（100年）とプロジェクトの exclude-newer は別のキーなので両方効き、厳しい方になる
    let (home, dir) = global_setup("global_combined", "min-release-age = \"36500d\"\n");
    config(
        &dir,
        "exclude-newer = 2026-06-01\nexclude = [\"terraform\"]\n",
    );
    let r = run_with_home(&dir, &full_registry(), &["check"], &home);
    assert_eq!(r.code, 1, "{}{}", r.stdout, r.stderr);
    assert!(
        r.stdout.contains(&format!("TOO NEW  {NULL} 3.3.0")),
        "{}",
        r.stdout
    );
}

// ---------------------------------------------------------------- untrusted repository content

#[test]
fn lock_rejects_a_provider_source_that_would_inject_into_the_registry_url() {
    let dir = workdir("invalid_addr_tf");
    config(&dir, "exclude-newer = 2026-12-05\n");
    write(
        &dir,
        "main.tf",
        "terraform {\n  required_providers {\n    aws = { source = \"hashicorp/aws?include=provider-versions&x=$(id)\" }\n  }\n}\n",
    );
    let (reg, requests) = mock_recording(&[("hashicorp/aws", aws_json())], &[]);
    let r = run(&dir, &reg, &["lock"]);
    assert_eq!(r.code, 2, "{}{}", r.stdout, r.stderr);
    assert!(
        r.stderr.contains("invalid provider address"),
        "{}",
        r.stderr
    );
    assert!(requests.lock().unwrap().is_empty());
    assert!(!dir.join(".terraform.lock.hcl").exists());
}

#[test]
fn check_rejects_invalid_provider_addresses_in_the_lock_file_without_echoing_control_characters() {
    let cases = [
        "registry.terraform.io/hashicorp/aws?include=provider-versions",
        // HCL の \u001b はエスケープ文字（端末の表示を書き換えられる）
        "registry.terraform.io/hashicorp/\\u001b[2J",
    ];
    for (i, addr) in cases.into_iter().enumerate() {
        let dir = workdir(&format!("invalid_addr_lock_{i}"));
        config(
            &dir,
            "exclude-newer = 2026-12-05\nexclude = [\"terraform\"]\n",
        );
        write(&dir, ".terraform.lock.hcl", &version_only(addr, "6.74.0"));
        let (reg, requests) = mock_recording(&[("hashicorp/aws", aws_json())], &[]);
        let r = run(&dir, &reg, &["check"]);
        assert_eq!(r.code, 2, "{addr}: {}{}", r.stdout, r.stderr);
        assert!(
            r.stderr.contains("invalid provider address"),
            "{}",
            r.stderr
        );
        assert!(!r.stderr.contains('\u{1b}') && !r.stdout.contains('\u{1b}'));
        assert!(requests.lock().unwrap().is_empty());
    }
}

#[test]
fn lock_replaces_a_symlinked_lock_file_instead_of_writing_through_it() {
    let dir = workdir("lock_symlink");
    config(&dir, "exclude-newer = 2026-12-05\n");
    write(&dir, "main.tf", AWS_AND_NULL_TF);
    // 悪意のあるリポジトリが、まだ存在しないシェルの起動ファイルを指すリンクを置いた想定
    let target = dir.join("home/.zshenv");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&target, dir.join(".terraform.lock.hcl")).unwrap();
    let r = run(&dir, &full_registry(), &["lock"]);
    assert_eq!(r.code, 0, "{}{}", r.stdout, r.stderr);
    assert!(!target.exists(), "wrote through the symlink");
    let meta = std::fs::symlink_metadata(dir.join(".terraform.lock.hcl")).unwrap();
    assert!(meta.file_type().is_file());
    assert!(read(&dir, ".terraform.lock.hcl").contains(&version_only(AWS, "6.75.0")));
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".tfmin-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}
