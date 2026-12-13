use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const RELEASES: &str = "https://github.com/RUdolf1517/Mikra/releases";

fn version(value: &str) -> Option<(u32, u32, u32)> {
    if !value.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let mut parts = value.split('.');
    let release = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    parts.next().is_none().then_some(release)
}

fn head(url: &str, format: &str) -> Result<String, String> {
    let output = Command::new("curl")
        .args([
            "-q",
            "-sSLI",
            "--max-time",
            "10",
            "--proto",
            "=https",
            "-o",
            "/dev/null",
            "-w",
            format,
            url,
        ])
        .output()
        .map_err(|error| format!("Update check needs curl: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "Update check failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn latest() -> Result<Option<String>, String> {
    let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "macos-arm64",
        // Fedora builds and ships the x86_64 binary.
        ("linux", "x86_64") => "fedora-44-x86_64",
        _ => return Ok(None),
    };
    let response = head(
        &format!("{RELEASES}/latest"),
        "%{http_code} %{url_effective}",
    )?;
    let url = response
        .strip_prefix("200 ")
        .ok_or("GitHub Releases did not respond successfully.")?;
    let tag = url
        .strip_prefix(RELEASES)
        .and_then(|url| url.strip_prefix("/tag/v"))
        .ok_or("GitHub did not return a release tag.")?;
    let remote = version(tag).ok_or("GitHub did not return a stable version.")?;
    let current = version(env!("CARGO_PKG_VERSION")).ok_or("Invalid installed version.")?;
    if remote <= current {
        return Ok(None);
    }
    let asset = format!("{RELEASES}/download/v{tag}/mikra-v{tag}-{platform}.tar.gz");
    match head(&asset, "%{http_code}")?.as_str() {
        "200" => Ok(Some(format!("v{tag}"))),
        "404" => Ok(None),
        _ => Err("GitHub could not verify the release archive.".into()),
    }
}

fn epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn snoozed(config: &Path) -> bool {
    fs::read_to_string(config.with_file_name("updates-snooze"))
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .is_some_and(|until| until > epoch())
}

fn skipped(config: &Path, tag: &str) -> bool {
    fs::read_to_string(config.with_file_name("updates-skipped"))
        .is_ok_and(|value| value.trim() == tag)
}

#[cfg(target_os = "linux")]
fn install() -> Result<(), String> {
    // Share validation, locking and rollback with the optional systemd timer.
    let status = Command::new("bash")
        .args([
            "-c",
            include_str!("../packaging/fedora-update.sh"),
            "mikra-fedora-update",
        ])
        .status()
        .map_err(|e| format!("Could not launch the Fedora updater: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "Fedora updater failed ({status}). See the error above."
        ))
    }
}

#[cfg(target_os = "macos")]
fn install() -> Result<(), String> {
    println!("To update Mikra with Homebrew, run:\nbrew update && brew upgrade RUdolf1517/mikra/mikra\nThen quit and reopen Mikra.");
    Ok(())
}

pub fn command(config: &Path, action: Option<&str>) -> Result<(), String> {
    if action == Some("install") {
        return install();
    }
    let save = |file, value: String| -> Result<(), String> {
        fs::create_dir_all(config.parent().unwrap())
            .and_then(|()| fs::write(config.with_file_name(file), value))
            .map_err(|error| format!("Could not save update preference: {error}"))
    };
    if action == Some("later") {
        save("updates-snooze", (epoch() + 86400).to_string())?;
        println!("Update reminders paused for 24 hours.");
        return Ok(());
    }
    if !matches!(action, None | Some("open" | "skip")) {
        return Err("Usage: mikra updates [install | open | later | skip]".into());
    }
    let Some(tag) = latest()? else {
        println!("No newer release is available for this platform.");
        return Ok(());
    };
    let url = format!("{RELEASES}/tag/{tag}");
    match action {
        Some("skip") => {
            save("updates-skipped", tag.clone())?;
            println!("Skipped {tag}.");
        }
        Some("open") => {
            let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
            let result = Command::new(opener).arg(url).status().map_err(|error| error.to_string())?;
            if !result.success() {
                return Err("Could not open the release page.".into());
            }
        }
        _ => println!("Mikra {tag} is available. Changelog and download: {url}\nRun mikra updates install to update, or use open, later or skip."),
    }
    Ok(())
}

pub struct Checker {
    config: PathBuf,
    interval: Duration,
    next: Instant,
    result: Option<Receiver<Option<String>>>,
    pending: Option<String>,
    next_filter: Instant,
    pub notice: String,
}

impl Checker {
    pub fn new(config: PathBuf, hours: u32) -> Self {
        Self {
            config,
            interval: Duration::from_secs(u64::from(hours) * 3600),
            next: Instant::now(),
            result: None,
            pending: None,
            next_filter: Instant::now(),
            notice: String::new(),
        }
    }

    pub fn poll(&mut self) -> bool {
        if self.interval.is_zero() {
            return false;
        }
        let now = Instant::now();
        if now >= self.next && self.result.is_none() {
            self.next = now + self.interval;
            if !snoozed(&self.config) {
                let (send, receive) = mpsc::channel();
                if std::thread::Builder::new()
                    .spawn(move || {
                        let _ = send.send(latest().ok().flatten());
                    })
                    .is_ok()
                {
                    self.result = Some(receive);
                }
            }
        }
        if let Some(result) = self
            .result
            .as_ref()
            .and_then(|result| match result.try_recv() {
                Ok(tag) => Some(tag),
                Err(mpsc::TryRecvError::Disconnected) => Some(None),
                Err(mpsc::TryRecvError::Empty) => None,
            })
        {
            self.result = None;
            self.pending = result;
            self.next_filter = now;
        }
        if now < self.next_filter {
            return false;
        }
        self.next_filter = now + Duration::from_secs(1);
        let notice = self
            .pending
            .as_deref()
            .filter(|tag| !snoozed(&self.config) && !skipped(&self.config, tag))
            .map_or_else(String::new, |tag| {
                format!("Mikra {tag} available · mikra updates")
            });
        if self.notice == notice {
            return false;
        }
        self.notice = notice;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_disconnect_does_not_block_future_checks() {
        let mut checker = Checker::new(PathBuf::from("config.conf"), 1);
        checker.next = Instant::now() + Duration::from_secs(60);
        let (sender, receiver) = mpsc::channel();
        checker.result = Some(receiver);
        drop(sender);
        checker.poll();
        assert!(checker.result.is_none());
    }

    #[test]
    fn stable_versions_compare_numerically() {
        assert_eq!(version("+1.2.3"), None);
        assert!(version("0.10.0") > version("0.2.9"));
        assert_eq!(version("1.2.3-rc"), None);
        assert_eq!(version("1.2.3.4"), None);
    }
}
