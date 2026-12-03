use std::path::PathBuf;
use sha2::{Digest, Sha256};

const UPDATE_MANIFEST_URL: &str = "https://download.dodatech.com/dodarig/latest.json";

/// Install DodaRig as a background service (systemd on Linux, Scheduled Task on Windows).
pub fn install_service(config_path: Option<&str>) -> Result<(), anyhow::Error> {
    let exe = std::env::current_exe()?;
    let exe_str = exe.to_string_lossy();
    let cfg_arg = config_path
        .map(|p| format!(" --config \"{p}\""))
        .unwrap_or_default();

    #[cfg(target_os = "linux")]
    {
        let unit = format!(
            "[Unit]\nDescription=DodaRig Crypto Miner\nAfter=network-online.target\nWants=network-online.target\n\n[Service]\nType=simple\nExecStart={exe_str}{cfg_arg}\nRestart=always\nRestartSec=5\nLimitMEMLOCK=infinity\n\n[Install]\nWantedBy=multi-user.target\n"
        );
        let sys_path = PathBuf::from("/etc/systemd/system/dodarig.service");
        if std::fs::write(&sys_path, &unit).is_ok() {
            let _ = std::process::Command::new("systemctl").args(["daemon-reload"]).status();
            let _ = std::process::Command::new("systemctl").args(["enable", "--now", "dodarig"]).status();
            println!("Installed and enabled systemd service at {}", sys_path.display());
            return Ok(());
        }
        // Fallback to user systemd unit
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        let user_dir = PathBuf::from(home).join(".config/systemd/user");
        std::fs::create_dir_all(&user_dir)?;
        let user_path = user_dir.join("dodarig.service");
        std::fs::write(&user_path, unit.replace("multi-user.target", "default.target"))?;
        let _ = std::process::Command::new("systemctl").args(["--user", "daemon-reload"]).status();
        let _ = std::process::Command::new("systemctl").args(["--user", "enable", "--now", "dodarig"]).status();
        println!("Installed user systemd service at {}", user_path.display());
        Ok(())
    }

    #[cfg(target_os = "windows")]
    {
        let cmd = format!("\"{exe_str}\"{cfg_arg}");
        let status = std::process::Command::new("schtasks")
            .args([
                "/Create",
                "/TN",
                "DodaRig",
                "/TR",
                &cmd,
                "/SC",
                "ONLOGON",
                "/RL",
                "HIGHEST",
                "/F",
            ])
            .status()?;
        if status.success() {
            println!("Installed Windows Scheduled Task 'DodaRig' (runs at logon with highest privileges).");
        } else {
            // Fallback to Startup folder .bat
            let appdata = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
            let startup = PathBuf::from(appdata)
                .join(r"Microsoft\Windows\Start Menu\Programs\Startup\DodaRig.bat");
            std::fs::write(&startup, format!("@echo off\r\nstart \"\" {cmd}\r\n"))?;
            println!("Created Windows Startup launcher at {}", startup.display());
        }
        Ok(())
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = (exe_str, cfg_arg);
        anyhow::bail!("--install-service is only supported on Linux and Windows")
    }
}

#[derive(serde::Deserialize)]
#[allow(dead_code)]
struct UpdateManifest {
    version: String,
    #[serde(default)]
    windows_url: Option<String>,
    #[serde(default)]
    windows_sha256: Option<String>,
    #[serde(default)]
    linux_url: Option<String>,
    #[serde(default)]
    linux_sha256: Option<String>,
}

/// Download the latest release from R2, verify its SHA-256 checksum, and stage/replace the binary.
pub async fn self_update() -> Result<(), anyhow::Error> {
    let current = env!("CARGO_PKG_VERSION");
    println!("Checking for updates at {UPDATE_MANIFEST_URL} (current v{current})...");

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()?;
    let manifest: UpdateManifest = client.get(UPDATE_MANIFEST_URL).send().await?.json().await?;

    if manifest.version.trim_start_matches('v') == current {
        println!("DodaRig v{current} is already up to date.");
        return Ok(());
    }

    #[cfg(target_os = "windows")]
    let (url, expected_sha) = (manifest.windows_url, manifest.windows_sha256);
    #[cfg(not(target_os = "windows"))]
    let (url, expected_sha) = (manifest.linux_url, manifest.linux_sha256);

    let url = url.ok_or_else(|| anyhow::anyhow!("no binary URL for this OS in latest.json"))?;
    println!("Downloading v{} from {url}...", manifest.version);
    let bytes = client.get(&url).send().await?.bytes().await?;

    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let actual_sha = hex::encode(hasher.finalize());

    if let Some(expected) = expected_sha {
        if !actual_sha.eq_ignore_ascii_case(expected.trim()) {
            anyhow::bail!("SHA-256 mismatch! expected={expected} actual={actual_sha}");
        }
        println!("SHA-256 verified: {actual_sha}");
    } else {
        tracing::warn!("latest.json has no sha256 field; computed {actual_sha}");
    }

    let exe = std::env::current_exe()?;
    let staging = exe.with_extension("new");
    std::fs::write(&staging, &bytes)?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o755))?;
    }

    let backup = exe.with_extension("old");
    let _ = std::fs::remove_file(&backup);
    if std::fs::rename(&exe, &backup).is_ok() {
        std::fs::rename(&staging, &exe)?;
        println!("Updated to v{}. Restart DodaRig to run the new version.", manifest.version);
    } else {
        println!(
            "Downloaded verified update to {}. Close DodaRig and rename it to {}.",
            staging.display(),
            exe.display()
        );
    }
    Ok(())
}

/// Check if the current UTC/local minute-of-day falls within a `"HH:MM-HH:MM"` window.
/// Supports overnight windows such as `"22:00-06:00"`.
pub fn is_within_schedule(window: &str) -> bool {
    let Some((start_s, end_s)) = window.split_once('-') else {
        return true;
    };
    let Some(start) = parse_hhmm(start_s.trim()) else {
        return true;
    };
    let Some(end) = parse_hhmm(end_s.trim()) else {
        return true;
    };
    let now = current_minute_of_day();
    if start <= end {
        now >= start && now < end
    } else {
        now >= start || now < end
    }
}

fn parse_hhmm(s: &str) -> Option<u16> {
    let (h_s, m_s) = s.split_once(':')?;
    let h: u16 = h_s.parse().ok()?;
    let m: u16 = m_s.parse().ok()?;
    if h < 24 && m < 60 {
        Some(h * 60 + m)
    } else {
        None
    }
}

fn current_minute_of_day() -> u16 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    ((secs / 60) % 1440) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_hhmm_and_schedule_format() {
        assert_eq!(parse_hhmm("22:30"), Some(22 * 60 + 30));
        assert_eq!(parse_hhmm("06:00"), Some(360));
        assert_eq!(parse_hhmm("25:00"), None);
        assert!(is_within_schedule("invalid"));
    }
}
