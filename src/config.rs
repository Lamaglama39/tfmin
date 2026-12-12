use anyhow::{Context, Result, bail};
use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use serde::Deserialize;
use std::path::{Path, PathBuf};

pub const FILE_NAME: &str = ".tfmin.toml";

/// Contents of `.tfmin.toml`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Config {
    /// Minimum age of a release, e.g. `"7d"`.
    pub min_release_age: Option<String>,
    /// Releases published at or after this date/time are rejected.
    // TOMLでは日付をクォートなしで書けるため、文字列と日付型の両方を受け付ける
    pub exclude_newer: Option<toml::Value>,
    /// Provider addresses that are not checked.
    pub exclude: Option<Vec<String>>,
}

impl Config {
    /// Loads `explicit` alone, or the first `FILE_NAME` found in `dir` or its ancestors layered key by
    /// key over the global `~/FILE_NAME`. Also returns the files used, highest precedence first.
    pub fn load(explicit: Option<&Path>, dir: &Path) -> Result<(Self, Vec<PathBuf>)> {
        let paths: Vec<PathBuf> = match explicit {
            Some(p) => vec![p.to_path_buf()],
            None => {
                let global = std::env::home_dir()
                    .map(|h| h.join(FILE_NAME))
                    .filter(|p| p.is_file());
                // ホーム配下のプロジェクトでは、親をたどるとグローバル設定そのものが見つかるので二重に読まない
                let same = |p: &PathBuf| {
                    global.as_ref().and_then(|g| g.canonicalize().ok()) == p.canonicalize().ok()
                };
                let project = find_up(dir, FILE_NAME).filter(|p| !same(p));
                project.into_iter().chain(global).collect()
            }
        };
        let mut cfg = Self::default();
        for path in paths.iter().rev() {
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("reading {}", path.display()))?;
            let top: Self =
                toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
            cfg = Self {
                min_release_age: top.min_release_age.or(cfg.min_release_age),
                exclude_newer: top.exclude_newer.or(cfg.exclude_newer),
                exclude: top.exclude.or(cfg.exclude),
            };
        }
        Ok((cfg, paths))
    }

    /// Returns the instant before which a release must have been published.
    /// When both settings are present, the earlier (stricter) one wins.
    pub fn cutoff(&self, now: Timestamp) -> Result<Timestamp> {
        let by_age = self
            .min_release_age
            .as_deref()
            .map(|s| {
                parse_age(s).and_then(|d| {
                    now.checked_sub(d)
                        .with_context(|| format!("min-release-age {s:?} is too large"))
                })
            })
            .transpose()?;
        let by_date = self
            .exclude_newer
            .as_ref()
            .map(|v| match v {
                toml::Value::String(s) => parse_date(s),
                toml::Value::Datetime(d) => parse_date(&d.to_string()),
                other => bail!("exclude-newer must be a date, got {other}"),
            })
            .transpose()?;
        match (by_age, by_date) {
            (Some(a), Some(b)) => Ok(a.min(b)),
            (Some(c), None) | (None, Some(c)) => Ok(c),
            (None, None) => bail!(
                "neither min-release-age nor exclude-newer is set (use {FILE_NAME} or the CLI flags)"
            ),
        }
    }
}

/// Returns the first `name` found in `dir` or its ancestors.
pub fn find_up(dir: &Path, name: &str) -> Option<PathBuf> {
    let dir = std::path::absolute(dir).ok()?;
    dir.ancestors().map(|d| d.join(name)).find(|p| p.is_file())
}

/// Parses `"7d"`, `"12h"`, `"2w"` etc. A bare number means days.
pub fn parse_age(s: &str) -> Result<SignedDuration> {
    let s = s.trim();
    let split = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let n: i64 = num
        .parse()
        .with_context(|| format!("invalid min-release-age {s:?}"))?;
    let unit_secs: i64 = match unit.trim() {
        "s" => 1,
        "m" => 60,
        "h" => 3_600,
        "" | "d" => 86_400,
        "w" => 604_800,
        _ => bail!("invalid min-release-age {s:?} (use s, m, h, d or w)"),
    };
    // 大きすぎる値でオーバーフローしないよう、checked_mul でエラーにする
    let secs = n
        .checked_mul(unit_secs)
        .with_context(|| format!("min-release-age {s:?} is too large"))?;
    Ok(SignedDuration::from_secs(secs))
}

/// Parses an RFC 3339 timestamp or a `YYYY-MM-DD` date (midnight UTC).
pub fn parse_date(s: &str) -> Result<Timestamp> {
    if let Ok(t) = s.parse::<Timestamp>() {
        return Ok(t);
    }
    let d = jiff::fmt::strtime::parse("%Y-%m-%d", s)
        .and_then(|t| t.to_date())
        .with_context(|| format!("invalid exclude-newer {s:?} (use YYYY-MM-DD or RFC 3339)"))?;
    Ok(d.to_zoned_datetime(TimeZone::UTC)?.timestamp())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> Timestamp {
        parse_date(s).unwrap()
    }

    #[test]
    fn age_accepts_every_unit_and_bare_days() {
        let cases = [
            ("30s", SignedDuration::from_secs(30)),
            ("15m", SignedDuration::from_mins(15)),
            ("12h", SignedDuration::from_hours(12)),
            ("7d", SignedDuration::from_hours(7 * 24)),
            ("3", SignedDuration::from_hours(3 * 24)),
            ("2w", SignedDuration::from_hours(14 * 24)),
            ("0d", SignedDuration::ZERO),
            (" 7d ", SignedDuration::from_hours(7 * 24)),
        ];
        for (input, want) in cases {
            assert_eq!(parse_age(input).unwrap(), want, "{input:?}");
        }
    }

    #[test]
    fn age_rejects_invalid_input() {
        for input in ["", "d", "7 days", "7y", "-1d", "1.5d", "7dd"] {
            assert!(parse_age(input).is_err(), "{input:?} should be rejected");
        }
    }

    #[test]
    fn age_overflow_is_an_error_not_a_panic() {
        // 秒数が i64 に収まらない値は parse_age で、日時の範囲を外れる値は cutoff でエラーにする
        assert!(parse_age("99999999999999999999d").is_err());
        assert!(parse_age("99999999999999999w").is_err());
        for age in ["106751991167d", "9999999999999w", "4500000d"] {
            let cfg = Config {
                min_release_age: Some(age.into()),
                ..Config::default()
            };
            let err = cfg.cutoff(at("2026-12-08")).unwrap_err().to_string();
            assert!(err.contains("too large"), "{age}: {err}");
        }
    }

    #[test]
    fn date_accepts_plain_dates_and_rfc3339() {
        assert_eq!(at("2026-12-05").to_string(), "2026-12-05T00:00:00Z");
        assert_eq!(
            at("2026-12-05T09:00:00+09:00"),
            at("2026-12-05T00:00:00Z"),
            "offsets are converted to UTC"
        );
    }

    #[test]
    fn date_rejects_invalid_input() {
        for input in [
            "2026-13-01",
            "2026/12/05",
            "2026-12-05T00:00:00",
            "yesterday",
            "",
        ] {
            assert!(parse_date(input).is_err(), "{input:?} should be rejected");
        }
    }

    #[test]
    fn cutoff_from_min_release_age_is_relative_to_now() {
        let cfg: Config = toml::from_str("min-release-age = \"7d\"").unwrap();
        assert_eq!(cfg.cutoff(at("2026-12-08")).unwrap(), at("2026-12-01"));
    }

    #[test]
    fn cutoff_accepts_quoted_and_unquoted_toml_dates() {
        let now = at("2026-12-08");
        for text in [
            "exclude-newer = \"2026-12-05\"",
            "exclude-newer = 2026-12-05",
            "exclude-newer = 2026-12-05T00:00:00Z",
            "exclude-newer = 2026-12-05T09:00:00+09:00",
        ] {
            let cfg: Config = toml::from_str(text).unwrap();
            assert_eq!(cfg.cutoff(now).unwrap(), at("2026-12-05"), "{text}");
        }
    }

    #[test]
    fn cutoff_rejects_toml_values_that_are_not_utc_dates() {
        let now = at("2026-12-08");
        for text in [
            "exclude-newer = 20261205",
            "exclude-newer = 2026-12-05T00:00:00",
        ] {
            let cfg: Config = toml::from_str(text).unwrap();
            assert!(cfg.cutoff(now).is_err(), "{text}");
        }
    }

    #[test]
    fn cutoff_takes_the_stricter_of_both_settings() {
        let now = at("2026-12-08");
        let cfg: Config =
            toml::from_str("min-release-age = \"1d\"\nexclude-newer = 2026-12-05").unwrap();
        assert_eq!(
            cfg.cutoff(now).unwrap(),
            at("2026-12-05"),
            "date is stricter"
        );
        let cfg: Config =
            toml::from_str("min-release-age = \"7d\"\nexclude-newer = 2026-12-05").unwrap();
        assert_eq!(
            cfg.cutoff(now).unwrap(),
            at("2026-12-01"),
            "age is stricter"
        );
    }

    #[test]
    fn cutoff_requires_at_least_one_setting() {
        assert!(Config::default().cutoff(at("2026-12-08")).is_err());
    }

    #[test]
    fn config_rejects_unknown_keys_and_wrong_types() {
        assert!(toml::from_str::<Config>("minimum-release-age = \"7d\"").is_err());
        assert!(toml::from_str::<Config>("min-release-age = 7").is_err());
        assert!(toml::from_str::<Config>("exclude = \"hashicorp/aws\"").is_err());
    }

    #[test]
    fn exclude_distinguishes_unset_from_empty() {
        let cfg: Config = toml::from_str("min-release-age = \"7d\"").unwrap();
        assert_eq!(cfg.exclude, None);
        let cfg: Config = toml::from_str("exclude = []").unwrap();
        assert_eq!(cfg.exclude, Some(vec![]));
    }
}
