//! Helpers shared by the integration tests: a mock Terraform Registry and a way to run the binary.

#![allow(dead_code)]

use chrono::{DateTime, SecondsFormat, Utc};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

/// A Terraform Registry v2 response body listing `(version, published-at)` pairs.
pub fn provider_json(releases: &[(&str, &str)]) -> String {
    let included: Vec<_> = releases
        .iter()
        .enumerate()
        .map(|(i, (v, published))| {
            serde_json::json!({
                "type": "provider-versions",
                "id": i.to_string(),
                "attributes": {"version": v, "published-at": published, "tag": format!("v{v}")},
            })
        })
        .collect();
    serde_json::json!({"data": {"type": "providers", "id": "1"}, "included": included}).to_string()
}

/// The real registry response for `hashicorp/null`, recorded on 2026-12-08.
/// Newest releases: 3.2.4-alpha.2 (2025-03-27), 3.2.4 (2025-04-22), 3.3.0 (2026-05-13T08:16:04Z),
/// 3.3.1 (2026-08-14), 3.3.2 (2026-09-10).
pub fn real_null_json() -> String {
    std::fs::read_to_string(fixture("registry-hashicorp-null.json")).unwrap()
}

/// A lock file written by `terraform init` for local 2.9.0, null 3.3.0 and random 3.8.1.
pub fn real_lock_file() -> String {
    std::fs::read_to_string(fixture("terraform.lock.hcl")).unwrap()
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// Starts a mock Terraform Registry on localhost and returns its base URL.
/// `providers` maps `namespace/type` to a response body; anything else gets a 404.
pub fn registry(providers: &[(&str, String)]) -> String {
    mock(providers, &[])
}

/// Starts a mock of both the Terraform Registry and the HashiCorp Releases API.
/// `terraform` lists Terraform releases as `(version, timestamp_created)`.
pub fn mock(providers: &[(&str, String)], terraform: &[(&str, &str)]) -> String {
    mock_recording(providers, terraform).0
}

/// Like [`mock`], and also returns the requests it receives.
pub fn mock_recording(
    providers: &[(&str, String)],
    terraform: &[(&str, &str)],
) -> (String, Requests) {
    let routes: HashMap<String, String> = providers
        .iter()
        .map(|(p, body)| {
            (
                format!("/v2/providers/{p}?include=provider-versions"),
                body.clone(),
            )
        })
        .collect();
    let mut tf: Vec<(String, DateTime<Utc>)> = terraform
        .iter()
        .map(|(v, at)| (v.to_string(), at.parse().unwrap()))
        .collect();
    tf.sort_by_key(|(_, at)| std::cmp::Reverse(*at));
    serve_recording(move |path| {
        if let Some(body) = routes.get(path) {
            return Some(body.clone());
        }
        let json = |(v, at): &(String, DateTime<Utc>)| {
            serde_json::json!({
                "name": "terraform",
                "version": v,
                "is_prerelease": v.contains('-'),
                "timestamp_created": at.to_rfc3339_opts(SecondsFormat::Millis, true),
            })
        };
        // Releases API と同じく、作成日時の新しい順に after より前のものを最大 limit 件返す
        if let Some(query) = path.strip_prefix("/v1/releases/terraform?") {
            let param = |k: &str| {
                query
                    .split('&')
                    .find_map(|kv| kv.strip_prefix(&format!("{k}=")))
            };
            let after: DateTime<Utc> = param("after").unwrap().parse().unwrap();
            let limit: usize = param("limit").unwrap().parse().unwrap();
            assert!(limit <= 20, "the real API rejects limit > 20");
            let page: Vec<_> = tf
                .iter()
                .filter(|(_, at)| *at < after)
                .take(limit)
                .map(json)
                .collect();
            return Some(serde_json::Value::Array(page).to_string());
        }
        let v = path.strip_prefix("/v1/releases/terraform/")?;
        tf.iter()
            .find(|(tv, _)| tv == v)
            .map(|r| json(r).to_string())
    })
}

/// Requests received by a mock server, as `(path with query, User-Agent)`.
pub type Requests = Arc<Mutex<Vec<(String, String)>>>;

/// Starts an HTTP server on localhost. `handler` maps a request path (with query) to a JSON body;
/// `None` becomes a 404.
pub fn serve(handler: impl Fn(&str) -> Option<String> + Send + 'static) -> String {
    serve_recording(handler).0
}

/// Like [`serve`], and also returns the requests it receives.
pub fn serve_recording(
    handler: impl Fn(&str) -> Option<String> + Send + 'static,
) -> (String, Requests) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let requests = Requests::default();
    let log = requests.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request = String::new();
            if reader.read_line(&mut request).is_err() {
                continue;
            }
            let mut header = String::new();
            let mut user_agent = String::new();
            while reader.read_line(&mut header).unwrap_or(0) > 2 {
                if let Some((name, value)) = header.split_once(':')
                    && name.eq_ignore_ascii_case("user-agent")
                {
                    user_agent = value.trim().to_string();
                }
                header.clear();
            }
            let path = request.split_whitespace().nth(1).unwrap_or_default();
            log.lock().unwrap().push((path.to_string(), user_agent));
            let (status, body) = match handler(path) {
                Some(body) => ("200 OK", body),
                None => ("404 Not Found", r#"{"errors":["Not Found"]}"#.to_string()),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (url, requests)
}

/// Creates an empty directory for one test, outside the repository so no config file leaks in.
pub fn workdir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("tfmin-tests").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Writes `content` to `dir/rel`, creating parent directories.
pub fn write(dir: &Path, rel: &str, content: &str) {
    let path = dir.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

pub fn read(dir: &Path, rel: &str) -> String {
    std::fs::read_to_string(dir.join(rel)).unwrap()
}

pub struct Run {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Runs the binary in `cwd` against the mock at `registry` (used for both APIs).
/// HOME points to a directory that does not exist, so a real `~/.tfmin.toml` is not read.
pub fn run(cwd: &Path, registry: &str, args: &[&str]) -> Run {
    let home = std::env::temp_dir().join("tfmin-tests/no-home");
    run_with_home(cwd, registry, args, &home)
}

/// Like [`run`], with HOME set to `home`.
pub fn run_with_home(cwd: &Path, registry: &str, args: &[&str], home: &Path) -> Run {
    let out = Command::new(env!("CARGO_BIN_EXE_tfmin"))
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env("TFMIN_REGISTRY_URL", registry)
        .env("TFMIN_RELEASES_URL", registry)
        .output()
        .unwrap();
    Run {
        code: out.status.code().unwrap(),
        stdout: String::from_utf8(out.stdout).unwrap(),
        stderr: String::from_utf8(out.stderr).unwrap(),
    }
}
