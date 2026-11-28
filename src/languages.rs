use crate::config::Paths;
use std::{fs, io::Write, process::Command};

pub const PACKS: &[&str] = &["de", "es", "fr", "he"];

pub fn command(paths: &Paths, args: &[String]) -> Result<(), String> {
    let usage = "Usage: mikra languages [install | remove <de | es | fr | he>]";
    if args.is_empty() {
        println!("en, ru: bundled");
        for code in PACKS {
            let installed = paths.language_file(code).is_file();
            println!(
                "{code}: {}",
                if installed { "installed" } else { "available" }
            );
        }
        return Ok(());
    }
    let [action, code] = args else {
        return Err(usage.into());
    };
    if !PACKS.contains(&code.as_str()) {
        return Err(usage.into());
    }
    let path = paths.language_file(code);
    if action == "remove" {
        fs::remove_file(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        println!("Removed the {code} dictionary.");
        return Ok(());
    }
    if action != "install" {
        return Err(usage.into());
    }
    let url = format!("https://raw.githubusercontent.com/hermitdave/FrequencyWords/525f9b560de45753a5ea01069454e72e9aa541c6/content/2018/{code}/{code}_50k.txt");
    let output = Command::new("curl")
        .args([
            "-qfsSL",
            "--proto",
            "=https",
            "--max-time",
            "30",
            "--max-filesize",
            "2000000",
            &url,
        ])
        .output()
        .map_err(|error| format!("Language downloads need curl: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "Download failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let source = std::str::from_utf8(&output.stdout).map_err(|error| error.to_string())?;
    let words: Vec<_> = source
        .lines()
        .filter_map(|line| {
            let (word, count) = line.split_once(' ')?;
            count.trim().parse::<u64>().ok().map(|_| word)
        })
        .take(2500)
        .collect();
    if words.len() != 2500 {
        return Err("The downloaded dictionary is incomplete.".into());
    }
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    let store = || -> std::io::Result<()> {
        fs::create_dir_all(path.parent().unwrap())?;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        let result = file
            .write_all(words.join("\n").as_bytes())
            .and_then(|()| fs::rename(&temporary, &path));
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    };
    store().map_err(|error| format!("{}: {error}", path.display()))?;
    if code == "he" {
        println!(
            "Installed he. Hebrew works automatically with language = auto, or set language = he in config.conf."
        );
        if cfg!(target_os = "macos") {
            println!("Install the Hebrew system voice if needed: mikra voices install Carmit");
        }
    } else {
        println!("Installed {code}. Set language = {code} in config.conf.");
        if cfg!(target_os = "macos") {
            println!(
                "Install the matching system voice in Accessibility → Read & Speak if needed."
            );
        }
    }
    Ok(())
}
