# Product Requirements Document: CapyClean

- **Status:** Living product specification; current implementation and remaining roadmap are distinguished below
- **Last updated:** 2026-12-16
- **Platforms:** macOS and Linux
- **Product type:** Local-first developer cleanup and automation tool

## 1. Summary

CapyClean helps software engineers, DevOps/platform, DevSecOps, and adjacent
technical teams reclaim space taken by stale, rebuildable development
artifacts without requiring them to remember cleanup commands. It discovers
what is installed, explains what is safe to remove, and can run a user-approved
policy on a schedule.

The product is an orchestration and policy layer for developer cleanup, not
another opaque "clean everything" command. It combines built-in, platform-aware
cleanup adapters with optional integrations for existing tools. It must still
work when Docker, a language toolchain, or any other optional utility is absent.

The first interactive setup asks which engineering profiles apply, inspects
available cleanup targets without changing them, previews reclaimable space,
and offers (but never silently installs) a daily schedule. Users can run cleanup
manually, schedule it later, or manage it by command. AI agents may assist with
installation, but setup and cleanup consent remain explicit CLI actions.

### Current implementation baseline (2026-12-16)

The Rust CLI currently provides role-guided setup, read-only previews, explicit
category approval, local history, a checksum-verified self-update command, and
per-user daily scheduling through launchd, systemd user timers, or explicitly
selected cron. Implemented cleanup targets include user-owned stale `/tmp`
files, npm/pip/Go/pnpm/uv/Yarn Classic
caches, local Docker image/container/builder pruning, allowlisted stale project
artifacts in user-selected roots, selected Chrome/Chromium/Brave/Edge/Firefox
cache locations, and age-qualified Linux Trash entries with valid
Freedesktop `.trashinfo` metadata. macOS Trash is report-only.

The release workflow builds checksummed macOS and Linux archives. The
`install.sh` release installer verifies those checksums when a tagged release
is available; until a Homebrew formula/tap is published, Homebrew users can
install Rust and use Cargo. IDE/mobile cache cleanup, Safari, additional
package ecosystems, Podman, whole-project cleanup, Windows, and macOS
age-based Trash deletion are not implemented.

## 2. Problem

Developer workstations accumulate large amounts of data that can often be
rebuilt: dependency directories, compiler and package-manager caches, old
container resources, IDE indexes, simulator data, temporary files, and
downloads. Cleanup differs across macOS and Linux, tools are not installed on
every machine, and many cleanup commands can remove useful data or consume
time and bandwidth when that data must be recreated.

Existing utilities prove there is demand and provide useful cleaning catalogs,
interactive review, dry runs, and disk analysis. However, the product
opportunity is to make the recurring workflow deliberately safe and
role-aware: discover local capabilities, produce an understandable policy,
obtain explicit approval for each destructive category, and reliably manage
that policy using the operating system's scheduler.

### User needs

1. Reclaim disk space without learning a different cleanup command for every
   tool.
2. Never require Docker or any other optional developer tool to be installed.
3. Understand what will be removed, why it is considered stale, and how much
   space may be reclaimed before authorizing it.
4. Choose which kinds of work they do; role presets must not assume tools or
   grant deletion permission.
5. Automate only approved, bounded cleanup, then inspect history and change or
   disable the schedule.
6. Avoid needing administrator access or sending machine inventory and file
   paths to a service.

## 3. Goals and non-goals

### Goals

- Provide a single local-first workflow for common software-engineering and
  DevOps cleanup on macOS and Linux.
- Detect the operating system, architecture, filesystem scope, installed
  tools, and reachable local daemons using read-only probes.
- Offer selectable role profiles and a custom profile; profiles recommend
  cleanup targets but never authorize deletion.
- Make scanning and preview safe to run repeatedly and make every deletion
  attributable to an approved policy.
- Support reliable daily automation through native user-level schedulers and
  an explicitly selected cron option where appropriate.
- Clearly distinguish reversible file deletion, permanent deletion, cache
  pruning, and operations that might require rebuilding or downloading data.
- Offer age-bounded cleanup of selected, known-generated project artifacts,
  including build/dependency folders left in software-agent worktrees, without
  ever treating the worktree or agent conversation data as disposable.
- Work offline after installation; cleanup must not require telemetry or a
  cloud account.

### Non-goals for the initial release

- General-purpose operating-system optimization, malware scanning, or
  application uninstalling.
- Deleting personal documents, source code, Git history, credentials,
  AI-agent prompts/session history, whole projects/worktrees, or arbitrary
  user-selected files as part of automatic cleanup.
- Automatically deleting Docker volumes, package installations, toolchains,
  virtual machines, simulator backups, or cloud data.
- Running commands with `sudo`, `root`, administrator elevation, or system-wide
  privileges in scheduled jobs.
- Installing or updating third-party cleaners, package managers, or developer
  tools on the user's behalf.
- Windows support in the initial release.
- Promising that every removed cache can be reconstructed without network
  access, credentials, or significant time.

## 4. Target users and profiles

Profiles are cumulative, editable recommendations. A user may select more
than one, select "custom," or skip the question. The product must explain that
the selection changes discovery recommendations only; it does not enable
cleanup or scheduling.

| Profile | Likely cleanup targets |
|---|---|
| Software / web engineer | Detected JavaScript/Python/Go caches, selected browser caches, and allowlisted stale project artifacts; other language and IDE caches remain roadmap items |
| DevOps / platform / SRE | Local Docker resources, detected build caches, selected project/worktree artifacts, and temporary files; Podman remains a roadmap item |
| DevSecOps / security engineer | Detected language/build caches, local Docker resources, and selected project artifacts; credentials, keys, scan results, and security evidence are never cleanup targets |
| Mobile engineer | Detected supported language caches and project artifacts; Xcode, simulator, Android, and CocoaPods caches remain roadmap items |
| Data / ML engineer | Detected package/build caches and explicitly selected local model caches; model weights and datasets are review-only by default |
| Custom | User selects available cleanup categories and per-category policies |

The product must not infer that a person uses a tool from their job title. It
must probe for a supported executable, data directory, or active service, then
show the evidence and allow the user to disable that target.

## 5. Product principles

1. **Preview first.** A scan or dry run never changes data. The first run
   presents a preview, not a cleanup.
2. **Consent is specific.** Authorization is per category and policy, not a
   blanket "clean my machine" switch. Scheduling requires separate,
   affirmative consent.
3. **Least privilege.** Run as the logged-in user. No automatic elevation.
4. **Capabilities, not assumptions.** Missing executables, stopped daemons,
   unsupported versions, or inaccessible paths are reported as skipped, not
   treated as errors that halt unrelated categories.
5. **No surprises.** Show age threshold, scope, deletion mode, known rebuild
   cost, and estimated space for every candidate.
6. **Fail closed.** If the target, ownership, age, or safety state cannot be
   verified, do not delete it.
7. **Local by default.** Do not upload inventory, paths, command output, or
   cleanup history. No network connection is needed to scan or clean.

## 6. First-run onboarding and ongoing setup

### First interactive run

The setup wizard must:

1. Explain the product, its local-only data handling, and that no files will be
   deleted during setup.
2. Ask which role profile(s) apply, including software, DevOps, DevSecOps,
   mobile, data/ML, "custom," and "skip" options.
3. Detect OS, architecture, relevant runtimes/tools, project roots the user
   chooses to scan, and the availability of the applicable user scheduler.
   Do not crawl the full filesystem by default.
4. Scan in read-only mode and show candidates grouped by category with path or
   resource identifier, reason, age, estimated size (or "unknown"), and risk
   classification.
5. Let the user enable/disable categories, set per-category retention, and
   choose deletion behavior where supported.
6. Offer "preview only," "clean once," "set up a daily cleanup," and "decide
   later." If the user selects a cleanup, present a final summary and require
   confirmation before acting.
7. If daily cleanup is selected, show the exact categories, thresholds,
   local run time, scheduler type, missed-run behavior, and log location before
   installing a user-level job. An unattended job must contain only the
   categories and policy the user explicitly approved.

The wizard must be restartable and idempotent. Skipping a step must not be
interpreted as consent. Non-interactive invocations must never initiate setup,
delete data, or create a schedule unless explicit command options and an
already-approved policy authorize that action.

### Changing setup

Users must be able to inspect, preview, modify, pause, run once, and remove
their policy and schedule using the CLI and the primary product interface.
Provide a simple command surface, for example:

```text
capyclean setup
capyclean status
capyclean scan --policy daily
capyclean clean --policy daily
capyclean update
capyclean schedule show
capyclean schedule set --daily --at 03:00
capyclean schedule pause
capyclean schedule remove
capyclean history
```

These are illustrative names, not a frozen CLI contract. A natural-language
assistant integration may translate requests such as "schedule the approved
safe cleanup every day at 3 AM" into a proposed policy change, but must show
the resulting exact configuration and obtain confirmation before modifying a
scheduler. Do not interpret a request to clean once as permission to schedule
future runs.

### Scheduler requirements

- Use a **per-user `launchd` LaunchAgent** on macOS and a **per-user systemd
  timer** on Linux when the user service manager is available.
- Offer a user-level crontab entry as an explicit Linux fallback or user
  choice. Never edit root's crontab or replace/remove unrelated crontab entries.
- If no supported scheduler is available, retain the policy and explain that
  scheduled automation is unavailable; manual operation must still work.
- Use absolute executable/config paths, a controlled environment and
  documented local logs. Do not depend on an interactive shell profile,
  terminal, network, or current working directory.
- Installation, update, pause, resume, and removal must be idempotent and
  affect only CapyClean's uniquely named job.
- Scheduled work runs only as the installing user, never prompts, and never
  widens permissions relative to the approved policy.
- Prevent overlapping runs. Report skipped or failed targets and return a
  meaningful non-zero status if the run has an operational failure.
- Define and show missed-run behavior for each scheduler. Prefer one bounded
  catch-up run after resume/wake, not a burst of missed daily runs.
- The default proposal is **daily at 03:00 local time**, but no job is created
  until the user accepts or configures it. Users can choose another time,
  frequency, or no schedule.

## 7. Cleanup catalog and policy

Categories are discovered independently and may be absent. The catalog is
versioned, platform-specific where needed, and must document each target's
discovery rule, cleanup command/API, default age threshold, deletion mode,
risks, and test coverage.

### Common categories

| Category | Examples | Default policy and safeguards |
|---|---|---|
| Developer package/build caches | npm, pnpm, Yarn, Bun, pip, uv, Cargo, Go, Composer, Gradle, Maven, NuGet, Homebrew, and other supported package managers | Use the tool's documented cache-cleaning operation. Show cache size first. Never remove installed packages or global toolchains. Enable only after user review; allow different age/retention rules per cache. |
| Project build artifacts | `node_modules`, `.venv`, `target`, test/type/lint caches, selected frontend caches | Current scanner supports an explicit allowlist in user-selected roots, requires recognized project markers, user ownership, age-qualified contents, and no open files. It never removes the project/worktree itself, `.git`, source, `build`, `dist`, `vendor`, or agent conversation/session data. |
| Browser caches | Selected Chrome, Chromium, Brave, Edge, and Firefox cache roots on macOS/Linux | Remove only recognized user cache directories whose entire contents exceed the selected retention age and have no open files. Browser profiles, history, cookies, settings, and website data are out of scope; Safari is not currently supported. |
| Containers and build cache | Docker and, when implemented, Podman resources | Detect each runtime independently and require its daemon/socket to be reachable. Separate builder cache, dangling images, old unused images, and stopped containers into separate policy controls. Volumes are never in automatic cleanup. |
| IDE and SDK caches | Xcode DerivedData; Android/Gradle; JetBrains and VS Code caches where safe | Use documented cache locations and avoid settings, extensions, projects, archives, backups, signing material, and device data. Xcode archives and simulator/device data are review-only. |
| Temporary files | User-owned old files in the OS temporary directory | User-owned files only, older than the configured threshold (initial suggestion: 7 days), and confirmed not open/in use. If in-use status cannot be checked, skip the candidate. Do not recursively clear `/tmp`, `/private/tmp`, `/var/tmp`, or another user's files. Do not follow symlinks, cross mount points, or remove directories merely because a parent is old. |
| User Trash / Recycle Bin | User's own Trash on the local system volume | Current Linux cleanup requires valid Freedesktop `.trashinfo` deletion dates, the configured minimum age, user ownership, and no open files; unknown-age items are preserved. macOS remains size-report-only until trustworthy per-item age metadata can be verified. Never empty other users' or mounted-volume Trash. |
| Logs and crash reports | Tool-specific user logs and old crash dumps | Only named, supported locations. Never clean system logs, audit/security logs, journal history, or active logs automatically. |
| Large files and downloads | Old installers or archives in user-selected folders | Discovery and reporting only by default. Never auto-delete general downloads or user files. Offer explicit selection and move-to-Trash where supported. |

### Container behavior (Docker)

Docker must be optional. If the CLI or local daemon is not installed/reachable,
mark Docker as unavailable and continue the rest of the run without error. Do
not install, start, or switch Docker contexts on the user's behalf. Show the
selected Docker context/daemon. The MVP cleans local daemons only; remote
contexts are report-only and must never be treated as local cleanup targets.

The following examples describe separately selectable operations, **not**
default commands. Equivalent behavior must be confirmed against the detected
Docker CLI/Engine version and tested before support is declared:

```sh
# Dangling images only (not every unused tagged image)
docker image prune -f

# Unused images older than the configured retention (example: 7 days)
docker image prune -a --filter "until=168h" -f

# Stopped containers older than the configured retention
docker container prune --filter "until=168h" -f

# All builder cache (high rebuild-cost; never a default scheduled action)
docker builder prune -af

# Prefer age-bounded build-cache cleanup when supported
docker builder prune --filter "until=168h" -f
```

Docker's `-f` removes the interactive prompt; it is acceptable only inside an
already-authorized interactive action or an approved unattended policy. Show
the exact operation and retention before enabling it. An age filter is not a
promise that an object is disposable: an unused image can still be valuable
offline or expensive to rebuild.

Do not run `docker system prune`, `docker volume prune`, `docker volume prune
-a`, or commands that delete named/anonymous volumes as part of default or
scheduled policies. Do not remove running containers, their images, build
secrets, or data volumes. Enumerate and report other builders separately;
clean only the selected builder, not every Buildx builder implicitly. If the
runtime does not support a requested filter or safe preview, skip it with a
reason.

### Retention defaults

Retention is configurable per category, not one global "x days" value.
Suggested initial values for the onboarding proposal (to validate through
testing and user research):

- Temporary files: older than 7 days, user-owned only.
- Stopped containers: older than 7 days.
- Project artifacts and browser caches: disabled until the user selects roots or
  targets and chooses an age; the current setup accepts 1–365 days.
- Linux Trash items: disabled until explicitly approved with an age threshold;
  only valid deletion metadata qualifies. macOS remains report-only.
- Unused images: dangling images may be selected separately; broader
  `image prune -a` requires a user-selected age, initially 7 days or more.
- Builder cache: preserve by default; if enabled, use an age filter of 7 days
  or more rather than `docker builder prune -af`.
- Global package caches: disabled for unattended cleanup until the user
  chooses the targets and policy. Some native cache commands clear the whole
  cache rather than age-filtering it.

These are proposals, not hard-coded universal truths. Setup must clearly state
that age-based cleanup can still remove items the user planned to reuse.

## 8. Safety, privacy, and reliability requirements

### Safety controls

- Every cleanup category has a visible risk level: **safe cache** (rebuildable
  but may cost time/bandwidth), **review required**, or **never automatic**.
- Scanning is read-only. Deletion requires an explicit one-time selection or a
  previously approved, narrowly scoped policy.
- Revalidate each filesystem candidate immediately before deletion: canonical
  path remains under an approved root; it is not a symlink, mount point,
  protected path, or changed/replaced candidate; ownership and age still match.
- Resolve only known OS path aliases (such as macOS `/tmp` to `/private/tmp`)
  when establishing an approved root. Never follow symlinks encountered
  beneath that root during discovery or deletion. Never cross filesystem
  boundaries unless the user specifically scans that mounted filesystem.
- Exclude home/system roots, source files, `.git` data, credentials, SSH/GPG
  directories, keychains, cloud credentials, application settings, databases,
  backups, user documents, and active project data.
- Preserve active state: skip running applications' active caches when
  detectable; skip open files, locked resources, running containers, and
  recent project artifacts. Project and browser cleanup require `lsof`
  verification of open files and re-check age/identity before deletion. If
  these checks are unavailable, skip the target.
- No cleanup with elevated privileges. For root-owned or inaccessible data,
  report it and explain the limitation. Operations requiring administrator
  privileges are not run by the product, including manual in-product actions.
- Preview estimates are labeled approximate; distinguish unknown size from
  zero. Never claim reclaimed space until the operation completes and the
  filesystem confirms it.
- Permanent deletion is clearly labeled. For file-based targets, support
  Trash/recovery when compatible with the target and filesystem; use native
  cache managers for cache cleanup. Do not claim recoverability for data
  removed by an external tool.
- Write an append-only local run record containing timestamp, policy/category,
  action, outcome, and reclaimed-size estimate; avoid recording file contents
  or secrets. Allow the user to view and delete local history. Define log
  rotation/retention.
- Errors must identify the failed category and remediation. A failed adapter
  must not be reported as a successful cleanup.

### Privacy

- Store settings and logs locally with user-only permissions.
- No telemetry, account, or network dependency for core workflows.
- No file paths or inventory leave the machine. Any future opt-in diagnostics
  require a separate explicit consent and a scrubbed preview.
- Document exactly which process environment and scheduler metadata are
  persisted.

## 9. Functional requirements

### Discovery and preview

- Identify OS/version, CPU architecture, user identity, and scheduler
  availability.
- Probe for each cleaner's executable, version, active daemon/context, and
  supported operations independently.
- Allow users to configure explicit project/worktree roots; scan a bounded
  depth and entry count and skip unsafe or unrecognized trees. Exclusion
  patterns and cancellable scans are future enhancements.
- For each candidate, show category, resource/path, age or "unknown," estimated
  size or "unknown," risk, cleanup method, and why it qualifies.
- Group duplicate/overlapping cleanup targets and ensure the same bytes are
  not counted twice in the total where feasible.
- Provide both a human-readable report and stable machine-readable JSON for
  scripts and integrations.

### Cleanup and automation

- Accept a named policy with explicit categories, age thresholds, allowed
  deletion modes, and schedule.
- Provide `--dry-run`; make it the behavior when a destructive command lacks
  explicit confirmation or an approved policy.
- For unattended runs, require an existing approved policy and an explicit
  non-interactive flag/configuration; never prompt or broaden a policy.
- Re-evaluate current candidates at run time, instead of replaying stale
  preview paths.
- Emit per-category outcomes: cleaned, no candidates, skipped with reason, or
  failed.
- Support a test mode using temporary fixture directories and mocked external
  commands. Never test destructive operations against a developer's real
  home, system temp directories, or live container daemon.

## 10. Platform support

### Initial release

- macOS on Intel and Apple Silicon, using per-user filesystem access and
  `launchd` for optional scheduling.
- Linux x86_64 and aarch64 on common distributions, with generic user-space
  filesystem cleanup and tool adapters where their supported executables are
  present. Use `systemd --user` where available; provide cron/manual mode on
  systems without it.
- Current package/cache adapters are npm, pip, Go, pnpm, uv, and Yarn Classic.
  APT, DNF, Pacman, Homebrew, Cargo, Gradle, Maven, Composer, and other package
  managers are not currently cleanup adapters. Operations requiring
  privileges remain out of scope; the product never invokes privilege
  escalation, whether manually or on a schedule.
- On Linux, do not assume `/tmp` is dedicated to one user or that systemd,
  `xdg-trash`, or a particular package manager exists.
- On macOS, account for `/tmp` resolving to `/private/tmp`; do not use
  root/system-wide maintenance or require Full Disk Access for the core
  user-owned cleanup workflow.
- Browser cache paths are restricted to recognized user cache locations.
  Project artifact scanning is restricted to explicit roots and a fixed
  allowlist; it does not remove whole worktrees or AI-agent session data.
- Linux Trash cleanup uses valid Freedesktop deletion metadata. macOS Trash is
  report-only until a trustworthy per-item age source is supported.

### Installation and distribution

- Tagged releases publish per-platform archives and SHA-256 files.
- `install.sh` downloads the matching archive and checksum, verifies the
  checksum, and installs to `~/.local/bin` by default without `sudo` or
  automatically running setup.
- `capyclean update` downloads the latest matching tagged release, verifies its
  published SHA-256 checksum and executable, then atomically replaces the
  running installation. It is available once the first tagged release exists;
  package-manager-managed installations should be upgraded through their
  package manager.
- Until a dedicated Homebrew formula/tap is published, Homebrew users may
  install Rust through Homebrew and build the locked Rust package with Cargo.
- AI-agent installation guidance is documented in `llms.txt`; an agent must
  not run setup, authorize cleanup, or create a schedule without the user's
  explicit request.

### Unsupported / best-effort environments

Containers, remote SSH hosts, WSL, network mounts, non-systemd distributions,
and unusual filesystems may run manual read-only scans where safe, but must not
receive an automatically installed scheduler or unsupported cleanup command.
Report the limitation. Add full support only after platform-specific safety
and scheduler tests pass.

## 11. Differentiation and competitive landscape

The product must be positioned as a **safe automation and policy layer** for
engineering cleanup, not as uniquely capable of finding every cache.

| Existing project | Relevant strengths observed | CapyClean opportunity |
|---|---|---|
| [Mole](https://github.com/tw93/Mole) | macOS/Linux CLI, a Windows CLI, and a separate Mac/Windows app; broad cleanup, app uninstall, disk analysis, project purge, dry-run, and whitelist workflows | Keep the supported cleanup scope narrower and emphasize role-based approval plus a managed daily policy lifecycle |
| [mac-cleanup-py](https://github.com/mac-cleanup/mac-cleanup-py) | macOS modules for language and app caches, Docker, logs, Trash, Xcode, and mobile tooling; supports dry-run and module configuration | Add first-class Linux support while retaining consistent preview, permission, and schedule safeguards |
| [null-e](https://github.com/us/null-e) | macOS/Linux/Windows; project-artifact cleanup, 50+ cache types, Docker, IDE/mobile and system cleaners, GUI/TUI, and trash-based recovery | Avoid matching breadth prematurely; prioritize narrow targets, explicit policy consent, and managed per-user scheduling |
| [kuizer](https://github.com/remcostoeten/kuizer) | Linux/macOS CLI, TUI, and desktop app; project artifacts, app/system caches, developer tools, Trash, policies, and history | Provide an integrated scheduler rather than relying on user-managed cron/systemd examples, and keep least-privilege boundaries explicit |

The table reflects public project documentation reviewed on 2026-12-16; it is
not an exhaustive feature or security audit. Features and project status may
change. CapyClean should integrate through documented CLI interfaces where
useful, but must not install or invoke another cleaner without explicit user
choice. Built-in adapters remain necessary so the product works when none of
these tools is installed.

### Product differentiators to validate

1. **Profile-to-policy onboarding:** Engineering roles surface relevant,
   detected categories, without treating role as consent.
2. **Capability-aware policy:** The same policy runs safely on a machine with
   Docker, on one without Docker, and on mixed development machines; absent
   tools are visibly skipped.
3. **Safe automation as a first-class feature:** Preview, approval, scheduler
   setup, status, pause, history, and removal form one coherent workflow.
4. **Operational transparency:** Explain the target, retention, estimated
   reclaim, rebuild cost, and reason for every action; provide actionable
   outcomes rather than a silent cron job.
5. **Local-first and least privilege:** User-level schedules, no required
   telemetry, and no root execution.

Validate these differentiators with interviews and usability tests before
claiming a competitive advantage in marketing.

## 12. MVP scope and rollout

### MVP

1. CLI setup and read-only scanner for macOS/Linux.
2. Profile selection and editable target categories.
3. Safe preview, category-level policy, dry run, and local history.
4. Core file/cache adapters for a deliberately bounded, tested set of popular
   developer tools, user-selected project/worktree artifacts, age-qualified
   browser caches, OS-specific temporary files, and Linux Trash cleanup with
   metadata verification (macOS Trash remains report-only).
5. Optional Docker adapter with independent controls for dangling images,
   age-filtered images, age-filtered stopped containers, and age-filtered
   builder cache; Docker remains absent-safe.
6. User-confirmed daily scheduling through launchd/systemd user timers; cron
   as an explicit fallback. Manage, inspect, pause, and remove the job.
7. No privileged cleanup, no volume deletion, no whole-project/worktree
   deletion, no cleanup of agent prompts/history, and no unattended removal
   without explicit category, roots, retention, and policy approval.
8. A CI workflow runs formatting, tests, and lint on macOS and Linux and checks
   the declared Rust minimum. Version tags run the same release gates, build
   Linux x86_64/aarch64 and macOS Intel/Apple Silicon binaries, attach SHA-256
   checksums, and publish a GitHub Release.

### Later, only after safety validation

- More language/build tools, IDEs, Android/iOS artifacts, Podman and other
  runtimes, desktop GUI, assistant integrations, configurable notifications,
  and IDE/process-aware project-activity heuristics.
- Broader project-artifact allowlists and additional browser cache locations.
- Safe macOS Trash deletion-age metadata support and optional recovery
  integration.
- System package-manager cleanup only where safe non-interactive behavior is
  supported without privilege escalation and fully documented.

### Release gates

- All deletion adapters pass tests proving safe behavior for missing tools,
  unsupported versions, permission failures, symlinks, mount points, changed
  targets, active files/projects, and empty/no-op cases.
- Scheduler install/update/remove tests prove unrelated user jobs are
  preserved and schedules never run as root.
- Docker tests use mocks or an isolated test daemon and verify that no volume,
  running container, or unselected builder is pruned.
- A security review validates path handling, privilege boundaries, policy
  parsing, scheduler command construction, and local log/config permissions.
- Usability tests confirm users understand the first-run consent boundary,
  difference between image and builder cleanup, and how to pause/remove a
  schedule.

## 13. Success metrics

Measure locally in tests and voluntary user research; do not add telemetry by
default.

- **Setup completion:** share of test users who finish setup without
  misunderstanding profile selection as deletion consent.
- **Safe preview comprehension:** users can identify target, age threshold,
  deletion mode, and expected rebuild cost for selected candidates.
- **Schedule correctness:** installed schedule runs at the configured local
  time, never overlaps, can be paused/removed, and does not run with elevated
  privileges.
- **Capability resilience:** an unavailable Docker daemon or missing tool
  does not prevent other supported cleanup categories from completing.
- **Safety:** zero confirmed deletion of protected, active, unselected, or
  out-of-scope targets in release test suites; no unresolved high-severity
  safety defects at release.
- **Utility:** reclaimed bytes and run duration are reported accurately as
  estimates/measurements with skipped and failed outcomes visible.
- **User trust:** in usability research, users can correctly describe what the
  recurring job will remove and how to disable it.

## 14. Open product decisions

Resolve these with user research before expanding beyond the MVP:

1. Which role profiles and language/build adapters are most valuable for the
   first release?
2. Which macOS versions and Linux distributions are officially supported and
   continuously tested?
3. What minimum inactivity period and additional activity signals are
   trustworthy before expanding unattended project-artifact cleanup?
4. Which cache operations have reliable age filters, and which tools only offer
   all-or-nothing cache clearing?
5. How should the product present estimated reclaim when native tools cannot
   provide a preview?
6. Which optional existing-cleaner integrations provide enough value without
   adding confusing overlapping policies?

## 15. References

Reviewed 2026-12-16:

- Docker, [Prune unused Docker objects](https://docs.docker.com/engine/manage-resources/pruning/):
  object-specific prune behavior, age filters, build-cache scope, and why
  volumes are excluded by default.
- tw93/Mole, [README](https://github.com/tw93/Mole): macOS/Linux/Windows
  variants, dry-run, whitelist, disk analysis, app cleanup, and project artifacts.
- mac-cleanup/mac-cleanup-py, [README](https://github.com/mac-cleanup/mac-cleanup-py):
  macOS cleanup modules for caches, logs, Trash, Xcode, and developer tools,
  plus dry-run/configuration options.
- us/null-e, [README](https://github.com/us/null-e): macOS/Linux/Windows
  project artifacts, 50+ caches, Docker, IDE/mobile cleaners, and trash-based
  recovery.
- remcostoeten/kuizer, [README](https://github.com/remcostoeten/kuizer):
  Linux/macOS project artifacts, developer/system caches, Trash, policies,
  history, GUI/TUI, and external scheduler examples.
- pnpm, [Store CLI](https://pnpm.io/cli/store): `pnpm store prune` removes
  unreferenced packages and is recommended only occasionally.
- Astral, [uv caching](https://docs.astral.sh/uv/concepts/cache/): `uv cache
  clean` clears the cache and may require future downloads or rebuilds.
- Yarn, [Classic cache command](https://classic.yarnpkg.com/en/docs/cli/cache):
  the global cache directory can be previewed and cleared; Berry has a
  different project-local cache model and is not included in this adapter.
- freedesktop.org, [Trash specification](https://specifications.freedesktop.org/trash/latest/):
  Linux Trash `files`/`info` layout and deletion-date metadata.
- Chromium, [User Data Directory](https://chromium.googlesource.com/chromium/src/+/main/docs/user_data_dir.md):
  browser profile data includes history, bookmarks, cookies, and other local
  state; CapyClean must keep those user-data directories out of cache cleanup.
- Apple, [Script management with launchd](https://support.apple.com/guide/terminal/script-management-with-launchd-apdc6c1077b-5d5d-4d35-9c19-60f2397b2369/mac).
- freedesktop.org, [systemd.timer](https://www.freedesktop.org/software/systemd/man/latest/systemd.timer.html).
