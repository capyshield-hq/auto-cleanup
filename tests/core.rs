use capyclean::{
    catalog, cleanup,
    config::{acquire_exclusive_lock, valid_time, Config, Policy, CONFIG_VERSION},
};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Write,
    process::Command,
    time::{Duration, SystemTime},
};

#[test]
fn cli_help_includes_self_update_command() {
    let output = Command::new(env!("CARGO_BIN_EXE_capyclean"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("update"));
}

#[test]
fn schedule_time_requires_a_valid_zero_padded_clock_time() {
    assert!(valid_time("03:00"));
    assert!(valid_time("23:59"));
    assert!(!valid_time("24:00"));
    assert!(!valid_time("3:00"));
    assert!(!valid_time("03:60"));
}

#[test]
fn older_policies_deserialize_without_project_roots() {
    let policy: capyclean::config::Policy = serde_json::from_str(
        r#"{"name":"daily","categories":[],"age_hours":{},"approved_at":"previous"}"#,
    )
    .unwrap();
    assert!(policy.project_roots.is_empty());
}

#[test]
fn role_suggestions_are_deduplicated() {
    let profiles = vec!["software".to_string(), "mobile".to_string()];
    assert_eq!(
        catalog::profile_suggestions(&profiles),
        vec![
            "browser-cache",
            "docker-dangling-images",
            "go-build-cache",
            "npm-cache",
            "pip-cache",
            "pnpm-store",
            "project-artifacts",
            "temp",
            "uv-cache",
            "yarn-classic-cache",
        ]
    );
}

#[test]
fn yarn_cache_is_restricted_to_classic_and_uses_its_global_cache() {
    assert!(catalog::supports_yarn_classic("1.22.22"));
    assert!(!catalog::supports_yarn_classic("2.0.0"));
    assert!(!catalog::supports_yarn_classic("4.1.1"));
    assert_eq!(
        catalog::cache_adapter("yarn-classic-cache"),
        Some(catalog::CacheAdapter {
            executables: &["yarn"],
            path_args: &["cache", "dir"],
            clean_args: &["cache", "clean"],
        })
    );
}

#[test]
fn pnpm_and_uv_cache_adapters_use_native_commands_and_allow_approval() {
    assert_eq!(
        catalog::cache_adapter("pnpm-store"),
        Some(catalog::CacheAdapter {
            executables: &["pnpm"],
            path_args: &["store", "path"],
            clean_args: &["store", "prune"],
        })
    );
    assert_eq!(
        catalog::cache_adapter("uv-cache"),
        Some(catalog::CacheAdapter {
            executables: &["uv"],
            path_args: &["cache", "dir"],
            clean_args: &["cache", "clean"],
        })
    );
    let config = Config {
        version: CONFIG_VERSION,
        profile: vec!["software".into()],
        policy: Policy {
            name: "daily".into(),
            categories: vec!["pnpm-store".into(), "uv-cache".into()],
            age_hours: BTreeMap::new(),
            project_roots: vec![],
            approved_at: "explicit".into(),
        },
        schedule: None,
    };
    config.validate().unwrap();
}

#[test]
fn report_only_trash_category_cannot_be_authorized_for_deletion() {
    let config = Config {
        version: CONFIG_VERSION,
        profile: vec!["custom".into()],
        policy: Policy {
            name: "daily".into(),
            categories: vec!["trash-report".into()],
            age_hours: BTreeMap::new(),
            project_roots: vec![],
            approved_at: "explicit".into(),
        },
        schedule: None,
    };
    assert!(config
        .validate()
        .unwrap_err()
        .to_string()
        .contains("report-only"));
}

#[test]
fn overlapping_docker_image_prune_categories_cannot_be_approved_together() {
    let config = Config {
        version: CONFIG_VERSION,
        profile: vec!["devops".into()],
        policy: Policy {
            name: "daily".into(),
            categories: vec!["docker-dangling-images".into(), "docker-old-images".into()],
            age_hours: BTreeMap::new(),
            project_roots: vec![],
            approved_at: "explicit".into(),
        },
        schedule: None,
    };
    assert!(config
        .validate()
        .unwrap_err()
        .to_string()
        .contains("choose either"));
}

#[cfg(unix)]
#[test]
fn cleanup_lock_prevents_overlapping_runs_and_releases_on_drop() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cleanup.lock");
    let first = acquire_exclusive_lock(&path).unwrap();
    assert!(acquire_exclusive_lock(&path).is_err());
    drop(first);
    assert!(acquire_exclusive_lock(&path).is_ok());
}

#[cfg(unix)]
#[test]
fn temp_scanner_only_lists_old_owned_regular_files_that_are_not_open() {
    let root = tempfile::tempdir().unwrap();
    let old = root.path().join("old.cache");
    let mut file = File::create(&old).unwrap();
    file.write_all(b"old").unwrap();
    drop(file);

    let nested = root.path().join("nested");
    fs::create_dir(&nested).unwrap();
    let nested_file = nested.join("nested.cache");
    File::create(&nested_file).unwrap();

    let external = tempfile::NamedTempFile::new().unwrap();
    let link = root.path().join("link.cache");
    std::os::unix::fs::symlink(external.path(), &link).unwrap();

    let cutoff = SystemTime::now() + Duration::from_secs(24 * 3600);
    let candidates =
        cleanup::scan_temp_from(root.path(), cutoff, 24, |path| Ok(path == nested_file)).unwrap();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].resource, old.display().to_string());
    assert_eq!(candidates[0].size_bytes, Some(3));
    assert!(external.path().exists());
    assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
}

#[cfg(unix)]
#[test]
fn temp_scanner_fails_closed_when_open_file_check_fails() {
    let root = tempfile::tempdir().unwrap();
    let old = root.path().join("old.cache");
    File::create(&old).unwrap();
    let cutoff = SystemTime::now() + Duration::from_secs(24 * 3600);

    let error = cleanup::scan_temp_from(root.path(), cutoff, 24, |_| {
        Err(anyhow::anyhow!("open-file check unavailable"))
    })
    .unwrap_err();

    assert!(format!("{error:#}").contains("open-file check unavailable"));
    assert!(old.exists());
}

#[cfg(unix)]
#[test]
fn project_artifact_scanner_only_finds_known_artifacts_in_marked_projects() {
    let roots = tempfile::tempdir().unwrap();
    let project = roots.path().join("agent-worktree");
    fs::create_dir(&project).unwrap();
    File::create(project.join(".git")).unwrap();

    let artifact = project.join("node_modules");
    fs::create_dir(&artifact).unwrap();
    fs::write(artifact.join("package.bin"), b"generated").unwrap();

    let unrelated = roots.path().join("not-a-project");
    fs::create_dir(&unrelated).unwrap();
    fs::create_dir(unrelated.join("target")).unwrap();
    fs::write(unrelated.join("target/important.bin"), b"not a project").unwrap();

    let recent = SystemTime::now() - Duration::from_secs(60);
    let candidates = cleanup::scan_project_artifacts_from(
        &[roots.path().to_path_buf()],
        SystemTime::now() + Duration::from_secs(24 * 3600),
        24,
        |_| Ok(false),
    )
    .unwrap();
    assert_eq!(candidates.len(), 1);
    let expected_artifact = artifact.canonicalize().unwrap();
    assert_eq!(
        candidates[0].path.as_deref(),
        Some(expected_artifact.as_path())
    );

    let candidates =
        cleanup::scan_project_artifacts_from(&[roots.path().to_path_buf()], recent, 24, |_| {
            Ok(false)
        })
        .unwrap();
    assert!(candidates.is_empty());
}

#[cfg(unix)]
#[test]
fn project_artifact_scanner_skips_open_and_symlinked_artifacts() {
    let roots = tempfile::tempdir().unwrap();
    let project = roots.path().join("repo");
    fs::create_dir(&project).unwrap();
    File::create(project.join("Cargo.toml")).unwrap();

    let artifact = project.join("target");
    fs::create_dir(&artifact).unwrap();
    fs::write(artifact.join("binary"), b"generated").unwrap();
    let external = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(external.path(), project.join("node_modules")).unwrap();

    let cutoff = SystemTime::now() + Duration::from_secs(24 * 3600);
    let candidates =
        cleanup::scan_project_artifacts_from(&[roots.path().to_path_buf()], cutoff, 24, |_| {
            Ok(true)
        })
        .unwrap();
    assert!(candidates.is_empty());
    assert!(external.path().exists());
}

#[cfg(unix)]
#[test]
fn browser_cache_scanner_requires_age_and_no_open_use() {
    let cache_parent = tempfile::tempdir().unwrap();
    let cache = cache_parent.path().join("browser");
    fs::create_dir(&cache).unwrap();
    fs::write(cache.join("index"), b"cache").unwrap();
    let paths = vec![cache.clone()];
    let stale_cutoff = SystemTime::now() + Duration::from_secs(24 * 3600);

    let candidates =
        cleanup::scan_browser_caches_from(&paths, stale_cutoff, 24, |_| Ok(false)).unwrap();
    assert_eq!(candidates.len(), 1);
    let expected_cache = cache.canonicalize().unwrap();
    assert_eq!(
        candidates[0].path.as_deref(),
        Some(expected_cache.as_path())
    );

    let candidates =
        cleanup::scan_browser_caches_from(&paths, stale_cutoff, 24, |_| Ok(true)).unwrap();
    assert!(candidates.is_empty());
}

#[cfg(unix)]
#[test]
fn trash_scanner_requires_valid_old_deletion_metadata_and_no_open_use() {
    let root = tempfile::tempdir().unwrap();
    let files = root.path().join("files");
    let info = root.path().join("info");
    fs::create_dir(&files).unwrap();
    fs::create_dir(&info).unwrap();

    let item = files.join("old.txt");
    fs::write(&item, b"trash").unwrap();
    fs::write(
        info.join("old.txt.trashinfo"),
        "[Trash Info]\nPath=/tmp/old.txt\nDeletionDate=2000-01-01T00:00:00\n",
    )
    .unwrap();
    fs::write(files.join("unknown-age.txt"), b"preserve").unwrap();

    let candidates = cleanup::scan_trash_items(
        root.path(),
        SystemTime::now() + Duration::from_secs(24 * 3600),
        24,
        |_| Ok(false),
    )
    .unwrap();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].path.as_deref(), Some(item.as_path()));

    let candidates = cleanup::scan_trash_items(
        root.path(),
        SystemTime::now() + Duration::from_secs(24 * 3600),
        24,
        |_| Ok(true),
    )
    .unwrap();
    assert!(candidates.is_empty());
    assert!(item.exists());
}

#[test]
fn execution_does_not_run_empty_categories() {
    let policy = Policy {
        name: "daily".into(),
        categories: vec!["temp".into()],
        age_hours: BTreeMap::new(),
        project_roots: vec![],
        approved_at: "explicit".into(),
    };
    let outcomes = cleanup::execute(&policy, &[]);
    assert_eq!(outcomes[0].status, "no_candidates");
}
