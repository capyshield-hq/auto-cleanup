use crate::{catalog, config::Policy};
use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Local, NaiveDateTime, TimeZone, Utc};
use serde::Serialize;
use std::{
    collections::HashSet,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Output},
    time::{Duration, SystemTime},
};

const MAX_TEMP_ENTRIES: usize = 20_000;
const MAX_CACHE_ENTRIES: usize = 100_000;
const MAX_TEMP_OPEN_CHECKS: usize = 512;
const MAX_DOCKER_OBJECTS: usize = 2_000;
const MAX_PROJECT_ENTRIES: usize = 100_000;
const MAX_PROJECT_DIRECTORIES: usize = 20_000;
const MAX_PROJECT_DEPTH: usize = 4;
const MAX_PROJECT_CANDIDATES: usize = 2_000;
const PROJECT_ARTIFACTS: &[&str] = &[
    "node_modules",
    "target",
    ".venv",
    "venv",
    ".tox",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    "__pycache__",
    ".next",
    ".nuxt",
    ".turbo",
    ".parcel-cache",
    "coverage",
];
const PROJECT_MARKERS: &[&str] = &[
    ".git",
    "package.json",
    "Cargo.toml",
    "pyproject.toml",
    "requirements.txt",
    "go.mod",
    "Gemfile",
    "composer.json",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
];

fn has_project_marker(entries: &[fs::DirEntry]) -> Result<bool> {
    for entry in entries {
        if !PROJECT_MARKERS
            .iter()
            .any(|marker| entry.file_name() == *marker)
        {
            continue;
        }
        let metadata = match fs::symlink_metadata(entry.path()) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("inspect project marker {}", entry.path().display()))
            }
        };
        if !metadata.file_type().is_symlink()
            && (metadata.is_file() || metadata.is_dir())
            && file_uid(&metadata) == current_uid()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    pub category: String,
    pub resource: String,
    pub path: Option<PathBuf>,
    pub size_bytes: Option<u64>,
    pub age_hours: Option<u64>,
    pub risk: String,
    pub reason: String,
    #[serde(skip)]
    identity: Option<FileIdentity>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub category: String,
    pub status: String,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub category: String,
    pub status: String,
    pub previewed_candidates: usize,
    pub estimated_reclaimed_bytes: Option<u64>,
    pub detail: Option<String>,
}

#[derive(Debug, Clone)]
struct FileIdentity {
    uid: u32,
    len: u64,
    modified: SystemTime,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

pub fn scan(policy: &Policy, include_trash: bool) -> (Vec<Candidate>, Vec<Status>) {
    let mut candidates = Vec::new();
    let mut statuses = Vec::new();
    let discovered = catalog::discover();
    for id in &policy.categories {
        let category = catalog::CATEGORIES.iter().find(|item| item.id == id);
        let Some(category) = category else {
            statuses.push(Status {
                category: id.clone(),
                status: "failed".into(),
                reason: Some("unknown category".into()),
            });
            continue;
        };
        if !category.cleanable {
            statuses.push(Status {
                category: id.clone(),
                status: "skipped".into(),
                reason: Some("report-only category cannot be cleaned".into()),
            });
            continue;
        }
        let detected = discovered
            .iter()
            .find(|item| item.id == category.id)
            .expect("catalog discovery preserves all categories");
        if !detected.available {
            statuses.push(Status {
                category: id.clone(),
                status: "skipped".into(),
                reason: detected.reason.clone(),
            });
            continue;
        }
        let age_hours = policy.age_hours.get(id).copied().unwrap_or(24 * 7);
        match scan_category(id, age_hours, &policy.project_roots) {
            Ok(found) => {
                let count = found.len();
                candidates.extend(found);
                statuses.push(Status {
                    category: id.clone(),
                    status: if count == 0 { "no_candidates" } else { "ready" }.into(),
                    reason: None,
                });
            }
            Err(error) => statuses.push(Status {
                category: id.clone(),
                status: "skipped".into(),
                reason: Some(error.to_string()),
            }),
        }
    }
    if include_trash {
        match trash_candidate() {
            Ok(Some(candidate)) => candidates.push(candidate),
            Ok(None) => {}
            Err(error) => statuses.push(Status {
                category: "trash-report".into(),
                status: "skipped".into(),
                reason: Some(error.to_string()),
            }),
        }
    }
    (candidates, statuses)
}

fn scan_category(id: &str, age_hours: u32, project_roots: &[PathBuf]) -> Result<Vec<Candidate>> {
    match id {
        "temp" => scan_temp(Path::new("/tmp"), age_hours),
        "npm-cache" | "pip-cache" | "go-build-cache" | "pnpm-store" | "uv-cache"
        | "yarn-classic-cache" => {
            let adapter = catalog::cache_adapter(id)
                .ok_or_else(|| anyhow!("cache adapter is missing for {id}"))?;
            scan_cache(id, resolve_cache_executable(adapter)?, adapter.path_args)
        }
        "project-artifacts" => {
            if project_roots.is_empty() {
                return Err(anyhow!("no project roots configured"));
            }
            let cutoff = SystemTime::now() - Duration::from_secs(u64::from(age_hours) * 3600);
            scan_project_artifacts_from(project_roots, cutoff, age_hours, project_artifact_open)
        }
        "browser-cache" => {
            let cutoff = SystemTime::now() - Duration::from_secs(u64::from(age_hours) * 3600);
            scan_browser_caches_from(
                &browser_cache_roots(),
                cutoff,
                age_hours,
                project_artifact_open,
            )
        }
        "trash-cleanup" => {
            let cutoff = SystemTime::now() - Duration::from_secs(u64::from(age_hours) * 3600);
            let root = trash_root()?;
            scan_trash_items(&root, cutoff, age_hours, trash_item_open)
        }
        "docker-dangling-images" => scan_dangling_images(age_hours),
        "docker-old-images" => scan_old_images(age_hours),
        "docker-old-containers" => scan_old_containers(age_hours),
        "docker-builder-cache" => scan_builder_cache(age_hours),
        _ => Err(anyhow!("unsupported cleanup category")),
    }
}

pub fn scan_project_artifacts_from(
    roots: &[PathBuf],
    cutoff: SystemTime,
    minimum_age_hours: u32,
    open_check: impl Fn(&Path) -> Result<bool>,
) -> Result<Vec<Candidate>> {
    if roots.is_empty() {
        return Err(anyhow!("no project roots configured"));
    }
    if roots.len() > 20 {
        return Err(anyhow!("at most 20 project roots may be scanned"));
    }

    let mut candidates = Vec::new();
    let mut visited = 0usize;
    let mut project_entries_seen = 0usize;
    let mut canonical_roots = Vec::new();
    for configured_root in roots {
        let metadata = fs::symlink_metadata(configured_root)
            .with_context(|| format!("inspect project root {}", configured_root.display()))?;
        if metadata.file_type().is_symlink()
            || !metadata.is_dir()
            || file_uid(&metadata) != current_uid()
        {
            return Err(anyhow!(
                "project root must be a real directory owned by the current user: {}",
                configured_root.display()
            ));
        }
        let root = configured_root
            .canonicalize()
            .with_context(|| format!("resolve project root {}", configured_root.display()))?;
        if root == Path::new("/") {
            return Err(anyhow!(
                "refusing to scan a filesystem or home root as a project root"
            ));
        }
        if let Some(home) = dirs::home_dir() {
            let home = home.canonicalize().context("resolve home directory")?;
            if root == home {
                return Err(anyhow!(
                    "refusing to scan a filesystem or home root as a project root"
                ));
            }
        }
        if canonical_roots
            .iter()
            .any(|existing: &PathBuf| existing.starts_with(&root) || root.starts_with(existing))
        {
            return Err(anyhow!("project roots overlap"));
        }
        canonical_roots.push(root.clone());
        let root_device = file_device(&metadata);
        let mut pending = vec![(root, 0usize)];

        while let Some((directory, depth)) = pending.pop() {
            visited += 1;
            if visited > MAX_PROJECT_DIRECTORIES {
                return Err(anyhow!(
                    "project scan reached its {MAX_PROJECT_DIRECTORIES}-directory safety limit"
                ));
            }
            let entries = fs::read_dir(&directory)
                .with_context(|| format!("read project directory {}", directory.display()))?
                .collect::<std::io::Result<Vec<_>>>()
                .with_context(|| format!("read project entries in {}", directory.display()))?;
            project_entries_seen = project_entries_seen.saturating_add(entries.len());
            if project_entries_seen > MAX_PROJECT_ENTRIES {
                return Err(anyhow!(
                    "project scan reached its {MAX_PROJECT_ENTRIES}-entry safety limit"
                ));
            }
            let is_project = has_project_marker(&entries)?;
            if is_project {
                for entry in &entries {
                    if !PROJECT_ARTIFACTS
                        .iter()
                        .any(|name| entry.file_name() == *name)
                    {
                        continue;
                    }
                    let artifact_path = entry.path();
                    let artifact_metadata = match fs::symlink_metadata(&artifact_path) {
                        Ok(metadata) => metadata,
                        Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                        Err(error) => {
                            return Err(error).with_context(|| {
                                format!("inspect artifact {}", artifact_path.display())
                            })
                        }
                    };
                    if artifact_metadata.file_type().is_symlink()
                        || !artifact_metadata.is_dir()
                        || file_uid(&artifact_metadata) != current_uid()
                        || file_device(&artifact_metadata) != root_device
                    {
                        continue;
                    }
                    let Some(summary) = inspect_project_artifact(&artifact_path, root_device)?
                    else {
                        continue;
                    };
                    project_entries_seen =
                        project_entries_seen.saturating_add(summary.entries_scanned);
                    if project_entries_seen > MAX_PROJECT_ENTRIES {
                        return Err(anyhow!(
                            "project scan reached its {MAX_PROJECT_ENTRIES}-entry safety limit"
                        ));
                    }
                    if summary.latest_modified > cutoff {
                        continue;
                    }
                    if open_check(&artifact_path).with_context(|| {
                        format!(
                            "could not verify whether project artifact {} is open",
                            artifact_path.display()
                        )
                    })? {
                        continue;
                    }
                    if candidates.len() >= MAX_PROJECT_CANDIDATES {
                        return Err(anyhow!(
                                "project scan reached its {MAX_PROJECT_CANDIDATES}-candidate safety limit"
                            ));
                    }
                    let age_hours = SystemTime::now()
                        .duration_since(summary.latest_modified)
                        .unwrap_or_default()
                        .as_secs()
                        / 3600;
                    candidates.push(Candidate {
                            category: "project-artifacts".into(),
                            resource: artifact_path.display().to_string(),
                            path: Some(artifact_path.clone()),
                            size_bytes: Some(summary.size_bytes),
                            age_hours: Some(age_hours),
                            risk: "rebuildable project artifact".into(),
                            reason: format!(
                                "known generated directory in a selected project root; all contents are at least {minimum_age_hours} hours old and no open files were found"
                            ),
                            identity: Some(FileIdentity::from_metadata(&artifact_metadata)),
                        });
                }
            }
            if depth >= MAX_PROJECT_DEPTH {
                continue;
            }
            for entry in entries {
                let name = entry.file_name();
                if name == ".git" || PROJECT_ARTIFACTS.iter().any(|artifact| name == *artifact) {
                    continue;
                }
                let path = entry.path();
                let metadata = match fs::symlink_metadata(&path) {
                    Ok(metadata) => metadata,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                    Err(error) if error.kind() == io::ErrorKind::PermissionDenied => continue,
                    Err(error) => {
                        return Err(error)
                            .with_context(|| format!("inspect project path {}", path.display()))
                    }
                };
                if metadata.file_type().is_symlink()
                    || !metadata.is_dir()
                    || file_uid(&metadata) != current_uid()
                    || file_device(&metadata) != root_device
                {
                    continue;
                }
                pending.push((path, depth + 1));
            }
        }
    }
    Ok(candidates)
}

struct ProjectArtifactSummary {
    size_bytes: u64,
    latest_modified: SystemTime,
    entries_scanned: usize,
}

fn inspect_project_artifact(
    path: &Path,
    root_device: u64,
) -> Result<Option<ProjectArtifactSummary>> {
    let mut pending = vec![(path.to_path_buf(), 0usize)];
    let mut latest_modified = SystemTime::UNIX_EPOCH;
    let mut size_bytes = 0u64;
    let mut entries_seen = 0usize;
    while let Some((directory, depth)) = pending.pop() {
        if depth > 64 {
            return Ok(None);
        }
        let metadata = fs::symlink_metadata(&directory)
            .with_context(|| format!("inspect artifact {}", directory.display()))?;
        if metadata.file_type().is_symlink()
            || !metadata.is_dir()
            || file_uid(&metadata) != current_uid()
            || file_device(&metadata) != root_device
        {
            return Ok(None);
        }
        latest_modified = latest_modified.max(
            metadata
                .modified()
                .with_context(|| format!("read timestamp for {}", directory.display()))?,
        );
        let entries = fs::read_dir(&directory)
            .with_context(|| format!("read artifact {}", directory.display()))?;
        for entry in entries {
            entries_seen += 1;
            if entries_seen > MAX_PROJECT_ENTRIES {
                return Err(anyhow!(
                    "artifact scan reached its {MAX_PROJECT_ENTRIES}-entry safety limit"
                ));
            }
            let entry = entry?;
            let child = entry.path();
            let child_metadata = fs::symlink_metadata(&child)
                .with_context(|| format!("inspect artifact entry {}", child.display()))?;
            if child_metadata.file_type().is_symlink()
                || file_uid(&child_metadata) != current_uid()
                || file_device(&child_metadata) != root_device
            {
                return Ok(None);
            }
            latest_modified = latest_modified.max(
                child_metadata
                    .modified()
                    .with_context(|| format!("read timestamp for {}", child.display()))?,
            );
            if child_metadata.is_dir() {
                pending.push((child, depth + 1));
            } else if child_metadata.is_file() {
                size_bytes = size_bytes.saturating_add(child_metadata.len());
            } else {
                return Ok(None);
            }
        }
    }
    Ok(Some(ProjectArtifactSummary {
        size_bytes,
        latest_modified,
        entries_scanned: entries_seen,
    }))
}

fn project_artifact_open(path: &Path) -> Result<bool> {
    let lsof = catalog::find_executable("lsof").ok_or_else(|| anyhow!("lsof unavailable"))?;
    let output = Command::new(lsof)
        .args(["-t", "+D"])
        .arg(path)
        .output()
        .context("run lsof to check project artifact usage")?;
    if output.status.success() && output.stderr.is_empty() {
        return Ok(!output.stdout.is_empty());
    }
    if output.status.code() == Some(1) && output.stderr.is_empty() {
        return Ok(false);
    }
    Err(anyhow!(
        "lsof could not verify whether project artifact {} is in use",
        path.display()
    ))
}

fn browser_cache_roots() -> Vec<PathBuf> {
    let Some(cache_dir) = dirs::cache_dir() else {
        return Vec::new();
    };
    let relative_paths: &[&str] = match std::env::consts::OS {
        "linux" => &[
            "google-chrome",
            "chromium",
            "BraveSoftware/Brave-Browser",
            "microsoft-edge",
            "mozilla/firefox",
        ],
        "macos" => &[
            "Google/Chrome",
            "Chromium",
            "com.brave.Browser",
            "Microsoft Edge",
            "Firefox",
        ],
        _ => &[],
    };
    relative_paths
        .iter()
        .map(|relative| cache_dir.join(relative))
        .collect()
}

pub fn scan_browser_caches_from(
    paths: &[PathBuf],
    cutoff: SystemTime,
    minimum_age_hours: u32,
    open_check: impl Fn(&Path) -> Result<bool>,
) -> Result<Vec<Candidate>> {
    let mut candidates = Vec::new();
    let mut entries_seen = 0usize;
    for path in paths {
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error).with_context(|| format!("inspect {}", path.display())),
        };
        if metadata.file_type().is_symlink()
            || !metadata.is_dir()
            || file_uid(&metadata) != current_uid()
        {
            continue;
        }
        let canonical = path
            .canonicalize()
            .with_context(|| format!("resolve browser cache {}", path.display()))?;
        let Some(summary) = inspect_project_artifact(&canonical, file_device(&metadata))? else {
            continue;
        };
        entries_seen = entries_seen.saturating_add(summary.entries_scanned);
        if entries_seen > MAX_PROJECT_ENTRIES {
            return Err(anyhow!(
                "browser scan reached its {MAX_PROJECT_ENTRIES}-entry safety limit"
            ));
        }
        if summary.latest_modified > cutoff || open_check(&canonical)? {
            continue;
        }
        if candidates.len() >= MAX_PROJECT_CANDIDATES {
            return Err(anyhow!(
                "browser scan reached its {MAX_PROJECT_CANDIDATES}-candidate safety limit"
            ));
        }
        candidates.push(Candidate {
                category: "browser-cache".into(),
                resource: canonical.display().to_string(),
                path: Some(canonical),
                size_bytes: Some(summary.size_bytes),
                age_hours: Some(
                    SystemTime::now()
                        .duration_since(summary.latest_modified)
                        .unwrap_or_default()
                        .as_secs()
                        / 3600,
                ),
                risk: "rebuildable browser cache".into(),
                reason: format!(
                    "recognized browser cache with no contents modified in at least {minimum_age_hours} hours; no open files were found"
                ),
                identity: Some(FileIdentity::from_metadata(&metadata)),
            });
    }
    Ok(candidates)
}

pub fn browser_cache_status() -> (bool, Option<String>) {
    for path in browser_cache_roots() {
        match fs::symlink_metadata(&path) {
            Ok(metadata)
                if !metadata.file_type().is_symlink()
                    && metadata.is_dir()
                    && file_uid(&metadata) == current_uid() =>
            {
                return (true, None);
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return (
                    false,
                    Some(format!(
                        "could not inspect browser cache {}: {error}",
                        path.display()
                    )),
                )
            }
        }
    }
    (
        false,
        Some("no supported browser cache directory was found".into()),
    )
}

pub fn scan_trash_items(
    root: &Path,
    cutoff: SystemTime,
    minimum_age_hours: u32,
    open_check: impl Fn(&Path) -> Result<bool>,
) -> Result<Vec<Candidate>> {
    ensure_owned_real_directory(root, "Trash")?;
    let files_dir = root.join("files");
    let info_dir = root.join("info");
    ensure_owned_real_directory(&files_dir, "Trash files")?;
    ensure_owned_real_directory(&info_dir, "Trash info")?;
    let root_device = file_device(&fs::symlink_metadata(root)?);
    let files_device = file_device(&fs::symlink_metadata(&files_dir)?);
    let info_device = file_device(&fs::symlink_metadata(&info_dir)?);
    if files_device != root_device || info_device != root_device {
        return Err(anyhow!(
            "Trash files and metadata must be on the same filesystem as the Trash root"
        ));
    }
    let mut candidates = Vec::new();
    let mut entries_seen = 0usize;
    for entry in fs::read_dir(&files_dir).context("read user Trash files")? {
        entries_seen += 1;
        if entries_seen > MAX_PROJECT_ENTRIES {
            return Err(anyhow!(
                "Trash scan reached its {MAX_PROJECT_ENTRIES}-item safety limit"
            ));
        }
        let entry = entry?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)
            .with_context(|| format!("inspect trashed item {}", path.display()))?;
        if metadata.file_type().is_symlink()
            || !(metadata.is_file() || metadata.is_dir())
            || file_uid(&metadata) != current_uid()
            || file_device(&metadata) != files_device
        {
            continue;
        }
        let info_path = trash_info_path(&info_dir, &path)?;
        let Some(deleted_at) = trash_deletion_date(&info_path)? else {
            continue;
        };
        if deleted_at > cutoff {
            continue;
        }
        let Some(summary) = inspect_owned_tree(&path, files_device)? else {
            continue;
        };
        entries_seen = entries_seen.saturating_add(summary.entries_scanned);
        if entries_seen > MAX_PROJECT_ENTRIES {
            return Err(anyhow!(
                "Trash scan reached its {MAX_PROJECT_ENTRIES}-entry safety limit"
            ));
        }
        if summary.latest_modified > cutoff || open_check(&path)? || open_check(&info_path)? {
            continue;
        }
        if candidates.len() >= MAX_PROJECT_CANDIDATES {
            return Err(anyhow!(
                "Trash scan reached its {MAX_PROJECT_CANDIDATES}-candidate safety limit"
            ));
        }
        let age_hours = SystemTime::now()
            .duration_since(deleted_at)
            .unwrap_or_default()
            .as_secs()
            / 3600;
        candidates.push(Candidate {
                category: "trash-cleanup".into(),
                resource: path.display().to_string(),
                path: Some(path.clone()),
                size_bytes: Some(summary.size_bytes),
                age_hours: Some(age_hours),
                risk: "permanent deletion".into(),
                reason: format!(
                    "Freedesktop Trash metadata confirms deletion at least {minimum_age_hours} hours ago; item is not open"
                ),
                identity: Some(FileIdentity::from_metadata(&metadata)),
            });
    }
    Ok(candidates)
}

fn ensure_owned_real_directory(path: &Path, label: &str) -> Result<()> {
    let metadata =
        fs::symlink_metadata(path).with_context(|| format!("inspect {label} directory"))?;
    if metadata.file_type().is_symlink()
        || !metadata.is_dir()
        || file_uid(&metadata) != current_uid()
    {
        return Err(anyhow!("{label} path is not a real user-owned directory"));
    }
    Ok(())
}

fn trash_root() -> Result<PathBuf> {
    if std::env::consts::OS != "linux" {
        return Err(anyhow!(
            "age-based Trash cleanup is available only on Linux"
        ));
    }
    dirs::data_dir()
        .map(|path| path.join("Trash"))
        .ok_or_else(|| anyhow!("cannot locate the user data directory"))
}

pub fn trash_cleanup_available() -> bool {
    trash_root()
        .and_then(|root| {
            ensure_owned_real_directory(&root, "Trash")?;
            let files = root.join("files");
            let info = root.join("info");
            ensure_owned_real_directory(&files, "Trash files")?;
            ensure_owned_real_directory(&info, "Trash info")?;
            let root_device = file_device(&fs::symlink_metadata(&root)?);
            if file_device(&fs::symlink_metadata(&files)?) != root_device
                || file_device(&fs::symlink_metadata(&info)?) != root_device
            {
                return Err(anyhow!(
                    "Trash files and metadata are not on the same filesystem"
                ));
            }
            Ok(())
        })
        .is_ok()
}

fn trash_info_path(info_dir: &Path, item_path: &Path) -> Result<PathBuf> {
    let name = item_path
        .file_name()
        .ok_or_else(|| anyhow!("trashed item has no file name"))?;
    let mut name = OsString::from(name);
    name.push(".trashinfo");
    Ok(info_dir.join(name))
}

fn trash_deletion_date(info_path: &Path) -> Result<Option<SystemTime>> {
    let metadata = match fs::symlink_metadata(info_path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("inspect Trash metadata"),
    };
    if metadata.file_type().is_symlink()
        || !metadata.is_file()
        || file_uid(&metadata) != current_uid()
        || metadata.len() > 16 * 1024
    {
        return Ok(None);
    }
    let Some(parent) = info_path.parent() else {
        return Ok(None);
    };
    let parent_metadata = fs::symlink_metadata(parent)
        .with_context(|| format!("inspect Trash metadata directory {}", parent.display()))?;
    if parent_metadata.file_type().is_symlink()
        || !parent_metadata.is_dir()
        || file_uid(&parent_metadata) != current_uid()
        || file_device(&metadata) != file_device(&parent_metadata)
    {
        return Ok(None);
    }
    let contents = fs::read_to_string(info_path).context("read Trash metadata")?;
    let mut in_section = false;
    let mut original_path = None;
    let mut deletion_date = None;
    for line in contents.lines() {
        if line.starts_with('[') && line.ends_with(']') {
            in_section = line == "[Trash Info]";
            continue;
        }
        if !in_section {
            continue;
        }
        if let Some(value) = line.strip_prefix("Path=") {
            if original_path.replace(value).is_some() {
                return Ok(None);
            }
        } else if let Some(value) = line.strip_prefix("DeletionDate=") {
            if deletion_date.replace(value).is_some() {
                return Ok(None);
            }
        }
    }
    if original_path.map(str::is_empty).unwrap_or(true) {
        return Ok(None);
    }
    let Some(deletion_date) = deletion_date else {
        return Ok(None);
    };
    let Ok(local_date) = NaiveDateTime::parse_from_str(deletion_date, "%Y-%m-%dT%H:%M:%S") else {
        return Ok(None);
    };
    let Some(local_date) = Local.from_local_datetime(&local_date).single() else {
        return Ok(None);
    };
    let timestamp = local_date.with_timezone(&Utc).timestamp();
    let Ok(timestamp) = u64::try_from(timestamp) else {
        return Ok(None);
    };
    Ok(Some(
        SystemTime::UNIX_EPOCH + Duration::from_secs(timestamp),
    ))
}

fn inspect_owned_tree(path: &Path, root_device: u64) -> Result<Option<ProjectArtifactSummary>> {
    let metadata = fs::symlink_metadata(path)
        .with_context(|| format!("inspect trashed item {}", path.display()))?;
    if metadata.file_type().is_symlink()
        || file_uid(&metadata) != current_uid()
        || file_device(&metadata) != root_device
    {
        return Ok(None);
    }
    if metadata.is_dir() {
        inspect_project_artifact(path, root_device)
    } else if metadata.is_file() {
        Ok(Some(ProjectArtifactSummary {
            size_bytes: metadata.len(),
            latest_modified: metadata
                .modified()
                .with_context(|| format!("read timestamp for {}", path.display()))?,
            entries_scanned: 1,
        }))
    } else {
        Ok(None)
    }
}

fn trash_item_open(path: &Path) -> Result<bool> {
    let lsof = catalog::find_executable("lsof").ok_or_else(|| anyhow!("lsof unavailable"))?;
    let metadata = fs::symlink_metadata(path)
        .with_context(|| format!("inspect Trash item {}", path.display()))?;
    let mut command = Command::new(lsof);
    if metadata.is_dir() {
        command.args(["-t", "+D"]);
    } else {
        command.args(["-t", "--"]);
    }
    let output = command
        .arg(path)
        .output()
        .context("run lsof to check Trash item usage")?;
    if output.status.success() && output.stderr.is_empty() {
        return Ok(!output.stdout.is_empty());
    }
    if output.status.code() == Some(1) && output.stderr.is_empty() {
        return Ok(false);
    }
    Err(anyhow!(
        "lsof could not verify whether Trash item {} is in use",
        path.display()
    ))
}

fn scan_temp(root: &Path, age_hours: u32) -> Result<Vec<Candidate>> {
    if !cfg!(unix) {
        return Err(anyhow!(
            "temporary file cleanup is supported only on macOS and Linux"
        ));
    }
    let root = root
        .canonicalize()
        .with_context(|| format!("resolve {}", root.display()))?;
    let approved = Path::new("/tmp")
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from("/tmp"));
    if root != approved {
        return Err(anyhow!(
            "temporary scan root is not the OS temporary directory"
        ));
    }
    let cutoff = SystemTime::now() - Duration::from_secs(u64::from(age_hours) * 3600);
    scan_temp_from(&root, cutoff, age_hours, is_open)
}

pub fn scan_temp_from(
    root: &Path,
    cutoff: SystemTime,
    minimum_age_hours: u32,
    open_check: impl Fn(&Path) -> Result<bool>,
) -> Result<Vec<Candidate>> {
    let root_meta = fs::symlink_metadata(root).context("inspect temporary scan root")?;
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return Err(anyhow!("temporary scan root must be a real directory"));
    }
    let root_device = file_device(&root_meta);
    let mut pending = vec![(root.to_path_buf(), 0usize)];
    let mut found = Vec::new();
    let mut seen = 0usize;
    let mut open_checks = 0usize;
    while let Some((dir, depth)) = pending.pop() {
        if depth > 4 {
            continue;
        }
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => continue,
            Err(error) => return Err(error).with_context(|| format!("read {}", dir.display())),
        };
        for entry in entries {
            seen += 1;
            if seen > MAX_TEMP_ENTRIES {
                return Err(anyhow!(
                    "temporary scan reached its {MAX_TEMP_ENTRIES}-entry safety limit"
                ));
            }
            let entry = entry?;
            let path = entry.path();
            let meta = match fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) if error.kind() == io::ErrorKind::PermissionDenied => continue,
                Err(error) => {
                    return Err(error).with_context(|| format!("inspect {}", path.display()))
                }
            };
            if meta.file_type().is_symlink() || file_device(&meta) != root_device {
                continue;
            }
            if file_device(&meta) != root_device {
                continue;
            }
            if meta.is_dir() {
                pending.push((path, depth + 1));
                continue;
            }
            if !meta.is_file() || file_uid(&meta) != current_uid() {
                continue;
            }
            let modified = meta
                .modified()
                .context("read temporary file modification time")?;
            if modified > cutoff {
                continue;
            }
            open_checks += 1;
            if open_checks > MAX_TEMP_OPEN_CHECKS {
                return Err(anyhow!(
                    "temporary scan reached its {MAX_TEMP_OPEN_CHECKS}-candidate open-check limit"
                ));
            }
            match open_check(&path) {
                Ok(true) => continue,
                Ok(false) => {}
                Err(error) => {
                    return Err(error).with_context(|| {
                        format!("could not verify whether {} is open", path.display())
                    })
                }
            }
            let age = SystemTime::now()
                .duration_since(modified)
                .unwrap_or_default()
                .as_secs()
                / 3600;
            found.push(Candidate {
                category: "temp".into(),
                resource: path.display().to_string(),
                path: Some(path),
                size_bytes: Some(meta.len()),
                age_hours: Some(age),
                risk: "safe cache".into(),
                reason: format!(
                    "user-owned regular file older than {minimum_age_hours} hours; not open"
                ),
                identity: Some(FileIdentity::from_metadata(&meta)),
            });
        }
    }
    Ok(found)
}

fn is_open(path: &Path) -> Result<bool> {
    let lsof = catalog::find_executable("lsof").ok_or_else(|| anyhow!("lsof unavailable"))?;
    let output = Command::new(lsof)
        .args(["-t", "--"])
        .arg(path)
        .output()
        .context("run lsof to check whether temporary file is open")?;
    if output.status.success() {
        return Ok(!output.stdout.is_empty());
    }
    if output.status.code() == Some(1) && output.stderr.is_empty() {
        return Ok(false);
    }
    Err(anyhow!(
        "lsof could not verify whether {} is open",
        path.display()
    ))
}

fn scan_cache(category: &str, executable: &str, args: &[&str]) -> Result<Vec<Candidate>> {
    let (canonical, meta) = cache_location(executable, args)?;
    let home = dirs::home_dir().ok_or_else(|| anyhow!("cannot locate home directory"))?;
    if canonical == home || canonical == Path::new("/") {
        return Err(anyhow!("refusing to target a home or system root"));
    }
    let (size_bytes, reason) = if category == "pnpm-store" {
        (
            None,
            "pnpm prunes unreferenced packages; the reclaimable amount is unknown until it runs",
        )
    } else {
        let (size, complete) = directory_size(&canonical, MAX_CACHE_ENTRIES)?;
        (
            if complete { Some(size) } else { None },
            "native package/tool command clears this cache; cache contents may need to be downloaded again",
        )
    };
    let candidate = Candidate {
        category: category.into(),
        resource: canonical.display().to_string(),
        path: Some(canonical),
        size_bytes,
        age_hours: None,
        risk: "safe cache".into(),
        reason: reason.into(),
        identity: Some(FileIdentity::from_metadata(&meta)),
    };
    Ok(vec![candidate])
}

fn resolve_cache_executable(adapter: catalog::CacheAdapter) -> Result<&'static str> {
    adapter
        .executables
        .iter()
        .copied()
        .find(|name| catalog::find_executable(name).is_some())
        .ok_or_else(|| anyhow!("{} is unavailable", adapter.executables.join(" or ")))
}

fn cache_location(executable: &str, args: &[&str]) -> Result<(PathBuf, fs::Metadata)> {
    let output = command_output(executable, args)?;
    let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if value.is_empty() {
        return Err(anyhow!("{executable} returned an empty cache path"));
    }
    let path = PathBuf::from(value);
    let meta =
        fs::symlink_metadata(&path).with_context(|| format!("inspect cache {}", path.display()))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(anyhow!("cache path is not a real directory"));
    }
    if file_uid(&meta) != current_uid() {
        return Err(anyhow!("cache directory is not owned by the current user"));
    }
    let canonical = path.canonicalize().context("resolve cache path")?;
    Ok((canonical, meta))
}

fn verify_cache_candidate(category: &str, candidate: &Candidate) -> Result<()> {
    let adapter = catalog::cache_adapter(category)
        .ok_or_else(|| anyhow!("{category} is not a native cache category"))?;
    let executable = resolve_cache_executable(adapter)?;
    let (current_path, metadata) = cache_location(executable, adapter.path_args)?;
    if candidate.path.as_deref() != Some(current_path.as_path()) {
        return Err(anyhow!("configured cache path changed after preview"));
    }
    let expected = candidate
        .identity
        .as_ref()
        .ok_or_else(|| anyhow!("cache identity is unavailable"))?;
    if !expected.same_identity(&FileIdentity::from_metadata(&metadata)) {
        return Err(anyhow!("cache directory changed after preview"));
    }
    Ok(())
}

fn directory_size(root: &Path, max_entries: usize) -> Result<(u64, bool)> {
    let root_device = file_device(&fs::metadata(root)?);
    let mut pending = vec![root.to_path_buf()];
    let mut total = 0u64;
    let mut seen = 0usize;
    while let Some(dir) = pending.pop() {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => return Ok((0, false)),
            Err(error) => return Err(error.into()),
        };
        for entry in entries {
            seen += 1;
            if seen > max_entries {
                return Ok((0, false));
            }
            let entry = entry?;
            let meta = match fs::symlink_metadata(entry.path()) {
                Ok(meta) => meta,
                Err(_) => return Ok((0, false)),
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if file_device(&meta) != root_device {
                continue;
            }
            if meta.is_dir() {
                pending.push(entry.path());
            } else if meta.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    Ok((total, true))
}

fn trash_candidate() -> Result<Option<Candidate>> {
    let home = dirs::home_dir().ok_or_else(|| anyhow!("cannot locate home directory"))?;
    let path = match std::env::consts::OS {
        "macos" => home.join(".Trash"),
        "linux" => std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"))
            .join("Trash")
            .join("files"),
        _ => return Ok(None),
    };
    let Ok(meta) = fs::symlink_metadata(&path) else {
        return Ok(None);
    };
    if meta.file_type().is_symlink() || !meta.is_dir() || file_uid(&meta) != current_uid() {
        return Ok(None);
    }
    let (size, complete) = directory_size(&path, MAX_CACHE_ENTRIES)?;
    Ok(Some(Candidate {
        category: "trash-report".into(),
        resource: path.display().to_string(),
        path: Some(path),
        size_bytes: if complete { Some(size) } else { None },
        age_hours: None,
        risk: "report only".into(),
        reason: "Trash is measured only; no Trash entries are deleted automatically".into(),
        identity: None,
    }))
}

fn scan_dangling_images(age_hours: u32) -> Result<Vec<Candidate>> {
    let minimum_age = Some(Duration::from_secs(u64::from(age_hours) * 3600));
    let output = docker_command(&[
        "image",
        "ls",
        "-q",
        "--no-trunc",
        "--filter",
        "dangling=true",
    ])?;
    let ids = unique_lines(&output.stdout);
    inspect_images(ids, minimum_age)
}

fn scan_old_images(age_hours: u32) -> Result<Vec<Candidate>> {
    let output = docker_command(&["image", "ls", "-q", "--no-trunc"])?;
    let ids = unique_lines(&output.stdout);
    if ids.len() > MAX_DOCKER_OBJECTS {
        return Err(anyhow!(
            "image scan exceeds the {MAX_DOCKER_OBJECTS}-image safety limit"
        ));
    }
    let containers = docker_command(&["container", "ls", "-aq", "--no-trunc"])?;
    let container_ids = unique_lines(&containers.stdout);
    if container_ids.len() > MAX_DOCKER_OBJECTS {
        return Err(anyhow!(
            "container reference scan exceeds the {MAX_DOCKER_OBJECTS}-container safety limit"
        ));
    }
    let mut used = HashSet::new();
    for id in container_ids {
        let output = docker_command(&["container", "inspect", "--format", "{{.Image}}", &id])?;
        used.insert(String::from_utf8_lossy(&output.stdout).trim().to_string());
    }
    let cutoff = SystemTime::now() - Duration::from_secs(u64::from(age_hours) * 3600);
    let mut candidates = Vec::new();
    for id in ids {
        let output = docker_command(&[
            "image",
            "inspect",
            "--format",
            "{{.Id}}|{{.Created}}|{{.Size}}",
            &id,
        ])?;
        let line = String::from_utf8_lossy(&output.stdout);
        let fields: Vec<&str> = line.trim().split('|').collect();
        if fields.len() != 3 {
            continue;
        }
        let (image_id, created, size) = (fields[0], fields[1], fields[2]);
        if used.contains(image_id) {
            continue;
        }
        let Ok(created_at) = DateTime::parse_from_rfc3339(created) else {
            continue;
        };
        if created_at.timestamp()
            >= cutoff
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64
        {
            continue;
        }
        let bytes = size.parse::<u64>().ok();
        candidates.push(docker_candidate(
            "docker-old-images",
            image_id,
            bytes,
            Utc::now()
                .timestamp()
                .saturating_sub(created_at.timestamp())
                .max(0) as u64
                / 3600,
            "unused image older than configured retention; shared layers make size approximate",
        ));
    }
    Ok(candidates)
}

fn inspect_images(ids: Vec<String>, minimum_age: Option<Duration>) -> Result<Vec<Candidate>> {
    if ids.len() > MAX_DOCKER_OBJECTS {
        return Err(anyhow!(
            "image scan exceeds the {MAX_DOCKER_OBJECTS}-image safety limit"
        ));
    }
    let cutoff = SystemTime::now()
        .checked_sub(minimum_age.unwrap_or_default())
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let mut candidates = Vec::new();
    for id in ids {
        let output = docker_command(&[
            "image",
            "inspect",
            "--format",
            "{{.Id}}|{{.Created}}|{{.Size}}",
            &id,
        ])?;
        let line = String::from_utf8_lossy(&output.stdout);
        let fields: Vec<&str> = line.trim().split('|').collect();
        if fields.len() != 3 {
            continue;
        }
        let Ok(created) = DateTime::parse_from_rfc3339(fields[1]) else {
            continue;
        };
        if SystemTime::UNIX_EPOCH + Duration::from_secs(created.timestamp().max(0) as u64) > cutoff
        {
            continue;
        }
        candidates.push(docker_candidate(
            "docker-dangling-images",
            fields[0],
            fields[2].parse::<u64>().ok(),
            Utc::now()
                .timestamp()
                .saturating_sub(created.timestamp())
                .max(0) as u64
                / 3600,
            "dangling image older than the configured age; shared layers make size approximate",
        ));
    }
    Ok(candidates)
}

fn scan_old_containers(age_hours: u32) -> Result<Vec<Candidate>> {
    let mut ids = Vec::new();
    for status in ["exited", "created", "dead"] {
        let output = docker_command(&[
            "container",
            "ls",
            "-aq",
            "--no-trunc",
            "--filter",
            &format!("status={status}"),
        ])?;
        ids.extend(unique_lines(&output.stdout));
    }
    ids.sort();
    ids.dedup();
    if ids.len() > MAX_DOCKER_OBJECTS {
        return Err(anyhow!(
            "container scan exceeds the {MAX_DOCKER_OBJECTS}-container safety limit"
        ));
    }
    let cutoff = SystemTime::now() - Duration::from_secs(u64::from(age_hours) * 3600);
    let mut candidates = Vec::new();
    for id in ids {
        let output = docker_command(&[
            "container",
            "inspect",
            "--size",
            "--format",
            "{{.Id}}|{{.Created}}|{{.SizeRw}}",
            &id,
        ])?;
        let line = String::from_utf8_lossy(&output.stdout);
        let fields: Vec<&str> = line.trim().split('|').collect();
        if fields.len() != 3 {
            continue;
        }
        let Ok(created) = DateTime::parse_from_rfc3339(fields[1]) else {
            continue;
        };
        if SystemTime::UNIX_EPOCH + Duration::from_secs(created.timestamp().max(0) as u64) > cutoff
        {
            continue;
        }
        candidates.push(docker_candidate(
            "docker-old-containers",
            fields[0],
            fields[2].parse::<u64>().ok(),
            Utc::now()
                .timestamp()
                .saturating_sub(created.timestamp())
                .max(0) as u64
                / 3600,
            "stopped container older than configured retention",
        ));
    }
    Ok(candidates)
}

fn scan_builder_cache(age_hours: u32) -> Result<Vec<Candidate>> {
    let output = docker_command(&["buildx", "du", "--format=json"])?;
    let cutoff = Utc::now() - chrono::Duration::hours(i64::from(age_hours));
    let mut candidates = Vec::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if line.trim().is_empty() {
            continue;
        }
        let value: serde_json::Value = serde_json::from_str(line)
            .context("Docker builder disk-usage output was not valid JSON")?;
        let id = value.get("ID").and_then(|v| v.as_str()).unwrap_or_default();
        let created = value
            .get("CreatedAt")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let last_used = value
            .get("LastUsedAt")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if value.get("Reclaimable").and_then(|v| v.as_bool()) != Some(true) {
            continue;
        }
        let size = value
            .get("Size")
            .and_then(|v| v.as_str())
            .and_then(|value| value.parse::<u64>().ok());
        let Some(created) = parse_docker_time(created) else {
            continue;
        };
        let Some(last_used) = parse_docker_time(last_used) else {
            continue;
        };
        if created > cutoff || last_used > cutoff {
            continue;
        }
        let age = Utc::now()
            .signed_duration_since(last_used)
            .num_hours()
            .max(0) as u64;
        candidates.push(docker_candidate(
            "docker-builder-cache",
            id,
            size,
            age,
            "builder cache record not used since the configured age threshold",
        ));
    }
    Ok(candidates)
}

fn parse_docker_time(value: &str) -> Option<DateTime<Utc>> {
    if value.is_empty() || value == "N/A" {
        return None;
    }
    DateTime::parse_from_rfc3339(value)
        .map(|date| date.with_timezone(&Utc))
        .ok()
        .or_else(|| {
            ["%Y-%m-%d %H:%M:%S %z %Z", "%Y-%m-%d %H:%M:%S %z"]
                .iter()
                .find_map(|format| {
                    DateTime::parse_from_str(value, format)
                        .ok()
                        .map(|date| date.with_timezone(&Utc))
                })
        })
}

fn docker_candidate(
    category: &str,
    id: &str,
    size: Option<u64>,
    age_hours: u64,
    reason: &str,
) -> Candidate {
    Candidate {
        category: category.into(),
        resource: id.into(),
        path: None,
        size_bytes: size,
        age_hours: Some(age_hours),
        risk: "review required".into(),
        reason: reason.into(),
        identity: None,
    }
}

pub fn docker_status() -> (bool, Option<String>) {
    if !matches!(std::env::consts::OS, "linux" | "macos") {
        return (
            false,
            Some("Docker cleanup is supported only on macOS and Linux".into()),
        );
    }
    let Some(docker) = catalog::find_executable("docker") else {
        return (false, Some("docker was not found".into()));
    };
    let context = Command::new(&docker)
        .args([
            "context",
            "inspect",
            "--format",
            "{{(index .Endpoints \"docker\").Host}}",
        ])
        .output();
    let Ok(context) = context else {
        return (
            false,
            Some("could not inspect active Docker context".into()),
        );
    };
    if !context.status.success() {
        return (
            false,
            Some("could not inspect active Docker context".into()),
        );
    }
    let endpoint = String::from_utf8_lossy(&context.stdout).trim().to_string();
    if !(endpoint.starts_with("unix://") || endpoint.starts_with("npipe://")) {
        return (
            false,
            Some(format!("remote Docker context {endpoint:?} is report-only")),
        );
    }
    match Command::new(docker)
        .args(["info", "--format", "{{.ID}}"])
        .output()
    {
        Ok(info) if info.status.success() => (true, None),
        _ => (false, Some("local Docker daemon is unavailable".into())),
    }
}

pub fn docker_builder_status() -> (bool, Option<String>) {
    let (available, reason) = docker_status();
    if !available {
        return (false, reason);
    }
    match docker_command(&["buildx", "du", "--format=json"]) {
        Ok(_) => (true, None),
        Err(error) => (
            false,
            Some(format!(
                "safe builder-cache preview is unavailable: {error}"
            )),
        ),
    }
}

fn docker_command(args: &[&str]) -> Result<Output> {
    if !docker_status().0 {
        return Err(anyhow!(
            "local Docker daemon is unavailable or the context is remote"
        ));
    }
    let docker =
        catalog::find_executable("docker").ok_or_else(|| anyhow!("docker was not found"))?;
    let output = Command::new(docker)
        .args(args)
        .output()
        .context("run Docker command")?;
    if !output.status.success() {
        return Err(anyhow!(
            "Docker command failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output)
}

#[cfg(unix)]
fn file_device(metadata: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    metadata.dev()
}

#[cfg(not(unix))]
fn file_device(_: &fs::Metadata) -> u64 {
    0
}

fn unique_lines(bytes: &[u8]) -> Vec<String> {
    let mut seen = HashSet::new();
    String::from_utf8_lossy(bytes)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && seen.insert((*line).to_string()))
        .map(str::to_string)
        .collect()
}

pub fn execute(policy: &Policy, candidates: &[Candidate]) -> Vec<Outcome> {
    let mut outcomes = Vec::new();
    let mut seen = HashSet::new();
    if let Err(error) = crate::config::require_unprivileged() {
        return policy
            .categories
            .iter()
            .map(|category| Outcome {
                category: category.clone(),
                status: "failed".into(),
                previewed_candidates: 0,
                estimated_reclaimed_bytes: None,
                detail: Some(error.to_string()),
            })
            .collect();
    }
    for category in &policy.categories {
        if !seen.insert(category) {
            continue;
        }
        let matching: Vec<&Candidate> = candidates
            .iter()
            .filter(|item| &item.category == category)
            .collect();
        if matching.is_empty() {
            outcomes.push(Outcome {
                category: category.clone(),
                status: "no_candidates".into(),
                previewed_candidates: 0,
                estimated_reclaimed_bytes: Some(0),
                detail: None,
            });
            continue;
        }
        match clean_category(category, policy, &matching) {
            Ok(outcome) => outcomes.push(outcome),
            Err(error) => outcomes.push(Outcome {
                category: category.clone(),
                status: "failed".into(),
                previewed_candidates: 0,
                estimated_reclaimed_bytes: None,
                detail: Some(error.to_string()),
            }),
        }
    }
    outcomes
}

fn clean_category(category: &str, policy: &Policy, candidates: &[&Candidate]) -> Result<Outcome> {
    let mut detail = "reclaimed size is an estimate based on pre-cleanup sizes".to_string();
    let (previewed_candidates, reclaimed) = match category {
        "temp" => {
            let mut bytes = 0u64;
            for candidate in candidates {
                let Some(path) = &candidate.path else {
                    continue;
                };
                let Some(identity) = &candidate.identity else {
                    continue;
                };
                if !verify_file(
                    path,
                    identity,
                    policy.age_hours.get(category).copied().unwrap_or(168),
                )? {
                    continue;
                }
                if is_open(path)? {
                    continue;
                }
                fs::remove_file(path).with_context(|| format!("remove {}", path.display()))?;
                bytes = bytes.saturating_add(identity.len);
            }
            (candidates.len(), Some(bytes))
        }
        "npm-cache" | "pip-cache" | "go-build-cache" | "pnpm-store" | "uv-cache"
        | "yarn-classic-cache" => {
            let adapter = catalog::cache_adapter(category)
                .ok_or_else(|| anyhow!("cache adapter is missing for {category}"))?;
            verify_cache_candidate(category, candidates[0])?;
            let output = run_native_cache(resolve_cache_executable(adapter)?, adapter.clean_args)?;
            if category == "pnpm-store" {
                detail = if output.is_empty() {
                    "pnpm pruned unreferenced packages; exact reclaimed size is unknown".into()
                } else {
                    format!("pnpm prune result: {output}")
                };
                (1, None)
            } else {
                if !output.is_empty() {
                    detail = format!("{detail}; command output: {output}");
                }
                (1, candidates.first().and_then(|item| item.size_bytes))
            }
        }
        "project-artifacts" => {
            let mut reclaimed = 0u64;
            let mut skipped = 0usize;
            for candidate in candidates {
                let Some(path) = &candidate.path else {
                    skipped += 1;
                    continue;
                };
                let Some(identity) = &candidate.identity else {
                    skipped += 1;
                    continue;
                };
                if !verify_project_candidate(
                    path,
                    identity,
                    candidate.size_bytes,
                    policy,
                    policy.age_hours.get(category).copied().unwrap_or(168),
                )? {
                    skipped += 1;
                    continue;
                }
                fs::remove_dir_all(path)
                    .with_context(|| format!("remove project artifact {}", path.display()))?;
                reclaimed = reclaimed.saturating_add(candidate.size_bytes.unwrap_or_default());
            }
            if skipped > 0 {
                detail = format!(
                    "revalidated before deletion; {skipped} candidate(s) changed, became active, or could not be verified"
                );
            }
            (candidates.len(), Some(reclaimed))
        }
        "browser-cache" => {
            let mut reclaimed = 0u64;
            let mut skipped = 0usize;
            for candidate in candidates {
                let (Some(path), Some(identity)) = (&candidate.path, &candidate.identity) else {
                    skipped += 1;
                    continue;
                };
                if !verify_browser_cache_candidate(
                    path,
                    identity,
                    candidate.size_bytes,
                    policy.age_hours.get(category).copied().unwrap_or(168),
                )? {
                    skipped += 1;
                    continue;
                }
                fs::remove_dir_all(path)
                    .with_context(|| format!("remove browser cache {}", path.display()))?;
                reclaimed = reclaimed.saturating_add(candidate.size_bytes.unwrap_or_default());
            }
            if skipped > 0 {
                detail = format!(
                    "revalidated before deletion; {skipped} cache(s) changed, became active, or could not be verified"
                );
            }
            (candidates.len(), Some(reclaimed))
        }
        "trash-cleanup" => {
            let mut reclaimed = 0u64;
            let mut skipped = 0usize;
            for candidate in candidates {
                let (Some(path), Some(identity)) = (&candidate.path, &candidate.identity) else {
                    skipped += 1;
                    continue;
                };
                let Some(info_path) = verify_trash_candidate(
                    path,
                    identity,
                    candidate.size_bytes,
                    policy.age_hours.get(category).copied().unwrap_or(168),
                )?
                else {
                    skipped += 1;
                    continue;
                };
                let metadata = fs::symlink_metadata(path)
                    .with_context(|| format!("inspect Trash item {}", path.display()))?;
                if metadata.is_dir() {
                    fs::remove_dir_all(path)
                        .with_context(|| format!("remove Trash item {}", path.display()))?;
                } else {
                    fs::remove_file(path)
                        .with_context(|| format!("remove Trash item {}", path.display()))?;
                }
                fs::remove_file(&info_path)
                    .with_context(|| format!("remove Trash metadata {}", info_path.display()))?;
                reclaimed = reclaimed.saturating_add(candidate.size_bytes.unwrap_or_default());
            }
            detail = format!(
                "permanently removed only old items with valid Freedesktop deletion dates; {skipped} item(s) changed or could not be verified"
            );
            (candidates.len(), Some(reclaimed))
        }
        "docker-dangling-images" => {
            let age = age_filter(policy, category);
            docker_command(&["image", "prune", "--filter", &age, "--force"])?;
            (
                candidates.len(),
                candidates
                    .iter()
                    .map(|item| item.size_bytes)
                    .try_fold(0u64, |sum, value| value.map(|v| sum.saturating_add(v))),
            )
        }
        "docker-old-images" => {
            let age = age_filter(policy, category);
            docker_command(&["image", "prune", "--all", "--filter", &age, "--force"])?;
            (
                candidates.len(),
                candidates
                    .iter()
                    .map(|item| item.size_bytes)
                    .try_fold(0u64, |sum, value| value.map(|v| sum.saturating_add(v))),
            )
        }
        "docker-old-containers" => {
            let age = age_filter(policy, category);
            docker_command(&["container", "prune", "--filter", &age, "--force"])?;
            (
                candidates.len(),
                candidates
                    .iter()
                    .map(|item| item.size_bytes)
                    .try_fold(0u64, |sum, value| value.map(|v| sum.saturating_add(v))),
            )
        }
        "docker-builder-cache" => {
            let age = age_filter(policy, category);
            docker_command(&["builder", "prune", "--all", "--filter", &age, "--force"])?;
            (
                candidates.len(),
                candidates
                    .iter()
                    .map(|item| item.size_bytes)
                    .try_fold(0u64, |sum, value| value.map(|v| sum.saturating_add(v))),
            )
        }
        _ => return Err(anyhow!("cleanup is not supported for category {category}")),
    };
    Ok(Outcome {
        category: category.into(),
        status: "cleaned".into(),
        previewed_candidates,
        estimated_reclaimed_bytes: reclaimed,
        detail: Some(detail),
    })
}

fn age_filter(policy: &Policy, category: &str) -> String {
    format!(
        "until={}h",
        policy.age_hours.get(category).copied().unwrap_or(168)
    )
}

fn run_native_cache(executable: &str, args: &[&str]) -> Result<String> {
    let binary = catalog::find_executable(executable)
        .ok_or_else(|| anyhow!("{executable} is unavailable"))?;
    let home = dirs::home_dir().ok_or_else(|| anyhow!("cannot locate home directory"))?;
    let output = Command::new(binary)
        .args(args)
        .current_dir(home)
        .env("COREPACK_ENABLE_NETWORK", "0")
        .env("COREPACK_ENABLE_AUTO_PIN", "0")
        .output()
        .with_context(|| format!("run {executable} cache cleanup"))?;
    if !output.status.success() {
        return Err(anyhow!(
            "{executable} cache cleanup failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn verify_file(path: &Path, expected: &FileIdentity, age_hours: u32) -> Result<bool> {
    let root = Path::new("/tmp")
        .canonicalize()
        .context("resolve temporary root")?;
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("candidate has no parent"))?
        .canonicalize()?;
    if !parent.starts_with(root) {
        return Ok(false);
    }

    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    if meta.file_type().is_symlink() || !meta.is_file() || file_uid(&meta) != current_uid() {
        return Ok(false);
    }
    let current = FileIdentity::from_metadata(&meta);
    if current.uid != expected.uid
        || current.len != expected.len
        || current.modified != expected.modified
        || cfg!(unix) && !current.same_inode(expected)
    {
        return Ok(false);
    }
    let threshold = Duration::from_secs(u64::from(age_hours) * 3600);
    Ok(SystemTime::now()
        .duration_since(current.modified)
        .unwrap_or_default()
        >= threshold)
}

fn verify_project_candidate(
    path: &Path,
    expected: &FileIdentity,
    expected_size: Option<u64>,
    policy: &Policy,
    age_hours: u32,
) -> Result<bool> {
    let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
        return Ok(false);
    };
    if !PROJECT_ARTIFACTS.contains(&name) {
        return Ok(false);
    }
    let candidate_path = path;
    let path = match candidate_path.canonicalize() {
        Ok(canonical) if canonical == candidate_path => canonical,
        Ok(_) => return Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error).context("resolve project artifact before cleanup"),
    };
    let mut belongs_to_root = false;
    for root in &policy.project_roots {
        let canonical = root
            .canonicalize()
            .with_context(|| format!("resolve configured project root {}", root.display()))?;
        if path.starts_with(canonical) {
            belongs_to_root = true;
            break;
        }
    }
    if !belongs_to_root {
        return Ok(false);
    }
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("project artifact has no project directory"))?;
    let project_entries = fs::read_dir(parent)
        .with_context(|| format!("read project directory {}", parent.display()))?
        .collect::<std::io::Result<Vec<_>>>()
        .with_context(|| format!("read project entries in {}", parent.display()))?;
    let project_marker_found = has_project_marker(&project_entries)?;
    if !project_marker_found {
        return Ok(false);
    }
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error).context("inspect project artifact before cleanup"),
    };
    if metadata.file_type().is_symlink()
        || !metadata.is_dir()
        || file_uid(&metadata) != current_uid()
    {
        return Ok(false);
    }
    let current = FileIdentity::from_metadata(&metadata);
    if current.uid != expected.uid
        || current.len != expected.len
        || current.modified != expected.modified
        || cfg!(unix) && !current.same_inode(expected)
    {
        return Ok(false);
    }
    let Some(summary) = inspect_project_artifact(&path, file_device(&metadata))? else {
        return Ok(false);
    };
    if Some(summary.size_bytes) != expected_size {
        return Ok(false);
    }
    let threshold = Duration::from_secs(u64::from(age_hours) * 3600);
    if SystemTime::now()
        .duration_since(summary.latest_modified)
        .unwrap_or_default()
        < threshold
    {
        return Ok(false);
    }
    if project_artifact_open(&path)? {
        return Ok(false);
    }
    Ok(true)
}

fn verify_browser_cache_candidate(
    candidate_path: &Path,
    expected: &FileIdentity,
    expected_size: Option<u64>,
    age_hours: u32,
) -> Result<bool> {
    let path = match candidate_path.canonicalize() {
        Ok(path) if path == candidate_path => path,
        Ok(_) => return Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error).context("resolve browser cache before cleanup"),
    };
    let mut recognized = false;
    for root in browser_cache_roots() {
        match root.canonicalize() {
            Ok(canonical) if canonical == path => recognized = true,
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).context("resolve recognized browser cache"),
        }
    }
    if !recognized {
        return Ok(false);
    }
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error).context("inspect browser cache before cleanup"),
    };
    if metadata.file_type().is_symlink()
        || !metadata.is_dir()
        || file_uid(&metadata) != current_uid()
    {
        return Ok(false);
    }
    let current = FileIdentity::from_metadata(&metadata);
    if current.uid != expected.uid
        || current.len != expected.len
        || current.modified != expected.modified
        || cfg!(unix) && !current.same_inode(expected)
    {
        return Ok(false);
    }
    let Some(summary) = inspect_project_artifact(&path, file_device(&metadata))? else {
        return Ok(false);
    };
    if Some(summary.size_bytes) != expected_size
        || SystemTime::now()
            .duration_since(summary.latest_modified)
            .unwrap_or_default()
            < Duration::from_secs(u64::from(age_hours) * 3600)
    {
        return Ok(false);
    }
    if project_artifact_open(&path)? {
        return Ok(false);
    }
    Ok(true)
}

fn verify_trash_candidate(
    candidate_path: &Path,
    expected: &FileIdentity,
    expected_size: Option<u64>,
    age_hours: u32,
) -> Result<Option<PathBuf>> {
    let root = trash_root()?;
    ensure_owned_real_directory(&root, "Trash")?;
    let files_dir = root.join("files");
    let info_dir = root.join("info");
    ensure_owned_real_directory(&files_dir, "Trash files")?;
    ensure_owned_real_directory(&info_dir, "Trash info")?;
    let root_device = file_device(&fs::symlink_metadata(&root)?);
    let canonical_files = files_dir
        .canonicalize()
        .context("resolve user Trash files directory")?;
    if file_device(&fs::symlink_metadata(&files_dir)?) != root_device
        || file_device(&fs::symlink_metadata(&info_dir)?) != root_device
    {
        return Ok(None);
    }
    let path = match candidate_path.canonicalize() {
        Ok(path) if path == candidate_path => path,
        Ok(_) => return Ok(None),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("resolve Trash item before cleanup"),
    };
    if path.parent() != Some(canonical_files.as_path()) {
        return Ok(None);
    }
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("inspect Trash item before cleanup"),
    };
    if metadata.file_type().is_symlink()
        || !(metadata.is_file() || metadata.is_dir())
        || file_uid(&metadata) != current_uid()
    {
        return Ok(None);
    }
    let current = FileIdentity::from_metadata(&metadata);
    if current.uid != expected.uid
        || current.len != expected.len
        || current.modified != expected.modified
        || cfg!(unix) && !current.same_inode(expected)
    {
        return Ok(None);
    }
    let info_path = trash_info_path(&info_dir, &path)?;
    let Some(deleted_at) = trash_deletion_date(&info_path)? else {
        return Ok(None);
    };
    let minimum_age = Duration::from_secs(u64::from(age_hours) * 3600);
    if SystemTime::now()
        .duration_since(deleted_at)
        .unwrap_or_default()
        < minimum_age
    {
        return Ok(None);
    }
    let Some(summary) = inspect_owned_tree(&path, file_device(&fs::symlink_metadata(&files_dir)?))?
    else {
        return Ok(None);
    };
    if Some(summary.size_bytes) != expected_size
        || SystemTime::now()
            .duration_since(summary.latest_modified)
            .unwrap_or_default()
            < minimum_age
        || trash_item_open(&path)?
        || trash_item_open(&info_path)?
    {
        return Ok(None);
    }
    Ok(Some(info_path))
}

fn file_uid(metadata: &fs::Metadata) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        metadata.uid()
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        0
    }
}

fn current_uid() -> u32 {
    #[cfg(unix)]
    {
        unsafe { libc::getuid() }
    }
    #[cfg(not(unix))]
    {
        u32::MAX
    }
}

impl FileIdentity {
    fn from_metadata(metadata: &fs::Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Self {
            uid: file_uid(metadata),
            len: metadata.len(),
            modified: metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            #[cfg(unix)]
            dev: metadata.dev(),
            #[cfg(unix)]
            ino: metadata.ino(),
        }
    }

    #[cfg(unix)]
    fn same_inode(&self, other: &Self) -> bool {
        self.dev == other.dev && self.ino == other.ino
    }

    fn same_identity(&self, other: &Self) -> bool {
        if self.uid != other.uid || self.len != other.len || self.modified != other.modified {
            return false;
        }
        #[cfg(unix)]
        {
            self.same_inode(other)
        }
        #[cfg(not(unix))]
        {
            true
        }
    }
}

fn command_output(executable: &str, args: &[&str]) -> Result<Output> {
    let binary = catalog::find_executable(executable)
        .ok_or_else(|| anyhow!("{executable} is unavailable"))?;
    let output = Command::new(binary)
        .args(args)
        .current_dir(dirs::home_dir().ok_or_else(|| anyhow!("cannot locate home directory"))?)
        .env("COREPACK_ENABLE_NETWORK", "0")
        .env("COREPACK_ENABLE_AUTO_PIN", "0")
        .output()
        .with_context(|| format!("run {executable}"))?;
    if !output.status.success() {
        return Err(anyhow!(
            "{executable} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output)
}
