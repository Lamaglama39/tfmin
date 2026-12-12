use anyhow::{Context, Result, bail};
use chrono::{DateTime, Duration, NaiveDate, Utc};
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
    pub fn cutoff(&self, now: DateTime<Utc>) -> Result<DateTime<Utc>> {
        let by_age = self
            .min_release_age
            .as_deref()
            .map(|s| {
                parse_age(s).and_then(|d| {
                    now.checked_sub_signed(d)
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
pub fn parse_age(s: &str) -> Result<Duration> {
    let s = s.trim();
    let split = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let n: i64 = num
        .parse()
        .with_context(|| format!("invalid min-release-age {s:?}"))?;
    // 大きすぎる値で chrono がパニックしないよう、try_* でエラーにする
    let d = match unit.trim() {
        "s" => Duration::try_seconds(n),
        "m" => Duration::try_minutes(n),
        "h" => Duration::try_hours(n),
        "" | "d" => Duration::try_days(n),
        "w" => Duration::try_weeks(n),
        _ => bail!("invalid min-release-age {s:?} (use s, m, h, d or w)"),
    };
    d.with_context(|| format!("min-release-age {s:?} is too large"))
}

/// Parses an RFC 3339 timestamp or a `YYYY-MM-DD` date (midnight UTC).
pub fn parse_date(s: &str) -> Result<DateTime<Utc>> {
    if let Ok(d) = DateTime::parse_from_rfc3339(s) {
        return Ok(d.to_utc());
    }
    let d = NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .with_context(|| format!("invalid exclude-newer {s:?} (use YYYY-MM-DD or RFC 3339)"))?;
    Ok(d.and_hms_opt(0, 0, 0).unwrap().and_utc())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Utc> {
        parse_date(s).unwrap()
    }

    #[test]
    fn age_accepts_every_unit_and_bare_days() {
        let cases = [
            ("30s", Duration::seconds(30)),
            ("15m", Duration::minutes(15)),
            ("12h", Duration::hours(12)),
            ("7d", Duration::days(7)),
            ("3", Duration::days(3)),
            ("2w", Duration::weeks(2)),
            ("0d", Duration::zero()),
            (" 7d ", Duration::days(7)),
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
        assert!(parse_age("99999999999999999999d").is_err());
        assert!(parse_age("9999999999999w").is_err());
        let cfg = Config {
            min_release_age: Some("106751991167d".into()),
            ..Config::default()
        };
        assert!(cfg.cutoff(at("2026-12-08")).is_err());
    }

    #[test]
    fn date_accepts_plain_dates_and_rfc3339() {
        assert_eq!(at("2026-12-05").to_rfc3339(), "2026-12-05T00:00:00+00:00");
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
