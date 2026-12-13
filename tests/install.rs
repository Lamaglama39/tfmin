//! Runs install.sh against a fake GitHub Releases tree on disk, served through `file://` URLs.

mod common;

use common::{workdir, write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn release_dir(root: &Path, release: &str) -> PathBuf {
    root.join("github/Lamaglama39/tfmin/releases").join(release)
}

/// Publishes `asset` and its `.sha256` under `release` (e.g. `latest/download`).
/// Like release.yml, the archive holds the license files next to the binary,
/// which is a script that prints `says`.
fn publish(root: &Path, release: &str, asset: &str, says: &str) {
    let build = root.join("build");
    write(&build, "tfmin", &format!("#!/bin/sh\necho {says}\n"));
    write(&build, "LICENSE", "MIT License\n");
    write(&build, "THIRD_PARTY_LICENSES.txt", "licenses\n");
    let dir = release_dir(root, release);
    std::fs::create_dir_all(&dir).unwrap();
    let tar = Command::new("tar")
        .current_dir(&dir)
        .args(["-czf", asset, "-C"])
        .arg(&build)
        .args(["LICENSE", "THIRD_PARTY_LICENSES.txt", "tfmin"])
        .status()
        .unwrap();
    assert!(tar.success());
    let sum = r#"(sha256sum "$1" 2>/dev/null || shasum -a 256 "$1") > "$1.sha256""#;
    let sum = Command::new("sh")
        .current_dir(&dir)
        .args(["-c", sum, "sh", asset])
        .status()
        .unwrap();
    assert!(sum.success());
}

/// Runs install.sh as if on `os`/`arch` (via a fake `uname`), with HOME at `root/home`
/// and `root/on-path` on PATH.
fn install(root: &Path, os: &str, arch: &str, env: &[(&str, &Path)]) -> Output {
    let fakebin = root.join("fakebin");
    write(
        &fakebin,
        "uname",
        &format!("#!/bin/sh\ncase $1 in -s) echo {os} ;; -m) echo {arch} ;; esac\n"),
    );
    std::fs::set_permissions(fakebin.join("uname"), PermissionsExt::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}:{}",
        fakebin.display(),
        root.join("on-path").display(),
        std::env::var("PATH").unwrap()
    );
    Command::new("sh")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("install.sh"))
        .env("PATH", path)
        .env("HOME", root.join("home"))
        .env(
            "TFMIN_GITHUB_URL",
            format!("file://{}", root.join("github").display()),
        )
        .env_remove("TFMIN_VERSION")
        .env_remove("TFMIN_INSTALL_DIR")
        .envs(env.iter().copied())
        .output()
        .unwrap()
}

fn stdout(out: &Output) -> String {
    String::from_utf8(out.stdout.clone()).unwrap()
}

fn stderr(out: &Output) -> String {
    String::from_utf8(out.stderr.clone()).unwrap()
}

/// Runs an installed binary and returns what it printed.
fn exec(bin: &Path) -> String {
    let out = Command::new(bin).output().unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

#[test]
fn installs_the_latest_release_for_each_platform() {
    let cases = [
        ("Linux", "x86_64", "x86_64-unknown-linux-musl"),
        ("Linux", "aarch64", "aarch64-unknown-linux-musl"),
        ("Darwin", "x86_64", "x86_64-apple-darwin"),
        ("Darwin", "arm64", "aarch64-apple-darwin"),
    ];
    for (os, arch, target) in cases {
        let root = workdir(&format!("install-{target}"));
        // Only the matching asset exists, so a wrong mapping fails the download.
        let asset = format!("tfmin-{target}.tar.gz");
        publish(&root, "latest/download", &asset, target);
        let out = install(&root, os, arch, &[]);
        assert!(out.status.success(), "{os} {arch}: {}", stderr(&out));
        let dir = root.join("home/.local/bin");
        assert_eq!(exec(&dir.join("tfmin")), target);
        let installed: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(
            installed,
            ["tfmin"],
            "only the binary goes into the install dir"
        );
        assert!(
            stdout(&out).contains(&format!("add {} to PATH", dir.display())),
            "{}",
            stdout(&out)
        );
    }
}

#[test]
fn installs_a_pinned_version_with_or_without_the_v_prefix() {
    for version in ["0.1.0", "v0.1.0"] {
        let root = workdir(&format!("install-pinned-{version}"));
        let asset = "tfmin-aarch64-unknown-linux-musl.tar.gz";
        publish(&root, "latest/download", asset, "latest");
        publish(&root, "download/v0.1.0", asset, "v0.1.0");
        let dir = root.join("on-path");
        let out = install(
            &root,
            "Linux",
            "aarch64",
            &[
                ("TFMIN_VERSION", Path::new(version)),
                ("TFMIN_INSTALL_DIR", &dir),
            ],
        );
        assert!(out.status.success(), "{version}: {}", stderr(&out));
        assert_eq!(exec(&dir.join("tfmin")), "v0.1.0");
        assert!(!stdout(&out).contains("PATH"), "{}", stdout(&out));
    }
}

#[test]
fn refuses_an_asset_whose_checksum_does_not_match() {
    let root = workdir("install-bad-checksum");
    let asset = "tfmin-aarch64-apple-darwin.tar.gz";
    publish(&root, "latest/download", asset, "tampered");
    write(
        &release_dir(&root, "latest/download"),
        &format!("{asset}.sha256"),
        &format!("{}  {asset}\n", "0".repeat(64)),
    );
    let out = install(&root, "Darwin", "arm64", &[]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains(&format!("checksum mismatch for {asset}")),
        "{}",
        stderr(&out)
    );
    assert!(!root.join("home/.local/bin/tfmin").exists());
}

#[test]
fn rejects_unsupported_platforms() {
    let cases = [
        ("FreeBSD", "amd64", "unsupported OS: FreeBSD"),
        ("Linux", "riscv64", "unsupported architecture: riscv64"),
    ];
    for (os, arch, want) in cases {
        let root = workdir(&format!("install-{os}-{arch}"));
        let out = install(&root, os, arch, &[]);
        assert_eq!(out.status.code(), Some(1), "{os} {arch}");
        assert!(stderr(&out).contains(want), "{}", stderr(&out));
    }
}

#[test]
fn fails_when_the_release_does_not_exist() {
    let root = workdir("install-missing");
    let out = install(
        &root,
        "Linux",
        "x86_64",
        &[("TFMIN_VERSION", Path::new("9.9.9"))],
    );
    assert!(!out.status.success());
    let url = "releases/download/v9.9.9/tfmin-x86_64-unknown-linux-musl.tar.gz";
    assert!(stdout(&out).contains(url), "{}", stdout(&out));
    assert!(!root.join("home/.local/bin/tfmin").exists());
}

#[test]
fn refuses_plain_http_without_connecting() {
    let root = workdir("install-http");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    // 接続されたら数えてすぐ閉じる（curl が応答待ちで止まらないように）
    let connections = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = connections.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            drop(stream);
        }
    });
    let out = install(
        &root,
        "Linux",
        "x86_64",
        &[("TFMIN_GITHUB_URL", Path::new(&url))],
    );
    assert!(!out.status.success());
    assert_eq!(
        connections.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "curl connected over plain http"
    );
    assert!(!root.join("home/.local/bin/tfmin").exists());
}
