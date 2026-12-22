use std::env;
use std::error::Error;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

const DEFAULT_SOURCE_FILE: &str = "netplan.yaml";
const DEFAULT_TARGET_PATH: &str = "/etc/netplan/99-zoid-netplan.yaml";
const DEFAULT_BACKUP_DIR: &str = "/var/backups/zoid-netplan";
const DEFAULT_TRY_TIMEOUT_SECS: u64 = 120;

/// Errors returned by [`NetplanManager`].
#[derive(Debug)]
pub enum NetplanError {
    Io(io::Error),
    NotFound(PathBuf),
    PermissionDenied(String),
    ValidationFailed(String),
    CommandFailed {
        command: String,
        status: Option<i32>,
        stderr: String,
    },
    NoBackupFound(PathBuf),
    InvalidArgs(String),
}

impl fmt::Display for NetplanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NetplanError::Io(err) => write!(f, "I/O error: {err}"),
            NetplanError::NotFound(path) => write!(f, "File not found: {}", path.display()),
            NetplanError::PermissionDenied(msg) => write!(f, "Permission denied: {msg}"),
            NetplanError::ValidationFailed(msg) => write!(f, "Validation failed: {msg}"),
            NetplanError::CommandFailed {
                command,
                status,
                stderr,
            } => {
                write!(f, "Command `{command}` failed")?;
                if let Some(code) = status {
                    write!(f, " (exit code {code})")?;
                }
                if !stderr.trim().is_empty() {
                    write!(f, ": {}", stderr.trim())?;
                }
                Ok(())
            }
            NetplanError::NoBackupFound(dir) => {
                write!(f, "No netplan backups found in {}", dir.display())
            }
            NetplanError::InvalidArgs(msg) => write!(f, "Invalid arguments: {msg}"),
        }
    }
}

impl Error for NetplanError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            NetplanError::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for NetplanError {
    fn from(err: io::Error) -> Self {
        NetplanError::Io(err)
    }
}

/// Manages validating, backing up, installing, applying, and rolling back Netplan configurations.
#[derive(Debug, Clone)]
pub struct NetplanManager {
    source_path: PathBuf,
    target_path: PathBuf,
    backup_dir: PathBuf,
    dry_run: bool,
}

impl NetplanManager {
    /// Creates a new `NetplanManager` with the given source YAML and `/etc/netplan` target path.
    pub fn new(source_path: impl Into<PathBuf>, target_path: impl Into<PathBuf>) -> Self {
        Self {
            source_path: source_path.into(),
            target_path: target_path.into(),
            backup_dir: PathBuf::from(DEFAULT_BACKUP_DIR),
            dry_run: false,
        }
    }

    /// Sets the directory where backups of the target Netplan config are stored.
    pub fn with_backup_dir(mut self, backup_dir: impl Into<PathBuf>) -> Self {
        self.backup_dir = backup_dir.into();
        self
    }

    /// Enables or disables dry-run mode (prints planned actions without modifying the system).
    pub fn with_dry_run(mut self, dry_run: bool) -> Self {
        self.dry_run = dry_run;
        self
    }

    pub fn source_path(&self) -> &Path {
        &self.source_path
    }

    pub fn target_path(&self) -> &Path {
        &self.target_path
    }

    pub fn backup_dir(&self) -> &Path {
        &self.backup_dir
    }

    pub fn is_dry_run(&self) -> bool {
        self.dry_run
    }

    /// Verifies that the process is running with root privileges (skipped in dry-run mode).
    pub fn ensure_root(&self) -> Result<(), NetplanError> {
        if self.dry_run {
            return Ok(());
        }
        let output = Command::new("id").arg("-u").output()?;
        if !output.status.success() {
            return Err(NetplanError::PermissionDenied(
                "Unable to determine effective UID via `id -u`.".to_string(),
            ));
        }
        let uid = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if uid != "0" {
            return Err(NetplanError::PermissionDenied(
                "This operation requires root privileges. Re-run with `sudo`.".to_string(),
            ));
        }
        Ok(())
    }

    /// Performs basic structural validation on the local source Netplan YAML file.
    pub fn validate_source(&self) -> Result<(), NetplanError> {
        if !self.source_path.exists() {
            return Err(NetplanError::NotFound(self.source_path.clone()));
        }
        if !self.source_path.is_file() {
            return Err(NetplanError::ValidationFailed(format!(
                "{} is not a regular file",
                self.source_path.display()
            )));
        }

        let content = fs::read_to_string(&self.source_path)?;
        if content.trim().is_empty() {
            return Err(NetplanError::ValidationFailed(format!(
                "{} is empty",
                self.source_path.display()
            )));
        }

        let mut has_network_root = false;
        let mut has_version_2 = false;

        for raw_line in content.lines() {
            let line = raw_line.split('#').next().unwrap_or("");
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if !line.starts_with(' ') && !line.starts_with('\t') && trimmed == "network:" {
                has_network_root = true;
            }
            if trimmed == "version: 2" {
                has_version_2 = true;
            }
        }

        if !has_network_root {
            return Err(NetplanError::ValidationFailed(
                "Missing top-level `network:` key.".to_string(),
            ));
        }
        if !has_version_2 {
            return Err(NetplanError::ValidationFailed(
                "Missing `version: 2` under `network:`.".to_string(),
            ));
        }

        println!(
            "[netplan] Source config validated: {}",
            self.source_path.display()
        );
        Ok(())
    }

    /// Backs up the existing target Netplan file (if present) into `backup_dir`.
    pub fn backup(&self) -> Result<Option<PathBuf>, NetplanError> {
        if !self.target_path.exists() {
            return Ok(None);
        }

        let file_name = self
            .target_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("netplan.yaml");
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let backup_path = self
            .backup_dir
            .join(format!("{file_name}.{timestamp}.bak"));

        if self.dry_run {
            println!(
                "[netplan] [dry-run] Would back up {} -> {}",
                self.target_path.display(),
                backup_path.display()
            );
            return Ok(None);
        }

        fs::create_dir_all(&self.backup_dir)?;
        set_permissions(&self.backup_dir, 0o700)?;
        fs::copy(&self.target_path, &backup_path)?;
        set_permissions(&backup_path, 0o600)?;

        println!(
            "[netplan] Backed up {} -> {}",
            self.target_path.display(),
            backup_path.display()
        );
        Ok(Some(backup_path))
    }

    /// Validates, backs up the existing target, installs `source_path` to `target_path`,
    /// and enforces `0600` permissions as required by Netplan.
    ///
    /// Returns the backup path if a previous target file was backed up.
    pub fn install(&self) -> Result<Option<PathBuf>, NetplanError> {
        self.ensure_root()?;
        self.validate_source()?;
        let backup = self.backup()?;

        if self.dry_run {
            println!(
                "[netplan] [dry-run] Would copy {} -> {} (mode 0600)",
                self.source_path.display(),
                self.target_path.display()
            );
            return Ok(backup);
        }

        if let Some(parent) = self.target_path.parent() {
            fs::create_dir_all(parent)?;
        }

        fs::copy(&self.source_path, &self.target_path)?;
        set_permissions(&self.target_path, 0o600)?;

        println!(
            "[netplan] Installed {} -> {} (mode 0600)",
            self.source_path.display(),
            self.target_path.display()
        );
        Ok(backup)
    }

    /// Runs `netplan generate` to validate syntax and generate backend configuration.
    pub fn generate(&self) -> Result<(), NetplanError> {
        self.ensure_root()?;
        if self.dry_run {
            println!("[netplan] [dry-run] Would run `netplan generate`");
            return Ok(());
        }

        println!("[netplan] Running `netplan generate`...");
        run_netplan(&["generate"])
    }

    /// Installs the config, verifies it with `netplan generate`, and applies it via `netplan apply`.
    /// If `netplan generate` fails, the previous target file is automatically restored.
    pub fn apply(&self) -> Result<(), NetplanError> {
        let backup = self.install()?;

        if let Err(err) = self.generate() {
            self.restore_after_failed_generate(backup.as_deref());
            return Err(err);
        }

        if self.dry_run {
            println!("[netplan] [dry-run] Would run `netplan apply`");
            return Ok(());
        }

        println!("[netplan] Running `netplan apply`...");
        run_netplan(&["apply"])?;
        println!("[netplan] Configuration applied successfully.");
        Ok(())
    }

    /// Installs the config, verifies it with `netplan generate`, and tests it with
    /// `netplan try --timeout <secs>` (automatically reverts if unconfirmed).
    pub fn try_apply(&self, timeout_secs: u64) -> Result<(), NetplanError> {
        let backup = self.install()?;

        if let Err(err) = self.generate() {
            self.restore_after_failed_generate(backup.as_deref());
            return Err(err);
        }

        let timeout_str = timeout_secs.to_string();
        if self.dry_run {
            println!(
                "[netplan] [dry-run] Would run `netplan try --timeout {timeout_str}`"
            );
            return Ok(());
        }

        println!("[netplan] Running `netplan try --timeout {timeout_str}`...");
        run_netplan_interactive(&["try", "--timeout", &timeout_str])?;
        println!("[netplan] Configuration confirmed and applied.");
        Ok(())
    }

    /// Restores the most recent backup from `backup_dir` to `target_path` and runs `netplan apply`.
    pub fn rollback(&self) -> Result<PathBuf, NetplanError> {
        self.ensure_root()?;
        let latest = self.find_latest_backup()?;

        if self.dry_run {
            println!(
                "[netplan] [dry-run] Would restore {} -> {} and run `netplan apply`",
                latest.display(),
                self.target_path.display()
            );
            return Ok(latest);
        }

        fs::copy(&latest, &self.target_path)?;
        set_permissions(&self.target_path, 0o600)?;
        println!(
            "[netplan] Restored {} -> {}",
            latest.display(),
            self.target_path.display()
        );

        run_netplan(&["generate"])?;
        run_netplan(&["apply"])?;
        println!("[netplan] Rollback applied successfully.");
        Ok(latest)
    }

    /// Displays the current network configuration status using `netplan status`
    /// (falling back to `ip -br addr` if `netplan status` is unavailable).
    pub fn status(&self) -> Result<(), NetplanError> {
        let status = Command::new("netplan").arg("status").status();
        match status {
            Ok(s) if s.success() => Ok(()),
            _ => {
                println!("[netplan] Falling back to `ip -br addr`:");
                let ip_status = Command::new("ip").args(["-br", "addr"]).status()?;
                if ip_status.success() {
                    Ok(())
                } else {
                    Err(NetplanError::CommandFailed {
                        command: "ip -br addr".to_string(),
                        status: ip_status.code(),
                        stderr: String::new(),
                    })
                }
            }
        }
    }

    /// Shows a unified diff between the installed target config and the local source config.
    pub fn diff(&self) -> Result<(), NetplanError> {
        if !self.source_path.exists() {
            return Err(NetplanError::NotFound(self.source_path.clone()));
        }
        if !self.target_path.exists() {
            println!(
                "[netplan] Target {} does not exist yet.",
                self.target_path.display()
            );
            return Ok(());
        }

        let output = Command::new("diff")
            .arg("-u")
            .arg(&self.target_path)
            .arg(&self.source_path)
            .output()?;

        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);

        match output.status.code() {
            Some(0) => {
                println!("[netplan] No differences between target and source.");
                Ok(())
            }
            Some(1) => {
                print!("{stdout}");
                Ok(())
            }
            code => Err(NetplanError::CommandFailed {
                command: "diff -u".to_string(),
                status: code,
                stderr: stderr.into_owned(),
            }),
        }
    }

    fn find_latest_backup(&self) -> Result<PathBuf, NetplanError> {
        if !self.backup_dir.exists() {
            return Err(NetplanError::NoBackupFound(self.backup_dir.clone()));
        }

        let prefix = format!(
            "{}.",
            self.target_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("netplan.yaml")
        );

        let mut candidates: Vec<PathBuf> = fs::read_dir(&self.backup_dir)?
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .filter(|path| {
                path.is_file()
                    && path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(|name| name.starts_with(&prefix) && name.ends_with(".bak"))
                        .unwrap_or(false)
            })
            .collect();

        candidates.sort();
        candidates
            .pop()
            .ok_or_else(|| NetplanError::NoBackupFound(self.backup_dir.clone()))
    }

    fn restore_after_failed_generate(&self, backup: Option<&Path>) {
        if self.dry_run {
            return;
        }
        match backup {
            Some(backup_path) => {
                eprintln!(
                    "[netplan] `netplan generate` failed; restoring previous config from {}...",
                    backup_path.display()
                );
                if let Err(e) = fs::copy(backup_path, &self.target_path) {
                    eprintln!("[netplan] Failed to restore backup: {e}");
                } else {
                    let _ = set_permissions(&self.target_path, 0o600);
                }
            }
            None => {
                eprintln!(
                    "[netplan] `netplan generate` failed; removing newly installed {}...",
                    self.target_path.display()
                );
                if let Err(e) = fs::remove_file(&self.target_path) {
                    eprintln!("[netplan] Failed to remove broken config: {e}");
                }
            }
        }
    }
}

fn run_netplan(args: &[&str]) -> Result<(), NetplanError> {
    let output = Command::new("netplan").args(args).output()?;
    if output.status.success() {
        let stdout = String::from_utf8_lossy(&output.stdout);
        if !stdout.trim().is_empty() {
            print!("{stdout}");
        }
        Ok(())
    } else {
        Err(NetplanError::CommandFailed {
            command: format!("netplan {}", args.join(" ")),
            status: output.status.code(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

fn run_netplan_interactive(args: &[&str]) -> Result<(), NetplanError> {
    let status = Command::new("netplan").args(args).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(NetplanError::CommandFailed {
            command: format!("netplan {}", args.join(" ")),
            status: status.code(),
            stderr: String::new(),
        })
    }
}

#[cfg(unix)]
fn set_permissions(path: &Path, mode: u32) -> io::Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_permissions(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}

fn default_source_path() -> PathBuf {
    if let Ok(path) = env::var("NETPLAN_SOURCE") {
        return PathBuf::from(path);
    }

    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            let beside_exe = dir.join(DEFAULT_SOURCE_FILE);
            if beside_exe.exists() {
                return beside_exe;
            }
        }
    }

    PathBuf::from(DEFAULT_SOURCE_FILE)
}

fn print_usage() {
    println!(
        "\
Usage: apply [COMMAND] [OPTIONS]

Commands:
  apply               Validate, back up, install, and apply Netplan config (default)
  try                 Install and test config with `netplan try` (auto-reverts on timeout)
  validate            Validate local Netplan YAML file
  install             Install config to target path with 0600 permissions (no apply)
  rollback            Restore the latest backup and run `netplan apply`
  status              Show current Netplan / interface status
  diff                Show diff between installed target and local source config
  help                Show this help message

Options:
  -c, --config <PATH>      Source YAML file (env: NETPLAN_SOURCE, default: ./netplan.yaml)
  -t, --target <PATH>      Target file in /etc/netplan (env: NETPLAN_TARGET, default: {DEFAULT_TARGET_PATH})
      --backup-dir <DIR>   Backup directory (env: NETPLAN_BACKUP_DIR, default: {DEFAULT_BACKUP_DIR})
      --timeout <SECS>     Timeout in seconds for `try` (default: {DEFAULT_TRY_TIMEOUT_SECS})
  -n, --dry-run            Preview actions without modifying files or running netplan
  -h, --help               Show this help message"
    );
}

fn run_cli() -> Result<(), NetplanError> {
    let args: Vec<String> = env::args().skip(1).collect();

    let mut command: Option<String> = None;
    let mut source_path = default_source_path();
    let mut target_path = env::var("NETPLAN_TARGET")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(DEFAULT_TARGET_PATH));
    let mut backup_dir = env::var("NETPLAN_BACKUP_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(DEFAULT_BACKUP_DIR));
    let mut timeout_secs = DEFAULT_TRY_TIMEOUT_SECS;
    let mut dry_run = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" | "help" => {
                print_usage();
                return Ok(());
            }
            "-n" | "--dry-run" => {
                dry_run = true;
            }
            "-c" | "--config" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| NetplanError::InvalidArgs("Missing value for --config".into()))?;
                source_path = PathBuf::from(val);
            }
            "-t" | "--target" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| NetplanError::InvalidArgs("Missing value for --target".into()))?;
                target_path = PathBuf::from(val);
            }
            "--backup-dir" => {
                i += 1;
                let val = args.get(i).ok_or_else(|| {
                    NetplanError::InvalidArgs("Missing value for --backup-dir".into())
                })?;
                backup_dir = PathBuf::from(val);
            }
            "--timeout" => {
                i += 1;
                let val = args.get(i).ok_or_else(|| {
                    NetplanError::InvalidArgs("Missing value for --timeout".into())
                })?;
                timeout_secs = val.parse::<u64>().map_err(|_| {
                    NetplanError::InvalidArgs(format!("Invalid --timeout value: {val}"))
                })?;
            }
            arg if arg.starts_with('-') => {
                return Err(NetplanError::InvalidArgs(format!("Unknown option: {arg}")));
            }
            cmd => {
                if command.is_some() {
                    return Err(NetplanError::InvalidArgs(format!(
                        "Unexpected argument: {cmd}"
                    )));
                }
                command = Some(cmd.to_string());
            }
        }
        i += 1;
    }

    let manager = NetplanManager::new(source_path, target_path)
        .with_backup_dir(backup_dir)
        .with_dry_run(dry_run);

    match command.as_deref().unwrap_or("apply") {
        "apply" => manager.apply(),
        "try" => manager.try_apply(timeout_secs),
        "validate" => manager.validate_source(),
        "install" => manager.install().map(|_| ()),
        "rollback" => manager.rollback().map(|_| ()),
        "status" => manager.status(),
        "diff" => manager.diff(),
        other => Err(NetplanError::InvalidArgs(format!(
            "Unknown command `{other}`. Run with `--help` for usage."
        ))),
    }
}

fn main() -> ExitCode {
    match run_cli() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("[netplan] Error: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = env::temp_dir().join(format!("netplan_manager_test_{name}_{ts}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn validates_valid_netplan_yaml() {
        let dir = temp_dir("valid");
        let src = dir.join("netplan.yaml");
        fs::write(&src, "network:\n  version: 2\n  renderer: NetworkManager\n").unwrap();

        let mgr = NetplanManager::new(&src, dir.join("target.yaml"));
        assert!(mgr.validate_source().is_ok());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_invalid_netplan_yaml() {
        let dir = temp_dir("invalid");
        let src = dir.join("netplan.yaml");
        fs::write(&src, "renderer: NetworkManager\n").unwrap();

        let mgr = NetplanManager::new(&src, dir.join("target.yaml"));
        assert!(matches!(
            mgr.validate_source(),
            Err(NetplanError::ValidationFailed(_))
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_and_find_latest_works() {
        let dir = temp_dir("backup");
        let src = dir.join("netplan.yaml");
        let target = dir.join("99-zoid-netplan.yaml");
        let backups = dir.join("backups");

        fs::write(&src, "network:\n  version: 2\n").unwrap();
        fs::write(&target, "network:\n  version: 2\n  renderer: networkd\n").unwrap();

        let mgr = NetplanManager::new(&src, &target).with_backup_dir(&backups);
        let backed_up = mgr.backup().unwrap().expect("expected backup file");
        assert!(backed_up.exists());
        assert_eq!(mgr.find_latest_backup().unwrap(), backed_up);

        let _ = fs::remove_dir_all(&dir);
    }
}
