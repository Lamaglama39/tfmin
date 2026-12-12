//! Fetches release dates of providers (Terraform Registry) and of Terraform itself
//! (HashiCorp Releases API).

use anyhow::{Context, Result, bail};
use chrono::{DateTime, SecondsFormat, Utc};
use semver::Version;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::sync::LazyLock;

pub struct Release {
    pub version: Version,
    pub published_at: DateTime<Utc>,
}

#[derive(Deserialize)]
struct Response {
    #[serde(default)]
    included: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    attributes: Attributes,
}

#[derive(Deserialize)]
struct Attributes {
    version: String,
    #[serde(rename = "published-at")]
    published_at: DateTime<Utc>,
}

/// Lists every release of `addr` (e.g. `registry.terraform.io/hashicorp/aws`).
pub fn releases(addr: &str) -> Result<Vec<Release>> {
    let Some(("registry.terraform.io", path)) = addr.split_once('/') else {
        bail!("{addr}: only registry.terraform.io is supported; add it to `exclude` to skip it");
    };
    let base = base_url("TFMIN_REGISTRY_URL", "https://registry.terraform.io");
    // v1 API には公開日がないので v2 API を使う
    let resp: Response = get_json(&format!(
        "{base}/v2/providers/{path}?include=provider-versions"
    ))?;
    Ok(resp
        .included
        .into_iter()
        // semver でないバージョンは Terraform も選べないので読み飛ばす
        .filter_map(|i| {
            Some(Release {
                version: Version::parse(&i.attributes.version).ok()?,
                published_at: i.attributes.published_at,
            })
        })
        .collect())
}

#[derive(Deserialize)]
struct TerraformRelease {
    version: String,
    timestamp_created: DateTime<Utc>,
}

/// Returns when Terraform `version` was released.
pub fn terraform_release(version: &Version) -> Result<DateTime<Utc>> {
    let base = releases_base();
    let r: TerraformRelease = get_json(&format!("{base}/v1/releases/terraform/{version}"))?;
    Ok(r.timestamp_created)
}

/// Lists every Terraform release created before `cutoff`.
pub fn terraform_releases_before(cutoff: DateTime<Utc>) -> Result<Vec<Release>> {
    let base = releases_base();
    let mut out = Vec::new();
    let mut after = cutoff;
    loop {
        // API は作成日時の新しい順に最大20件を返し、after は含まない。
        // バックポート（1.17.0 より後の 1.16.7 など）があるので、最大のバージョンを決めるには全件必要
        let at = after.to_rfc3339_opts(SecondsFormat::Millis, true);
        let page: Vec<TerraformRelease> =
            get_json(&format!("{base}/v1/releases/terraform?limit=20&after={at}"))?;
        let Some(last) = page.last() else {
            return Ok(out);
        };
        if last.timestamp_created >= after {
            bail!("the releases API did not page past {at}");
        }
        after = last.timestamp_created;
        out.extend(page.into_iter().filter_map(|r| {
            Some(Release {
                version: Version::parse(&r.version).ok()?,
                published_at: r.timestamp_created,
            })
        }));
    }
}

fn releases_base() -> String {
    base_url("TFMIN_RELEASES_URL", "https://api.releases.hashicorp.com")
}

// テストでモックサーバーに向けるため、接続先を環境変数で差し替えられるようにする
fn base_url(var: &str, default: &str) -> String {
    std::env::var(var).unwrap_or_else(|_| default.into())
}

// ureq::get は毎回 Agent を作り直して TCP/TLS 接続を張り直すので、1つを使い回して接続を再利用する。
// User-Agent は、HashiCorp 側でこのツールからのアクセスだと分かるようにする
static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    ureq::Agent::config_builder()
        .user_agent(concat!(
            "tfmin/",
            env!("CARGO_PKG_VERSION"),
            " (+https://github.com/Lamaglama39/tfmin)"
        ))
        // 応答しないサーバーで CI が止まり続けないようにする
        .timeout_global(Some(std::time::Duration::from_secs(30)))
        .build()
        .into()
});

fn get_json<T: DeserializeOwned>(url: &str) -> Result<T> {
    AGENT
        .get(url)
        .call()
        .and_then(|mut r| r.body_mut().read_json())
        .with_context(|| format!("fetching {url}"))
}
