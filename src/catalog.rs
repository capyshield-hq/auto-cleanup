use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, serde::Serialize)]
pub struct Category {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub cleanable: bool,
    pub available: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheAdapter {
    pub executables: &'static [&'static str],
    pub path_args: &'static [&'static str],
    pub clean_args: &'static [&'static str],
}

pub const CATEGORIES: &[Category] = &[
    Category {
        id: "temp",
        name: "Old user-owned temporary files",
        description: "Files older than the configured age in /tmp; requires lsof to verify they are not open.",
        cleanable: true,
        available: false,
        reason: None,
    },
    Category {
        id: "npm-cache",
        name: "npm cache",
        description: "Clear the npm cache with its documented cache-clean command.",
        cleanable: true,
        available: false,
        reason: None,
    },
    Category {
        id: "pip-cache",
        name: "pip cache",
        description: "Clear the pip cache with its documented cache-purge command.",
        cleanable: true,
        available: false,
        reason: None,
    },
    Category {
        id: "go-build-cache",
        name: "Go build cache",
        description: "Clear the Go build cache with `go clean -cache`.",
        cleanable: true,
        available: false,
        reason: None,
    },
    Category {
        id: "pnpm-store",
        name: "pnpm package store",
        description: "Prune unreferenced packages from the pnpm store; later branch switches may need to download them again.",
        cleanable: true,
        available: false,
        reason: None,
    },
    Category {
        id: "uv-cache",
        name: "uv package cache",
        description: "Clear the uv cache; cached dependencies and builds may need to be downloaded or rebuilt.",
        cleanable: true,
        available: false,
        reason: None,
    },
    Category {
        id: "yarn-classic-cache",
        name: "Yarn Classic cache",
        description: "Clear the global Yarn Classic cache; packages may need to be downloaded again.",
        cleanable: true,
        available: false,
        reason: None,
    },
    Category {
        id: "project-artifacts",
        name: "Stale project build artifacts",
        description: "Remove known generated build/dependency directories in explicitly configured project roots after the selected inactivity period.",
        cleanable: true,
        available: false,
        reason: None,
    },
    Category {
        id: "browser-cache",
        name: "Stale browser caches",
        description: "Remove recognized browser cache directories only when all contents exceed the selected age and no process has them open.",
        cleanable: true,
        available: false,
        reason: None,
    },
    Category {
        id: "docker-dangling-images",
        name: "Dangling Docker images",
        description: "Remove dangling images older than the configured age.",
        cleanable: true,
        available: false,
        reason: None,
    },
    Category {
        id: "docker-old-images",
        name: "Old unused Docker images",
        description: "Remove images unused by any container and older than the configured age.",
        cleanable: true,
        available: false,
        reason: None,
    },
    Category {
        id: "docker-old-containers",
        name: "Old stopped Docker containers",
        description: "Remove stopped containers older than the configured age.",
        cleanable: true,
        available: false,
        reason: None,
    },
    Category {
        id: "docker-builder-cache",
        name: "Old Docker builder cache",
        description: "Remove builder cache older than the configured age after a candidate preview.",
        cleanable: true,
        available: false,
        reason: None,
    },
    Category {
        id: "trash-report",
        name: "User Trash",
        description: "Display-only size estimate; Trash items are never cleaned automatically.",
        cleanable: false,
        available: false,
        reason: None,
    },
    Category {
        id: "trash-cleanup",
        name: "Old user Trash items",
        description: "On Linux, remove only items with valid Freedesktop deletion-date metadata older than the selected age; unknown-age items are preserved.",
        cleanable: true,
        available: false,
        reason: None,
    },
];

pub fn discover() -> Vec<Category> {
    CATEGORIES
        .iter()
        .map(|category| {
            let (available, reason) = match category.id {
                "temp" => match std::env::consts::OS {
                    "linux" | "macos" => {
                        if find_executable("lsof").is_some() {
                            (true, None)
                        } else {
                            (false, Some("lsof is unavailable; cannot verify that files are not open".into()))
                        }
                    }
                    _ => (false, Some("supported only on macOS and Linux".into())),
                },
                "npm-cache" => executable_status("npm"),
                "pip-cache" => {
                    if find_executable("pip").is_some() || find_executable("pip3").is_some() {
                        (true, None)
                    } else {
                        (false, Some("pip and pip3 were not found".into()))
                    }
                }
                "go-build-cache" => executable_status("go"),
                "pnpm-store" => executable_status("pnpm"),
                "uv-cache" => executable_status("uv"),
                "yarn-classic-cache" => yarn_classic_status(),
                "project-artifacts" => match std::env::consts::OS {
                    "linux" | "macos" if find_executable("lsof").is_some() => (true, None),
                    "linux" | "macos" => (
                        false,
                        Some("lsof is unavailable; cannot verify artifacts are not in use".into()),
                    ),
                    _ => (false, Some("supported only on macOS and Linux".into())),
                },
                "browser-cache" => match std::env::consts::OS {
                    "linux" | "macos" if find_executable("lsof").is_none() => (
                        false,
                        Some("lsof is unavailable; cannot verify browser caches are not in use".into()),
                    ),
                    "linux" | "macos" => crate::cleanup::browser_cache_status(),
                    _ => (false, Some("supported only on macOS and Linux".into())),
                },
                "docker-dangling-images" | "docker-old-images" | "docker-old-containers" => {
                    crate::cleanup::docker_status()
                }
                "docker-builder-cache" => crate::cleanup::docker_builder_status(),
                "trash-report" => {
                    let home = dirs::home_dir();
                    let path = match std::env::consts::OS {
                        "macos" => home.map(|path| path.join(".Trash")),
                        "linux" => home.map(|path| {
                            std::env::var_os("XDG_DATA_HOME")
                                .map(std::path::PathBuf::from)
                                .unwrap_or_else(|| path.join(".local/share"))
                                .join("Trash")
                                .join("files")
                        }),
                        _ => None,
                    };
                    match path {
                        Some(path) if path.is_dir() => (true, None),
                        _ => (false, Some("user Trash location was not found".into())),
                    }
                }
                "trash-cleanup" => match std::env::consts::OS {
                    "linux"
                        if find_executable("lsof").is_some()
                            && crate::cleanup::trash_cleanup_available() =>
                    {
                        (true, None)
                    }
                    "linux" if find_executable("lsof").is_none() => (
                        false,
                        Some("lsof is unavailable; cannot verify Trash items are not in use".into()),
                    ),
                    "linux" => (
                        false,
                        Some("user Trash lacks supported Freedesktop files/info directories".into()),
                    ),
                    "macos" => (
                        false,
                        Some("safe age metadata is unavailable; Trash is report-only on macOS".into()),
                    ),
                    _ => (false, Some("supported only on Linux".into())),
                },
                _ => (false, Some("unsupported cleanup category".into())),
            };
            Category {
                available,
                reason,
                ..category.clone()
            }
        })
        .collect()
}

pub fn profile_suggestions(profiles: &[String]) -> Vec<String> {
    let mut result = Vec::new();
    for profile in profiles {
        let choices: &[&str] = match profile.as_str() {
            "software" => &[
                "npm-cache",
                "pnpm-store",
                "pip-cache",
                "uv-cache",
                "yarn-classic-cache",
                "project-artifacts",
                "browser-cache",
                "go-build-cache",
                "temp",
                "docker-dangling-images",
            ],
            "devops" => &[
                "docker-dangling-images",
                "docker-old-images",
                "docker-old-containers",
                "docker-builder-cache",
                "temp",
                "go-build-cache",
                "pnpm-store",
                "project-artifacts",
                "browser-cache",
            ],
            "devsecops" => &[
                "docker-dangling-images",
                "docker-old-images",
                "docker-old-containers",
                "docker-builder-cache",
                "go-build-cache",
                "pip-cache",
                "pnpm-store",
                "uv-cache",
                "yarn-classic-cache",
                "project-artifacts",
                "browser-cache",
                "temp",
            ],
            "mobile" => &[
                "npm-cache",
                "pnpm-store",
                "yarn-classic-cache",
                "project-artifacts",
                "browser-cache",
                "pip-cache",
                "uv-cache",
                "temp",
            ],
            "data" => &["pip-cache", "uv-cache", "go-build-cache", "temp"],
            "custom" => &[],
            _ => &[],
        };
        for choice in choices {
            if !result.iter().any(|existing| existing == choice) {
                result.push((*choice).to_string());
            }
        }
    }
    result.sort();
    result
}

pub fn cache_adapter(category: &str) -> Option<CacheAdapter> {
    match category {
        "npm-cache" => Some(CacheAdapter {
            executables: &["npm"],
            path_args: &["config", "get", "cache"],
            clean_args: &["cache", "clean", "--force"],
        }),
        "pip-cache" => Some(CacheAdapter {
            executables: &["pip", "pip3"],
            path_args: &["cache", "dir"],
            clean_args: &["cache", "purge"],
        }),
        "go-build-cache" => Some(CacheAdapter {
            executables: &["go"],
            path_args: &["env", "GOCACHE"],
            clean_args: &["clean", "-cache"],
        }),
        "pnpm-store" => Some(CacheAdapter {
            executables: &["pnpm"],
            path_args: &["store", "path"],
            clean_args: &["store", "prune"],
        }),
        "uv-cache" => Some(CacheAdapter {
            executables: &["uv"],
            path_args: &["cache", "dir"],
            clean_args: &["cache", "clean"],
        }),
        "yarn-classic-cache" => Some(CacheAdapter {
            executables: &["yarn"],
            path_args: &["cache", "dir"],
            clean_args: &["cache", "clean"],
        }),
        _ => None,
    }
}

pub fn supports_yarn_classic(version: &str) -> bool {
    version
        .split('.')
        .next()
        .and_then(|major| major.parse::<u32>().ok())
        == Some(1)
}

fn yarn_classic_status() -> (bool, Option<String>) {
    let Some(yarn) = find_executable("yarn") else {
        return (false, Some("yarn was not found".into()));
    };
    let output = match Command::new(yarn)
        .arg("--version")
        .env("COREPACK_ENABLE_NETWORK", "0")
        .env("COREPACK_ENABLE_AUTO_PIN", "0")
        .output()
    {
        Ok(output) if output.status.success() => output,
        Ok(output) => {
            return (
                false,
                Some(format!(
                    "could not determine Yarn version: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                )),
            )
        }
        Err(error) => {
            return (
                false,
                Some(format!("could not run yarn --version: {error}")),
            )
        }
    };
    let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if supports_yarn_classic(&version) {
        (true, None)
    } else {
        (
            false,
            Some(format!(
                "Yarn {version} is not supported; only the global Yarn Classic cache is handled"
            )),
        )
    }
}

pub fn find_executable(name: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(name);
        if is_executable(&candidate) {
            return Some(candidate);
        }
        #[cfg(windows)]
        for suffix in [".exe", ".cmd", ".bat"] {
            let candidate = dir.join(format!("{name}{suffix}"));
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn executable_status(name: &str) -> (bool, Option<String>) {
    if find_executable(name).is_some() {
        (true, None)
    } else {
        (false, Some(format!("{name} was not found")))
    }
}
