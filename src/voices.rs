use std::{process::Command, str};

#[cfg(target_os = "macos")]
extern "C" {
    fn mikra_install_voice(name: *const std::ffi::c_char) -> bool;
}

pub fn command(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        None | Some("list" | "ls") if args.len() <= 1 => list(),
        Some("install") => {
            let names: Vec<&str> = args[1..].iter().map(String::as_str).collect();
            install(&names)
        }
        _ => Err("Usage: mikra voices [list | install [<name>...]]".into()),
    }
}

#[cfg(target_os = "macos")]
fn list() -> Result<(), String> {
    let output = Command::new("/usr/bin/say")
        .args(["-v", "?"])
        .output()
        .map_err(|error| format!("Could not list voices (say): {error}"))?;
    let text = str::from_utf8(&output.stdout).unwrap_or("");
    println!("Installed macOS voices:");
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(name) = parts.next() else { continue };
        let locale = parts.next().unwrap_or("-");
        println!("  {name:<16} {locale:<8} {}", language_name(locale));
    }
    println!();
    println!("Mikra defaults: Yuri (ru), Daniel (en).");
    println!("Install with: mikra voices install Yuri Daniel");
    Ok(())
}

#[cfg(target_os = "linux")]
fn list() -> Result<(), String> {
    let output = Command::new("espeak-ng").args(["--voices"]).output();
    let output = match output {
        Ok(output) if output.status.success() => output,
        _ => {
            print_install_espeak();
            return Ok(());
        }
    };
    let text = str::from_utf8(&output.stdout).unwrap_or("");
    println!("Installed eSpeak NG voices (language codes):");
    let mut seen = std::collections::HashSet::new();
    for line in text.lines().skip(1) {
        let mut parts = line.split_whitespace();
        let _priority = parts.next();
        let language = parts.next().unwrap_or("");
        let _age = parts.next();
        let _gender = parts.next();
        let voice = parts.next().unwrap_or("");
        if language.is_empty() || !seen.insert(language.to_string()) {
            continue;
        }
        println!("  {language:<10} {voice}");
    }
    println!();
    println!("Mikra uses ru+m3 and en-us+m3 by default.");
    println!("Set voice_ru/voice_en in config.conf to pick a specific voice.");
    Ok(())
}

#[cfg(target_os = "macos")]
fn install(names: &[&str]) -> Result<(), String> {
    let voices = installed_voices()?;
    if names.is_empty() {
        install_one("Yuri", &voices)?;
        install_one("Daniel", &voices)?;
        return Ok(());
    }
    for name in names {
        install_one(name, &voices)?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn install_one(name: &str, voices: &[String]) -> Result<(), String> {
    if voices.iter().any(|v| v.eq_ignore_ascii_case(name)) {
        println!("{name}: already installed");
        return Ok(());
    }
    let c_name = std::ffi::CString::new(name).map_err(|error| error.to_string())?;
    let started = unsafe { mikra_install_voice(c_name.as_ptr()) };
    if started {
        println!("{name}: download started in the background. Verify with `mikra voices`.");
        return Ok(());
    }
    open_macos_voice_settings()?;
    println!("{name}: could not start the download automatically.");
    println!("  Opened System Settings → Accessibility → Spoken Content.");
    println!("  Choose the system voice and download {name} there.");
    Ok(())
}

#[cfg(target_os = "linux")]
fn install(names: &[&str]) -> Result<(), String> {
    let output = Command::new("espeak-ng").args(["--voices"]).output();
    let output = match output {
        Ok(output) if output.status.success() => output,
        _ => {
            print_install_espeak();
            return Ok(());
        }
    };
    let text = str::from_utf8(&output.stdout).unwrap_or("");
    let mut languages = Vec::new();
    let mut voices = Vec::new();
    for line in text.lines().skip(1) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if let Some(language) = parts.get(1) {
            languages.push((*language).to_string());
        }
        if let Some(voice) = parts.get(3) {
            voices.push((*voice).to_string());
        }
    }
    if names.is_empty() {
        println!("eSpeak NG is installed. Mikra uses ru+m3 and en-us+m3 by default.");
        println!("Run `mikra voices list` to see available languages and voices.");
        return Ok(());
    }
    for name in names {
        let found = languages.iter().any(|v| v.eq_ignore_ascii_case(name))
            || voices.iter().any(|v| v.eq_ignore_ascii_case(name));
        if found {
            println!("{name}: available. Set voice_ru/voice_en = {name} in config.conf.");
        } else {
            println!("{name}: not found. Run `mikra voices list` to see available voices.");
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn installed_voices() -> Result<Vec<String>, String> {
    let output = Command::new("/usr/bin/say")
        .args(["-v", "?"])
        .output()
        .map_err(|error| format!("Could not list voices (say): {error}"))?;
    let text = str::from_utf8(&output.stdout).unwrap_or("");
    let mut voices = Vec::new();
    for line in text.lines() {
        if let Some(name) = line.split_whitespace().next() {
            voices.push(name.to_string());
        }
    }
    Ok(voices)
}

#[cfg(target_os = "macos")]
fn language_name(locale: &str) -> &'static str {
    match locale.split('_').next().unwrap_or("") {
        "ru" => "Russian",
        "en" => "English",
        "de" => "German",
        "es" => "Spanish",
        "fr" => "French",
        "it" => "Italian",
        "pt" => "Portuguese",
        "zh" => "Chinese",
        "ja" => "Japanese",
        "ko" => "Korean",
        _ => "",
    }
}

#[cfg(target_os = "macos")]
fn open_macos_voice_settings() -> Result<(), String> {
    Command::new("open")
        .arg("x-apple.systempreferences:com.apple.preference.universalaccess?TextToSpeech")
        .status()
        .map(|_| ())
        .map_err(|error| format!("Could not open System Settings: {error}"))
}

#[cfg(target_os = "linux")]
fn print_install_espeak() {
    println!("eSpeak NG is not installed.");
    println!("  Fedora:  sudo dnf install espeak-ng");
    println!("  Debian:  sudo apt install espeak-ng");
}
