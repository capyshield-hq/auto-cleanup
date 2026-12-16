use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

pub const CONFIG_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub version: u32,
    pub profile: Vec<String>,
    pub policy: Policy,
    #[serde(default)]
    pub schedule: Option<Schedule>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Policy {
    pub name: String,
    pub categories: Vec<String>,
    pub age_hours: std::collections::BTreeMap<String, u32>,
    #[serde(default)]
    pub project_roots: Vec<PathBuf>,
    pub approved_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Schedule {
    pub backend: String,
    pub at: String,
    pub enabled: bool,
}

impl Config {
    pub fn path() -> Result<PathBuf> {
        let base =
            dirs::config_dir().ok_or_else(|| anyhow!("cannot locate user config directory"))?;
        Ok(base.join("capyclean").join("config.json"))
    }

    pub fn load() -> Result<Self> {
        let path = Self::path()?;
        let bytes = fs::read(&path).with_context(|| format!("read config {}", path.display()))?;
        let config: Self = serde_json::from_slice(&bytes).context("parse cleanup config")?;
        config.validate()?;
        Ok(config)
    }

    pub fn save(&self) -> Result<()> {
        require_unprivileged()?;
        self.validate()?;
        let path = Self::path()?;
        let dir = path.parent().expect("config path always has a parent");
        fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
                .context("secure config directory permissions")?;
        }

        let mut bytes = serde_json::to_vec_pretty(self).context("serialize config")?;
        bytes.push(b'\n');
        let tmp = dir.join(format!(".config-{}.tmp", std::process::id()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&tmp)
            .with_context(|| format!("create {}", tmp.display()))?;
        let result = (|| -> Result<()> {
            file.write_all(&bytes).context("write config")?;
            file.sync_all().context("sync config")?;
            fs::rename(&tmp, &path).context("atomically replace config")?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    }

    pub fn acquire_cleanup_lock() -> Result<std::fs::File> {
        let path = Self::path()?.with_file_name("cleanup.lock");
        acquire_exclusive_lock(&path)
    }

    pub fn validate(&self) -> Result<()> {
        if self.version != CONFIG_VERSION {
            anyhow::bail!(
                "unsupported config version {}; run `capyclean setup` to recreate the policy",
                self.version
            );
        }
        if self.policy.name != "daily" {
            anyhow::bail!("unknown policy name {:?}", self.policy.name);
        }
        let known: HashSet<&str> = crate::catalog::CATEGORIES
            .iter()
            .map(|category| category.id)
            .collect();
        let mut seen = HashSet::new();
        for id in &self.policy.categories {
            if !known.contains(id.as_str()) {
                anyhow::bail!("unknown cleanup category {id:?}");
            }
            if !crate::catalog::CATEGORIES
                .iter()
                .any(|category| category.id == id && category.cleanable)
            {
                anyhow::bail!("category {id:?} is report-only and cannot be approved for cleanup");
            }
            if !seen.insert(id) {
                anyhow::bail!("duplicate cleanup category {id:?}");
            }
        }
        if self
            .policy
            .categories
            .iter()
            .any(|id| id == "docker-dangling-images")
            && self
                .policy
                .categories
                .iter()
                .any(|id| id == "docker-old-images")
        {
            anyhow::bail!(
                "choose either docker-dangling-images or docker-old-images; the broader image prune includes dangling images"
            );
        }
        for (id, hours) in &self.policy.age_hours {
            if !known.contains(id.as_str()) || !(24..=24 * 365).contains(hours) {
                anyhow::bail!("invalid age setting for {id:?}: {hours} hours");
            }
            if !crate::catalog::CATEGORIES
                .iter()
                .any(|category| category.id == id && category.cleanable)
            {
                anyhow::bail!("age setting for report-only category {id:?} is invalid");
            }
        }
        if self.policy.project_roots.len() > 20 {
            anyhow::bail!("at most 20 project roots may be configured");
        }
        let mut project_roots = HashSet::new();
        for root in &self.policy.project_roots {
            if !root.is_absolute() || root == Path::new("/") {
                anyhow::bail!("project roots must be absolute, non-root paths");
            }
            if !project_roots.insert(root) {
                anyhow::bail!("duplicate project root {:?}", root);
            }
        }
        if let Some(schedule) = &self.schedule {
            if !["launchd", "systemd", "cron"].contains(&schedule.backend.as_str()) {
                anyhow::bail!("unsupported schedule backend {:?}", schedule.backend);
            }
            if !valid_time(&schedule.at) {
                anyhow::bail!("invalid schedule time {:?}", schedule.at);
            }
        }
        Ok(())
    }

    pub fn append_history(&self, entries: &[crate::cleanup::Outcome]) -> Result<()> {
        let path = Self::path()?.with_file_name("history.jsonl");
        let dir = path.parent().expect("history path always has a parent");
        fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        let record = serde_json::json!({
            "at": chrono::Utc::now().to_rfc3339(),
            "policy": self.policy.name,
            "outcomes": entries,
        });
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&path).context("open cleanup history")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))
                .context("secure cleanup history permissions")?;
        }
        writeln!(file, "{}", serde_json::to_string(&record)?).context("append cleanup history")?;
        Ok(())
    }
}

pub fn acquire_exclusive_lock(path: &Path) -> Result<std::fs::File> {
    require_unprivileged()?;
    let mut options = OpenOptions::new();
    options.create(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let file = options
        .open(path)
        .with_context(|| format!("open cleanup lock {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .context("secure cleanup lock permissions")?;
        let result = unsafe {
            libc::flock(
                std::os::fd::AsRawFd::as_raw_fd(&file),
                libc::LOCK_EX | libc::LOCK_NB,
            )
        };
        if result != 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::WouldBlock {
                anyhow::bail!("another CapyClean cleanup is already running");
            }
            return Err(error).context("lock CapyClean cleanup");
        }
        Ok(file)
    }
    #[cfg(not(unix))]
    {
        let _ = file;
        anyhow::bail!("cleanup locking is supported only on macOS and Linux");
    }
}

pub fn require_unprivileged() -> Result<()> {
    #[cfg(unix)]
    {
        let real_uid = unsafe { libc::getuid() };
        let effective_uid = unsafe { libc::geteuid() };
        if real_uid == 0 || effective_uid == 0 || real_uid != effective_uid {
            anyhow::bail!(
                "run CapyClean as your normal user; root/elevated execution is not supported"
            );
        }
    }
    #[cfg(not(unix))]
    anyhow::bail!("CapyClean currently supports macOS and Linux only");
    Ok(())
}

pub fn valid_time(value: &str) -> bool {
    let Some((hour, minute)) = value.split_once(':') else {
        return false;
    };
    hour.parse::<u8>().is_ok_and(|n| n < 24)
        && minute.parse::<u8>().is_ok_and(|n| n < 60)
        && hour.len() == 2
        && minute.len() == 2
}
