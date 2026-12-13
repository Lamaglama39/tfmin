# Testing

```sh
cargo test                                  # unit + CLI tests, offline (about 1 s)
cargo test -- --ignored                     # differential tests against a real terraform (needs terraform and zip, offline)
python3 scripts/mutation-test.py            # checks that the tests catch every injected bug (a few minutes)
```

## Layout

| Where | Kind | What it uses |
| --- | --- | --- |
| `src/*.rs` (`mod tests`) | Unit tests for each module | Pure functions only |
| `tests/cli.rs` | Black-box tests of the built binary | Mock Terraform Registry and Releases API on localhost (`TFMIN_REGISTRY_URL`, `TFMIN_RELEASES_URL`); HOME points to a missing directory unless a test sets one, so a developer's own global config cannot leak in |
| `tests/terraform_compat.rs` | Differential tests against `terraform` | Fake providers in a filesystem mirror, mock registry |
| `tests/install.rs` | Runs `install.sh` | Fake GitHub Releases on disk via `file://` (`TFMIN_GITHUB_URL`), fake `uname` |
| `tests/fixtures/registry-hashicorp-null.json` | Real registry response (recorded 2026-12-08) | |
| `tests/fixtures/terraform.lock.hcl` | Real lock file written by `terraform init` 1.16 | |
| `scripts/mutation-test.py` | Mutation testing | `cargo test` |

## What is verified

### Release-date rule

| Behavior | Tests |
| --- | --- |
| Only releases published strictly before the cutoff are allowed; one at the exact cutoff is rejected | `a_release_published_exactly_at_the_cutoff_is_rejected`, `check_treats_a_release_published_exactly_at_the_cutoff_as_too_new` |
| `min-release-age` is measured from now | `cutoff_from_min_release_age_is_relative_to_now`, `min_release_age_is_measured_from_now` |
| With both settings the stricter one wins, also when one comes from a flag | `cutoff_takes_the_stricter_of_both_settings`, `cli_flags_override_the_config_file_key_by_key` |
| Units `s m h d w`, bare days, rejects other input, no panic on overflow | `age_*` |
| Dates: `YYYY-MM-DD`, RFC 3339 with offsets, quoted or unquoted in TOML; rejects local times without offset | `date_*`, `cutoff_accepts_quoted_and_unquoted_toml_dates`, `cutoff_rejects_toml_values_that_are_not_utc_dates` |

### Version selection (`lock`)

| Behavior | Tests |
| --- | --- |
| Picks the newest release that satisfies the constraints and the cutoff | `picks_the_newest_release_published_before_the_cutoff`, `lock_writes_the_newest_allowed_version_of_each_provider` |
| Same choice as Terraform for 25 constraints (`=`, `!=`, `<`, `>`, `~>` with 1-3 segments, ranges, prereleases, no match) | `lock_selects_the_same_version_as_terraform_for_every_constraint` |
| Prereleases only when requested exactly, also with real registry data | `prerelease_is_selected_only_by_exact_match`, `lock_never_picks_a_prerelease_from_real_registry_data` |
| Keeps an allowed locked version; replaces one that is too new, violates constraints, is missing or unparsable | `keeps_*`, `replaces_*` |
| `--upgrade` re-selects allowed versions | `lock_upgrade_reselects_versions_that_are_still_allowed` |
| Constraints of child modules in `modules.json` are combined like Terraform does | `lock_applies_constraints_from_modules_listed_in_modules_json`, `lock_combines_child_module_constraints_like_terraform` |
| Reads only visible `*.tf` files in each module directory | `lock_reads_only_visible_tf_files` |
| Fails without writing anything when any provider has no allowed release | `lock_fails_without_writing_anything_when_a_provider_has_no_allowed_release` |

### Lock file

| Behavior | Tests |
| --- | --- |
| Parses and re-renders a real Terraform lock file byte for byte | `renders_a_real_terraform_lock_file_byte_for_byte` |
| Unchanged entries stay byte-identical; changed ones become `version` only | `lock_keeps_allowed_versions_and_leaves_the_file_byte_identical`, `lock_replaces_only_too_new_entries_and_preserves_the_rest_byte_for_byte` |
| `terraform init` accepts the written file, reuses the version and records hashes; the result is left untouched by `lock` | `lock_selects_the_same_version_as_terraform_for_every_constraint` |
| Unknown content is an error instead of being dropped | `rejects_content_it_would_otherwise_drop`, `lock_fails_on_a_lock_file_it_cannot_parse` |
| Entries for providers no longer in the config are kept | `lock_keeps_entries_for_providers_that_are_no_longer_required` |
| A lowered version is labelled `downgrade` with its reason (published after the cutoff, outside the constraints, not in the registry) and a warning to record hashes; raised versions stay `update` | `lock_replaces_only_too_new_entries_and_preserves_the_rest_byte_for_byte`, `lock_labels_a_downgrade_caused_by_constraints_and_plain_updates_differently`, `terraform_installs_what_lock_picked_and_check_catches_init_upgrade` |
| With real Terraform: `lock` keeps a Terraform-written entry with its hashes byte for byte; `lock --upgrade` moves it to the newest allowed version as a version-only entry (never the too-new one); `terraform init` records constraints and hashes again; afterwards `lock` and `lock --upgrade` change nothing | `lock_keeps_hashes_and_upgrade_hands_hash_recording_back_to_terraform_init` |
| With real Terraform: a rollback by `lock` drops the hashes of the too-new version and `terraform init` records the old version's hashes | `terraform_installs_what_lock_picked_and_check_catches_init_upgrade` |
| With real Terraform: `terraform init -lockfile=readonly` on a version-only entry only warns (`Provider lock file not updated`), installs without checking hashes and leaves the file as is; with recorded hashes it passes silently | `lock_keeps_hashes_and_upgrade_hands_hash_recording_back_to_terraform_init` |

### `check`, config and errors

| Behavior | Tests |
| --- | --- |
| Exit 0 when all are old enough, 1 listing every too-new provider, 2 on errors | `check_passes_*`, `check_fails_with_exit_code_1_*`, `check_fails_with_exit_code_2_on_errors`, `configuration_errors_exit_with_code_2` |
| The full incident flow: `init -upgrade` brings in a too-new version, `check` fails, `lock` rolls it back, `init` installs the old one | `terraform_installs_what_lock_picked_and_check_catches_init_upgrade` |
| `exclude` skips providers without contacting the registry, for both commands | `*_skips_excluded_providers_without_contacting_the_registry` |
| Config lookup: `--dir`, parent directories, nearest file wins, `--config` | `config_*`, `the_nearest_config_file_wins`, `dir_flag_selects_the_terraform_directory_and_its_config` |
| Global `~/.tfmin.toml`: used when the project has none; the project wins key by key; `exclude` is replaced, not merged; keys the project does not set still apply; read once from a project under home (also through `/var` -> `/private/var`); ignored with `--config`; errors name the file | `global_*`, `project_config_overrides_the_global_one_key_by_key`, `config_flag_ignores_the_global_config`, `a_broken_global_config_is_an_error` |
| Registry errors (404, non-registry hosts, non-semver versions) | `lock_fails_when_the_registry_does_not_know_the_provider`, `lock_fails_for_providers_outside_registry_terraform_io`, `lock_ignores_registry_versions_that_are_not_semver` |

### Terraform itself (`check`)

| Behavior | Tests |
| --- | --- |
| Pinned version older than the cutoff passes; too new fails; one released exactly at the cutoff fails | `check_passes_when_the_pinned_terraform_is_older_than_the_cutoff`, `check_fails_when_the_pinned_terraform_is_too_new_*`, `check_treats_terraform_released_exactly_at_the_cutoff_as_too_new` |
| Fails when not pinned: no file, `latest`, `latest:^1.16`, `min-required`, partial `1.17`, empty | `check_fails_when_terraform_is_not_pinned` |
| `.terraform-version` is found in parent directories, nearest wins, `v` prefix and CRLF are accepted | `check_reads_terraform_version_from_parent_dirs_with_v_prefix_and_crlf` |
| Guidance names the highest allowed release satisfying `required_version` (root and child modules), skips prereleases, handles backports and reads every page of the API | `guidance_picks_the_highest_version_satisfying_required_version_across_all_pages`, `guidance_combines_required_version_of_child_modules` |
| Terraform and provider violations are reported in one run | `check_reports_terraform_and_provider_violations_together` |
| `exclude = ["terraform"]` skips it without contacting the API; `lock` ignores it | `check_skips_terraform_when_excluded_without_contacting_the_releases_api`, `lock_ignores_terraform_itself` |
| Errors: unknown version (404), an API whose cursor does not advance (no infinite loop) | `check_fails_with_exit_code_2_when_the_pinned_terraform_does_not_exist`, `check_fails_instead_of_looping_when_the_releases_api_does_not_page` |

### Requests to HashiCorp

| Behavior | Tests |
| --- | --- |
| `check` sends one request per provider and one for Terraform, each with a `tfmin/<version>` User-Agent | `check_sends_one_request_per_provider_and_one_for_terraform` |
| `lock` requests a provider once even when several modules require it | `lock_requests_each_provider_once_even_when_several_modules_require_it` |
| The guidance reads each page of the Releases API once and stops at the first empty page | `guidance_reads_each_page_of_the_releases_api_once` |

### Install script (`install.sh`)

| Behavior | Tests |
| --- | --- |
| Picks the asset for Linux and macOS on x86_64 and arm64, installs to `~/.local/bin` and says when it is not on `PATH`; of an archive laid out like a release (`LICENSE`, `THIRD_PARTY_LICENSES.txt`, `tfmin`) only the binary is installed | `installs_the_latest_release_for_each_platform` |
| `TFMIN_VERSION` with or without `v`, `TFMIN_INSTALL_DIR`, no `PATH` hint when already on it | `installs_a_pinned_version_with_or_without_the_v_prefix` |
| A checksum mismatch, an unknown platform or a missing release fails without installing anything | `refuses_an_asset_whose_checksum_does_not_match`, `rejects_unsupported_platforms`, `fails_when_the_release_does_not_exist` |
| Plain HTTP is refused before connecting | `refuses_plain_http_without_connecting` |

### Untrusted repository content

| Behavior | Tests |
| --- | --- |
| Provider addresses that are not `hostname/namespace/type` (URL injection such as `?` or `$(...)`, control characters) are rejected before any request, in `.tf` files and in the lock file, and are echoed escaped | `accepts_only_plain_provider_addresses`, `lock_rejects_a_provider_source_that_would_inject_into_the_registry_url`, `check_rejects_invalid_provider_addresses_in_the_lock_file_without_echoing_control_characters` |
| A symlinked lock file is replaced instead of written through, and no temporary file is left | `lock_replaces_a_symlinked_lock_file_instead_of_writing_through_it` |

## Mutation testing

`scripts/mutation-test.py` injects 72 bugs one at a time, such as `<` turned into `<=` at the
cutoff, the `~>` upper bound widened, the prerelease rule removed, `exclude` ignored, stale hashes
kept, an unpinned Terraform accepted, the Releases API read only up to its first page, exit
code 1 turned into 0, a provider requested twice, the global config overriding the project, `install.sh` skipping the checksum, or `install.sh` unpacking the archive into the install directory. `cargo test` must fail (or time out)
for every one. The last run killed 72 of 72.

## Not covered

- Line coverage is not measured (`cargo-llvm-cov` is not installed).
- The real `registry.terraform.io` and Releases API are only exercised manually; tests use a recorded
  registry response and a mock of the Releases API that follows its observed paging (`limit` <= 20,
  `after` exclusive, newest first).
- HTTP timeouts (30 s per call) were checked manually against a server that accepts and never answers:
  `check` exited with code 2 and `timeout: global`.
- Connection reuse: the mock closes every connection, so tests cannot see it. A keep-alive server
  showed that `check` sent its four requests over one connection (one per connection before).
- Windows paths.
- `.github/workflows/release.yml` is not linted locally (`actionlint` needs Docker, which was not
  running). It built and published v0.1.0 and v0.1.1 on GitHub.
- `scripts/third-party-licenses.py` has no automated test. Its output was checked by hand: for
  `x86_64-unknown-linux-musl` and `aarch64-apple-darwin` it lists all 69 crates that `cargo tree -e normal`
  reports, and the only crate without a license file (`pratt`, MIT) gets the MIT text with its author.
- The GitHub Actions example in README was run in a private repository on `ubuntu-24.04` and
  `ubuntu-24.04-arm` (2026-12-13): it installs tfmin, passes, and stops at `tfmin check` (later steps
  skipped) when the cutoff is moved before the locked versions. With a lock file written by
  `terraform init` on macOS only, `terraform init -lockfile=readonly` warned `Provider lock file not
  updated`; after `terraform providers lock` for the CI platforms it was silent.
