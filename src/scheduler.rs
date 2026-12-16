use crate::config::{valid_time, Config, Schedule};
use anyhow::{anyhow, Context, Result};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

const LABEL: &str = "com.capyshield.capyclean.daily";
const CRON_MARKER: &str = "# capyclean-managed";
const SYSTEMD_SERVICE: &str = "capyclean.service";
const SYSTEMD_TIMER: &str = "capyclean.timer";

pub fn install(backend: &str, at: &str) -> Result<()> {
    crate::config::require_unprivileged()?;
    if !valid_time(at) {
        anyhow::bail!("time must be a valid 24-hour value such as 03:00");
    }
    let config = Config::load().context("load an approved cleanup policy before scheduling")?;
    if config.policy.categories.is_empty() || config.policy.approved_at.is_empty() {
        anyhow::bail!("no approved cleanup categories; run `capyclean setup` first");
    }
    match backend {
        "launchd" => install_launchd(at),
        "systemd" => install_systemd(at),
        "cron" => install_cron(at),
        _ => anyhow::bail!("unsupported scheduler backend {backend:?}"),
    }
}

pub fn pause(schedule: &Schedule) -> Result<()> {
    crate::config::require_unprivileged()?;
    match schedule.backend.as_str() {
        "launchd" => launchd_bootout(),
        "systemd" => systemctl(&["--user", "disable", "--now", SYSTEMD_TIMER]),
        "cron" => update_crontab(None),
        backend => anyhow::bail!("unsupported scheduler backend {backend:?}"),
    }
}

pub fn remove(schedule: &Schedule) -> Result<()> {
    crate::config::require_unprivileged()?;
    pause(schedule)?;
    match schedule.backend.as_str() {
        "launchd" => {
            let path = launchd_path()?;
            if path.exists() {
                fs::remove_file(&path).with_context(|| format!("remove {}", path.display()))?;
            }
        }
        "systemd" => {
            for path in systemd_paths()? {
                if path.exists() {
                    fs::remove_file(&path).with_context(|| format!("remove {}", path.display()))?;
                }
            }
            systemctl(&["--user", "daemon-reload"])?;
        }
        "cron" => {}
        backend => anyhow::bail!("unsupported scheduler backend {backend:?}"),
    }
    Ok(())
}

pub fn is_active(schedule: &Schedule) -> bool {
    if !schedule.enabled {
        return false;
    }
    match schedule.backend.as_str() {
        "launchd" => {
            let Ok(launchctl) = executable("launchctl") else {
                return false;
            };
            Command::new(launchctl)
                .args(["list", LABEL])
                .output()
                .map(|output| output.status.success())
                .unwrap_or(false)
        }
        "systemd" => executable("systemctl")
            .and_then(|systemctl| {
                Command::new(systemctl)
                    .args(["--user", "is-active", "--quiet", SYSTEMD_TIMER])
                    .status()
                    .map_err(Into::into)
            })
            .map(|status| status.success())
            .unwrap_or(false),
        "cron" => current_crontab()
            .map(|content| content.lines().any(is_managed_cron_line))
            .unwrap_or(false),
        _ => false,
    }
}

pub fn show_backend(schedule: Option<&Schedule>) -> Result<String> {
    match schedule {
        Some(schedule) => Ok(format!(
            "{} at {} ({}, {})",
            if schedule.enabled {
                "enabled"
            } else {
                "paused"
            },
            schedule.at,
            schedule.backend,
            if is_active(schedule) {
                "registered"
            } else {
                "not registered"
            }
        )),
        None => Ok("not configured".into()),
    }
}

fn install_launchd(at: &str) -> Result<()> {
    if !cfg!(target_os = "macos") {
        anyhow::bail!("launchd scheduling is supported only on macOS");
    }
    let launchctl = executable("launchctl")?;
    let path = launchd_path()?;
    let dir = path.parent().expect("LaunchAgent path has a parent");
    fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    secure_dir(dir)?;
    let log_dir = log_dir()?;
    fs::create_dir_all(&log_dir).with_context(|| format!("create {}", log_dir.display()))?;
    secure_dir(&log_dir)?;
    let executable = std::env::current_exe().context("find capyclean executable")?;
    let (hour, minute) = parse_time(at)?;
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{}</string>
    <string>clean</string>
    <string>--policy</string>
    <string>daily</string>
    <string>--yes</string>
  </array>
  <key>StartCalendarInterval</key>
  <dict><key>Hour</key><integer>{hour}</integer><key>Minute</key><integer>{minute}</integer></dict>
  <key>StandardOutPath</key><string>{}</string>
  <key>StandardErrorPath</key><string>{}</string>
  <key>RunAtLoad</key><false/>
</dict>
</plist>
"#,
        xml_escape(&executable.display().to_string()),
        xml_escape(&log_dir.join("cleanup.log").display().to_string()),
        xml_escape(&log_dir.join("cleanup.log").display().to_string())
    );
    write_atomic(&path, xml.as_bytes())?;
    let domain = format!("gui/{}", current_uid()?);
    let _ = Command::new(&launchctl)
        .args([
            "bootout",
            &domain,
            path.to_str()
                .ok_or_else(|| anyhow!("invalid LaunchAgent path"))?,
        ])
        .output();
    run(
        &launchctl,
        &[
            "bootstrap",
            &domain,
            path.to_str()
                .ok_or_else(|| anyhow!("invalid LaunchAgent path"))?,
        ],
    )?;
    Ok(())
}

fn launchd_bootout() -> Result<()> {
    if !cfg!(target_os = "macos") {
        anyhow::bail!("launchd scheduling is supported only on macOS");
    }
    let launchctl = executable("launchctl")?;
    let path = launchd_path()?;
    if !path.exists() {
        return Ok(());
    }
    let domain = format!("gui/{}", current_uid()?);
    let output = Command::new(launchctl)
        .args([
            "bootout",
            &domain,
            path.to_str()
                .ok_or_else(|| anyhow!("invalid LaunchAgent path"))?,
        ])
        .output()
        .context("unload LaunchAgent")?;
    if !output.status.success() && !String::from_utf8_lossy(&output.stderr).contains("not found") {
        return Err(command_error("launchctl bootout", &output));
    }
    Ok(())
}

fn install_systemd(at: &str) -> Result<()> {
    if !cfg!(target_os = "linux") {
        anyhow::bail!("systemd user timers are supported only on Linux");
    }
    let systemctl = executable("systemctl")?;
    let paths = systemd_paths()?;
    let dir = paths[0].parent().expect("systemd unit path has a parent");
    fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    secure_dir(dir)?;
    let log = log_dir()?.join("cleanup.log");
    if let Some(parent) = log.parent() {
        fs::create_dir_all(parent)?;
        secure_dir(parent)?;
    }
    let binary = std::env::current_exe().context("find capyclean executable")?;
    let service = format!(
        "[Unit]\nDescription=CapyClean approved daily policy\n\n[Service]\nType=oneshot\nUMask=0077\nExecStart={} clean --policy daily --yes\nStandardOutput=append:{}\nStandardError=append:{}\n",
        systemd_quote(&binary.display().to_string()),
        systemd_quote(&log.display().to_string()),
        systemd_quote(&log.display().to_string())
    );
    let timer = format!(
        "[Unit]\nDescription=Run CapyClean daily\n\n[Timer]\nOnCalendar=*-*-* {at}:00\nPersistent=true\nUnit={SYSTEMD_SERVICE}\n\n[Install]\nWantedBy=timers.target\n"
    );
    write_atomic(&paths[0], service.as_bytes())?;
    write_atomic(&paths[1], timer.as_bytes())?;
    run(&systemctl, &["--user", "daemon-reload"])?;
    run(&systemctl, &["--user", "enable", "--now", SYSTEMD_TIMER])?;
    Ok(())
}

fn install_cron(at: &str) -> Result<()> {
    if !valid_time(at) {
        anyhow::bail!("invalid cron time");
    }
    let binary = std::env::current_exe().context("find capyclean executable")?;
    let log = log_dir()?.join("cleanup.log");
    fs::create_dir_all(log.parent().expect("log path has a parent"))?;
    secure_dir(log.parent().expect("log path has a parent"))?;
    let (hour, minute) = parse_time(at)?;
    let line = format!(
        "{minute} {hour} * * * {} clean --policy daily --yes >> {} 2>&1 {CRON_MARKER}",
        shell_quote(&binary.display().to_string()),
        shell_quote(&log.display().to_string())
    );
    update_crontab(Some(&line))
}

fn update_crontab(managed_line: Option<&str>) -> Result<()> {
    let crontab = executable("crontab")?;
    let mut existing = current_crontab()?;
    let mut lines: Vec<&str> = existing
        .lines()
        .filter(|line| !is_managed_cron_line(line))
        .collect();
    if let Some(line) = managed_line {
        lines.push(line);
    }
    existing = lines.join("\n");
    if !existing.is_empty() {
        existing.push('\n');
    }
    let mut child = Command::new(crontab)
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("start crontab update")?;
    child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(existing.as_bytes())
        .context("write crontab input")?;
    let output = child.wait_with_output().context("save crontab")?;
    if !output.status.success() {
        return Err(command_error("crontab update", &output));
    }
    Ok(())
}

fn current_crontab() -> Result<String> {
    let crontab = executable("crontab")?;
    let output = Command::new(crontab)
        .arg("-l")
        .output()
        .context("read user crontab")?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    if stderr.to_ascii_lowercase().contains("no crontab") {
        return Ok(String::new());
    }
    Err(command_error("crontab -l", &output))
}

fn is_managed_cron_line(line: &str) -> bool {
    line.trim_end().ends_with(CRON_MARKER)
}

fn systemctl(args: &[&str]) -> Result<()> {
    let systemctl = executable("systemctl")?;
    run(&systemctl, args)?;
    Ok(())
}

fn systemd_paths() -> Result<[PathBuf; 2]> {
    let config =
        dirs::config_dir().ok_or_else(|| anyhow!("cannot locate user config directory"))?;
    let dir = config.join("systemd").join("user");
    Ok([dir.join(SYSTEMD_SERVICE), dir.join(SYSTEMD_TIMER)])
}

fn launchd_path() -> Result<PathBuf> {
    let home = dirs::home_dir().ok_or_else(|| anyhow!("cannot locate home directory"))?;
    Ok(home
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{LABEL}.plist")))
}

fn log_dir() -> Result<PathBuf> {
    let cache = dirs::cache_dir().ok_or_else(|| anyhow!("cannot locate user cache directory"))?;
    Ok(cache.join("capyclean").join("logs"))
}

fn secure_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .with_context(|| format!("secure directory {}", path.display()))?;
    }
    Ok(())
}

fn write_atomic(path: &Path, contents: &[u8]) -> Result<()> {
    let parent = path.parent().expect("managed file path has a parent");
    let tmp = parent.join(format!(".capyclean-{}.tmp", std::process::id()));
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
        file.write_all(contents)
            .context("write managed scheduler file")?;
        file.sync_all().context("sync managed scheduler file")?;
        fs::rename(&tmp, path).with_context(|| format!("replace {}", path.display()))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

fn executable(name: &str) -> Result<PathBuf> {
    crate::catalog::find_executable(name).ok_or_else(|| anyhow!("{name} is not installed"))
}

fn current_uid() -> Result<u32> {
    #[cfg(unix)]
    {
        Ok(unsafe { libc::getuid() })
    }
    #[cfg(not(unix))]
    {
        anyhow::bail!("user-level scheduler is unsupported on this platform")
    }
}

fn parse_time(value: &str) -> Result<(u8, u8)> {
    if !valid_time(value) {
        anyhow::bail!("time must be a valid 24-hour value such as 03:00");
    }
    let (hour, minute) = value
        .split_once(':')
        .expect("valid_time checks the separator");
    Ok((hour.parse()?, minute.parse()?))
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn systemd_quote(value: &str) -> String {
    format!(
        "\"{}\"",
        value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('$', "$$")
            .replace('%', "%%")
    )
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn run(program: &Path, args: &[&str]) -> Result<Output> {
    let output = Command::new(program)
        .args(args)
        .output()
        .with_context(|| format!("run {}", program.display()))?;
    if !output.status.success() {
        return Err(command_error(&program.display().to_string(), &output));
    }
    Ok(output)
}

fn command_error(command: &str, output: &Output) -> anyhow::Error {
    anyhow!(
        "{command} failed ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    )
}
