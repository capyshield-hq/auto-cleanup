<p align="center">
  <img src="assets/capyclean.png" alt="CapyClean capybara sweeping logo" width="220">
</p>

<h1 align="center">CapyClean</h1>

<p align="center">
  <strong>Less cleanup busywork for Software Engineers, DevSecOps, and everyone who builds or operates software.</strong>
</p>

<p align="center">
  <a href="https://github.com/capyshield-hq/capyclean/actions/workflows/ci.yml"><img src="https://github.com/capyshield-hq/capyclean/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/capyshield-hq/capyclean/actions/workflows/release.yml"><img src="https://github.com/capyshield-hq/capyclean/actions/workflows/release.yml/badge.svg" alt="Release"></a>
  <a href="#supported-cleanup-targets"><img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux-blue" alt="Platform: macOS and Linux"></a>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/rust-1.75%2B-orange" alt="Rust 1.75+"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-green" alt="License: Apache-2.0"></a>
</p>

CapyClean helps reclaim space from stale development caches and container
artifacts on macOS and Linux. Its Rust CLI, `capyclean`, discovers available
tools, previews eligible cleanup, and can run a narrowly approved policy on an
optional daily schedule.

The full product requirements, safety model, platform scope, and roadmap are in
the [Product Requirements Document](PRD.md).

## How CapyClean compares

CapyClean prioritizes an explicit, reviewed policy and safe unattended runs
over the broadest possible cleanup catalog. Its project scan only targets
known generated directories in roots the user explicitly selects.

| Capability | [CapyClean](https://github.com/capyshield-hq/capyclean) | [Mole](https://github.com/tw93/Mole) | [mac-cleanup-py](https://github.com/mac-cleanup/mac-cleanup-py) | [null-e](https://github.com/us/null-e) | [kuizer](https://github.com/remcostoeten/kuizer) |
|---|---|---|---|---|---|
| macOS support | ✅ | ✅ | ✅ | ✅ | ✅ |
| Linux support | ✅ | ✅ | — | ✅ | ✅ |
| Windows support | — | ✅ | — | ✅ | — |
| Read-only preview / dry-run | ✅ | ✅ | ✅ | ✅ | ✅ |
| Role-guided setup | ✅ | — | — | — | — |
| Managed schedule | ✅ user-level launchd/systemd or explicit cron | — | — | — | ◐ external cron/systemd examples |
| Project-artifact scan | ◐ allowlisted artifacts in selected roots | ✅ | — | ✅ | ✅ |
| GUI / TUI | — | ✅ | — | ✅ | ✅ |
| Trash workflow | ◐ age-metadata cleanup on Linux; report-only on macOS | ✅ emptied by default during `mo clean` | ✅ empty-trash module | ✅ moves selected deletions to Trash for recovery | ✅ explicit empty-trash command |
| Cleanup focus | Developer caches, stale project artifacts, selected browser caches, `/tmp`, Linux Trash, and Docker | Deep system/developer cleanup, app uninstall, disk analysis, and project purge | macOS app/system caches, logs, Trash, Xcode, and developer tools | 50+ cache types, project artifacts, Docker, IDE/mobile and system cleaners | Broad app/system caches, project artifacts, developer tools, Trash |

This is a high-level comparison based on each project's public documentation,
not a feature-by-feature or security audit. Capabilities and project status may
change; see the linked projects for their current details. ✅ means documented
support, ◐ means partial or scope-limited support, and — means the feature was
not found in the documentation reviewed (not that it is definitively absent).

## Installation

The release installer supports macOS Intel/Apple Silicon and Linux
x86_64/aarch64. It verifies the SHA-256 checksum, installs only the binary into
`~/.local/bin` by default, does not use `sudo`, and does not run setup or create
a schedule. A tagged release must exist for prebuilt installation; until the
first release is published, use the Cargo source installation below.

For a verified install, download and inspect the script before running it:

```sh
curl -fsSLo capyclean-install.sh \
  https://raw.githubusercontent.com/capyshield-hq/capyclean/main/install.sh
less capyclean-install.sh
sh capyclean-install.sh
```

Install a specific tagged release with `sh capyclean-install.sh v0.1.0`.
Set `CAPYCLEAN_INSTALL_DIR` to choose another destination. The script never
modifies shell startup files; add the install directory to `PATH` yourself if
needed.

To use Homebrew-managed Rust and build the current source:

```sh
brew install rust
cargo install --locked --git https://github.com/capyshield-hq/capyclean.git capyclean
```

A dedicated Homebrew formula/tap is not published yet, so `brew install
capyclean` is not currently available.

To delegate installation to an AI agent, use this prompt:

> Install CapyClean for this machine by following
> `https://raw.githubusercontent.com/capyshield-hq/capyclean/main/llms.txt`.
> Verify release checksums, do not use `sudo`, and do not run setup or create a
> cleanup schedule unless I explicitly approve it. Report the installed
> version and path.

## What it does

- Asks which engineering profiles apply, then recommends relevant cleanup
  categories. Profile selection never grants permission to delete.
- Detects supported tools independently. Docker is optional; a missing CLI or
  daemon does not block other categories.
- Shows the current saved policy, schedule state, detected targets, and a
  fresh read-only preview with `capyclean status`.
- Requires category-level approval before cleanup. Interactive cleanup asks
  again before acting; non-interactive cleanup is preview-only unless `--yes`
  is explicitly supplied with an approved policy.
- Offers per-user daily scheduling through macOS `launchd`, Linux
  `systemd --user`, or an explicitly selected user crontab.
- Stores configuration and run history locally. Core scanning and cleanup do
  not use telemetry or a cloud account.

## Supported cleanup targets

| Target | Behavior |
|---|---|
| Old files in `/tmp` | Only regular files owned by the current user, older than the selected threshold, and verified as not open. Requires `lsof`; skips candidates when the check fails. Never scans `/var/tmp` or other users' files. |
| npm cache | Uses `npm cache clean --force` after explicit approval. The operation clears the native cache; it is not age-filtered. |
| pip cache | Uses `pip cache purge` after explicit approval. The operation clears the native cache; it is not age-filtered. |
| Go build cache | Uses `go clean -cache` after explicit approval. The operation clears the native build cache. |
| pnpm package store | Uses [`pnpm store prune`](https://pnpm.io/cli/store) to remove packages no registered projects reference. Older packages may need to be downloaded after branch switches; pnpm recommends pruning occasionally, not too frequently. |
| uv package cache | Uses [`uv cache clean`](https://docs.astral.sh/uv/concepts/cache/) after explicit approval. This clears the cache rather than age-filtering entries, so dependencies may need to be downloaded or rebuilt. |
| Yarn Classic cache | Uses [`yarn cache clean`](https://classic.yarnpkg.com/en/docs/cli/cache) to clear the global cache. Berry/project-local caches are not touched. |
| Project artifacts | Scans only explicitly configured roots and recognized project directories. After the selected inactivity period (1–365 days, 7 by default), it may remove known generated directories such as `node_modules`, `target`, `.venv`, `.tox`, Python test/type/lint caches, `__pycache__`, `.next`, `.nuxt`, `.turbo`, `.parcel-cache`, and `coverage`. For AI coding agents, select the worktree/project root containing their checkouts. It never removes the project/worktree itself, `.git`, source files, or agent session/history data. Requires `lsof`; any open file or uncertain tree causes a skip. |
| Browser caches | Age-based cleanup (1–365 days, 7 by default) for detected Chrome, Chromium, Brave, Edge, and Firefox cache directories in standard user cache locations. Every item must be older than the chosen threshold and not open. Browser profiles, history, cookies, settings, and website data are not targeted. Safari is not currently included. |
| Docker dangling images | Lists dangling images and uses Docker's native prune command with the configured age filter (default 7 days). |
| Docker unused images | Previews images not referenced by any container and older than the configured threshold; cleanup uses Docker's native age-filtered prune. |
| Docker stopped containers | Previews exited or created containers older than the configured threshold; cleanup uses Docker's native age-filtered prune. |
| Docker builder cache | Available only when Docker supports a structured builder disk-usage preview. Cleans the selected builder's aged cache, not every Buildx builder. |
| Linux user Trash | Permanently removes only items with valid Freedesktop `.trashinfo` deletion dates older than the chosen age; unknown-age entries, symlinks, open items, and unsafe trees are preserved. |
| macOS user Trash | Reports an approximate size only. It is not emptied because CapyClean does not yet verify a trustworthy per-item deletion age there. |

Docker cleanup is limited to a reachable **local** Docker context. Remote
contexts are report-only. Docker volumes, running containers, installed
packages, toolchains, project sources, whole worktrees, agent prompts/history,
and user documents are not cleanup targets.

Native package-manager cache commands can clear the whole cache rather than
only old entries. The preview identifies that behavior and explains that
contents may need to be downloaded again. pnpm is different: its native prune
removes unreferenced packages, but the reclaimable size is unknown before the
command runs. Its documentation recommends pruning only occasionally, so it
may not suit a daily schedule. `uv cache clean` also clears the entire cache
and may not be a good daily choice. Reported sizes are estimates, not a
guarantee of filesystem space reclaimed.

When pnpm or Yarn is invoked through Corepack, CapyClean disables Corepack's
network downloads and automatic project pinning for both discovery and cleanup.
If the package manager is not already available locally, CapyClean reports the
target unavailable instead of downloading or modifying project configuration.

## Important gaps and safety boundaries

Project cleanup is deliberately allowlisted and limited to explicitly selected
roots. It does not delete entire projects or recognize every build output;
ambiguous directories such as generic `build`, `dist`, and `vendor` are
excluded. Browser cache support is limited to the named browsers and standard
cache locations above. macOS Trash remains report-only because safe age
metadata is not yet available.

IDE/mobile caches such as Xcode DerivedData, Android, and JetBrains; Yarn
Berry, Bun, Cargo, Gradle, Maven, Composer, and Homebrew caches; Podman; Safari
caches; and other platform-specific targets remain unsupported. CapyClean does
not infer that an AI agent's conversation data, project, or worktree is
disposable; only generated folders inside user-selected roots are candidates.

## Build from source

Requirements: Rust 1.75 or later and Cargo.

```sh
git clone https://github.com/capyshield-hq/capyclean.git
cd capyclean
cargo build --release
./target/release/capyclean setup
```

The setup wizard scans without deleting anything. Choose one or more software,
DevOps, DevSecOps, mobile, or data/ML profiles (or skip profile selection),
review the detected categories and read-only candidate preview, explicitly
select the categories you approve, and optionally choose a daily schedule.
Setup never creates a new schedule unless you opt in; rerunning setup preserves
an existing schedule and applies the explicitly confirmed updated policy to it.

Dangling-image cleanup and broad unused-image cleanup overlap, so a saved
policy cannot approve both at once.

## CLI

```sh
capyclean setup
capyclean update                             # install the latest verified release
capyclean status                              # saved setup and current preview
capyclean scan --policy daily                 # preview approved categories
capyclean scan --json                         # machine-readable scan
capyclean clean --policy daily                # preview, then ask before cleanup
capyclean clean --policy daily --dry-run      # preview only
capyclean schedule show
capyclean schedule set --daily --at 03:00     # asks before installing
capyclean schedule pause
capyclean schedule resume
capyclean schedule remove
capyclean history
```

`capyclean update` fetches a published, tagged GitHub release and updates a
release-installed binary. It cannot update until the first release is
published. Upgrade package-manager-managed installations through their package
manager instead.

For automation, `capyclean clean --policy daily --yes` runs only categories
already approved in the saved policy. It does not prompt, enable new categories,
or change the schedule. Run `capyclean status` at any time to inspect the saved
profile, each approved category and age threshold, scheduler registration, and
the current cleanup candidates.

## Safety and privacy

- Run as your normal user. Root and elevated execution are rejected.
- Scanning is read-only. Filesystem candidates are checked again before
  deletion; symlinks are not followed and temporary scans do not cross
  filesystem boundaries.
- Missing tools, unsupported Docker contexts, unreadable targets, and failed
  safety checks are reported as skipped rather than treated as successful
  cleanup.
- Scheduled work uses a user-level job and only the categories in the saved
  approved policy. No privileged operations are scheduled.
- Configuration is stored under the platform's user config directory with
  user-only permissions. Cleanup history is local and records outcomes, not
  file contents.
- Run logs are stored under the platform's user cache directory.

## CI and releases

GitHub Actions runs formatting, tests, and Clippy on Linux and macOS. CI also
checks the declared Rust 1.75 minimum. All automated tests are kept in
[`tests/`](tests/).

Install pre-commit (for example, with `pipx install pre-commit`), then install
the hooks with `pre-commit install`. Run them across the repository with
`pre-commit run --all-files`. They check whitespace, YAML/TOML, merge markers,
Rust formatting, and shell syntax.

Pushing a version tag such as `v0.1.0` runs release gates, builds binaries for
Linux x86_64/aarch64 and macOS Intel/Apple Silicon, creates SHA-256 checksums,
and publishes the archives as a GitHub Release.

```sh
cargo test --locked
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
```

## License

[Apache License 2.0](LICENSE)
