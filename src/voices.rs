use std::{process::Command, str};

#[cfg(target_os = "linux")]
use crate::config::{Language, Paths};
#[cfg(target_os = "linux")]
use std::{
    fs,
    path::{Path, PathBuf},
};

#[cfg(target_os = "macos")]
extern "C" {
    fn mikra_install_voice(name: *const std::ffi::c_char) -> bool;
}

#[cfg(target_os = "linux")]
pub struct PiperVoice {
    pub alias: &'static str,
    pub id: &'static str,
    pub lang: &'static str,
    pub gender: &'static str,
    pub default_for_lang: bool,
    pub hf_path: &'static str,
}

#[cfg(target_os = "linux")]
pub const PIPER_VOICES: &[PiperVoice] = &[
    PiperVoice {
        alias: "dmitri",
        id: "ru_RU-dmitri-medium",
        lang: "ru",
        gender: "male",
        default_for_lang: true,
        hf_path: "ru/ru_RU/dmitri/medium/ru_RU-dmitri-medium",
    },
    PiperVoice {
        alias: "denis",
        id: "ru_RU-denis-medium",
        lang: "ru",
        gender: "male",
        default_for_lang: false,
        hf_path: "ru/ru_RU/denis/medium/ru_RU-denis-medium",
    },
    PiperVoice {
        alias: "ruslan",
        id: "ru_RU-ruslan-medium",
        lang: "ru",
        gender: "male",
        default_for_lang: false,
        hf_path: "ru/ru_RU/ruslan/medium/ru_RU-ruslan-medium",
    },
    PiperVoice {
        alias: "irina",
        id: "ru_RU-irina-medium",
        lang: "ru",
        gender: "female",
        default_for_lang: false,
        hf_path: "ru/ru_RU/irina/medium/ru_RU-irina-medium",
    },
    PiperVoice {
        alias: "ryan",
        id: "en_US-ryan-medium",
        lang: "en",
        gender: "male",
        default_for_lang: true,
        hf_path: "en/en_US/ryan/medium/en_US-ryan-medium",
    },
    PiperVoice {
        alias: "alan",
        id: "en_GB-alan-medium",
        lang: "en",
        gender: "male",
        default_for_lang: false,
        hf_path: "en/en_GB/alan/medium/en_GB-alan-medium",
    },
    PiperVoice {
        alias: "lessac",
        id: "en_US-lessac-medium",
        lang: "en",
        gender: "female",
        default_for_lang: false,
        hf_path: "en/en_US/lessac/medium/en_US-lessac-medium",
    },
    PiperVoice {
        alias: "thorsten",
        id: "de_DE-thorsten-medium",
        lang: "de",
        gender: "male",
        default_for_lang: true,
        hf_path: "de/de_DE/thorsten/medium/de_DE-thorsten-medium",
    },
    PiperVoice {
        alias: "davefx",
        id: "es_ES-davefx-medium",
        lang: "es",
        gender: "male",
        default_for_lang: true,
        hf_path: "es/es_ES/davefx/medium/es_ES-davefx-medium",
    },
    PiperVoice {
        alias: "tom",
        id: "fr_FR-tom-medium",
        lang: "fr",
        gender: "male",
        default_for_lang: true,
        hf_path: "fr/fr_FR/tom/medium/fr_FR-tom-medium",
    },
];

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
pub fn find_piper_binary(user_data: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = user_data {
        let bundled = dir.join("piper/piper");
        if bundled.is_file() {
            return Some(bundled);
        }
    }
    if Command::new("piper")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
    {
        return Some(PathBuf::from("piper"));
    }
    None
}

#[cfg(target_os = "linux")]
fn model_ready(model: &Path) -> bool {
    let json = PathBuf::from(format!("{}.json", model.display()));
    model.is_file()
        && json.is_file()
        && fs::metadata(model).is_ok_and(|meta| meta.len() > 1024)
        && fs::metadata(&json).is_ok_and(|meta| meta.len() > 16)
}

#[cfg(target_os = "linux")]
pub fn resolve_piper_model(
    user_data: Option<&Path>,
    language: Language,
    requested: &str,
) -> Result<Option<PathBuf>, String> {
    let voices_dir = user_data.map(|dir| dir.join("voices"));
    if requested.is_empty() {
        let Some(dir) = voices_dir else {
            return Ok(None);
        };
        let code = language.code();
        if let Some(voice) = PIPER_VOICES
            .iter()
            .find(|voice| voice.lang == code && voice.default_for_lang)
        {
            let path = dir.join(format!("{}.onnx", voice.id));
            if model_ready(&path) {
                return Ok(Some(path));
            }
        }
        for voice in PIPER_VOICES.iter().filter(|voice| voice.lang == code) {
            let path = dir.join(format!("{}.onnx", voice.id));
            if model_ready(&path) {
                return Ok(Some(path));
            }
        }
        return Ok(None);
    }

    if requested.ends_with(".onnx") || requested.contains('/') {
        let path = PathBuf::from(requested);
        return if model_ready(&path) {
            Ok(Some(path))
        } else {
            Err(format!(
                "Neural voice model {requested:?} is missing its .onnx or .onnx.json file."
            ))
        };
    }

    if let Some(voice) = PIPER_VOICES.iter().find(|voice| {
        voice.alias.eq_ignore_ascii_case(requested) || voice.id.eq_ignore_ascii_case(requested)
    }) {
        if let Some(dir) = &voices_dir {
            let path = dir.join(format!("{}.onnx", voice.id));
            if model_ready(&path) {
                return Ok(Some(path));
            }
        }
        return Err(format!(
            "Neural voice {:?} is not installed. Run: mikra voices install {}",
            voice.alias, voice.alias
        ));
    }

    if let Some(dir) = voices_dir {
        let custom = dir.join(format!("{requested}.onnx"));
        if model_ready(&custom) {
            return Ok(Some(custom));
        }
    }
    Ok(None)
}

#[cfg(target_os = "linux")]
pub fn model_sample_rate(model: &Path) -> u32 {
    let json_path = PathBuf::from(format!("{}.json", model.display()));
    fs::read_to_string(json_path)
        .ok()
        .and_then(|contents| parse_sample_rate(&contents))
        .unwrap_or(22050)
}

#[cfg(any(target_os = "linux", test))]
fn parse_sample_rate(json: &str) -> Option<u32> {
    let (_, rest) = json.split_once("\"sample_rate\"")?;
    let rest = rest.trim_start().strip_prefix(':')?.trim_start();
    let digits: String = rest.chars().take_while(|ch| ch.is_ascii_digit()).collect();
    digits.parse::<u32>().ok().filter(|&rate| rate >= 8000)
}

#[cfg(target_os = "linux")]
fn list() -> Result<(), String> {
    let user_data = Paths::user_data();
    let piper_installed = find_piper_binary(user_data.as_deref()).is_some();
    let voices_dir = user_data.as_deref().map(|dir| dir.join("voices"));

    println!(
        "Neural voices (Piper engine: {}):",
        if piper_installed {
            "installed"
        } else {
            "not installed — run `mikra voices install`"
        }
    );
    for voice in PIPER_VOICES {
        let installed = voices_dir
            .as_ref()
            .is_some_and(|dir| model_ready(&dir.join(format!("{}.onnx", voice.id))));
        let state = if installed { "installed" } else { "available" };
        let default_note = if voice.default_for_lang {
            format!(" (default {})", voice.lang)
        } else {
            String::new()
        };
        println!(
            "  {:<10} {:<3} {:<24} {:<7} {state}{default_note}",
            voice.alias, voice.lang, voice.id, voice.gender
        );
    }
    println!();
    println!("Install natural neural voices: mikra voices install");
    println!("Install specific voices:       mikra voices install denis alan");
    println!("Select in config.conf:         voice_ru = denis / voice_en = alan");

    if let Ok(output) = Command::new("espeak-ng").arg("--version").output() {
        if output.status.success() {
            println!(
                "\nFallback engine: eSpeak NG (used automatically until neural voices are installed)."
            );
        }
    } else {
        print_install_espeak();
    }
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
fn download_to(url: &str, destination: &Path) -> Result<(), String> {
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    let temp = destination.with_extension(format!("part.{}", std::process::id()));
    let status = Command::new("curl")
        .args([
            "-fL",
            "--proto",
            "=https",
            "--connect-timeout",
            "15",
            "--max-time",
            "600",
            "-o",
        ])
        .arg(&temp)
        .arg(url)
        .status()
        .map_err(|error| format!("Voice downloads require curl: {error}"))?;
    if !status.success() {
        let _ = fs::remove_file(&temp);
        return Err(format!("Failed to download {url}"));
    }
    fs::rename(&temp, destination).map_err(|error| {
        let _ = fs::remove_file(&temp);
        format!("{}: {error}", destination.display())
    })
}

#[cfg(target_os = "linux")]
fn ensure_piper_engine(user_data: &Path) -> Result<(), String> {
    if find_piper_binary(Some(user_data)).is_some() {
        return Ok(());
    }
    let archive = match std::env::consts::ARCH {
        "x86_64" => "piper_linux_x86_64.tar.gz",
        "aarch64" => "piper_linux_aarch64.tar.gz",
        arch => {
            return Err(format!(
                "No prebuilt Piper binary for {arch}. Install `piper` in PATH."
            ))
        }
    };
    let url = format!("https://github.com/rhasspy/piper/releases/download/2023.11.14-2/{archive}");
    fs::create_dir_all(user_data).map_err(|error| format!("{}: {error}", user_data.display()))?;
    let tarball = user_data.join(format!("piper-{}.tar.gz", std::process::id()));
    println!("Downloading Piper neural speech engine (~26 MB)...");
    download_to(&url, &tarball)?;

    let extract = Command::new("tar")
        .arg("-xzf")
        .arg(&tarball)
        .arg("-C")
        .arg(user_data)
        .status();
    let _ = fs::remove_file(&tarball);
    match extract {
        Ok(status) if status.success() && user_data.join("piper/piper").is_file() => {
            let dir = user_data.join("piper");
            println!("Piper engine installed in {}", dir.display());
            Ok(())
        }
        Ok(status) => Err(format!("Extracting Piper archive failed ({status}).")),
        Err(error) => Err(format!("Could not run tar: {error}")),
    }
}

#[cfg(target_os = "linux")]
fn install_piper_voice(voices_dir: &Path, voice: &PiperVoice) -> Result<(), String> {
    let onnx = voices_dir.join(format!("{}.onnx", voice.id));
    let json = voices_dir.join(format!("{}.onnx.json", voice.id));
    if model_ready(&onnx) {
        println!("{} ({}): already installed", voice.alias, voice.id);
        return Ok(());
    }
    let base = format!(
        "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/{}",
        voice.hf_path
    );
    println!(
        "Downloading neural voice {} ({}, ~60 MB)...",
        voice.alias, voice.id
    );
    download_to(&format!("{base}.onnx.json"), &json)?;
    download_to(&format!("{base}.onnx"), &onnx)?;
    println!("{} ({}): installed", voice.alias, voice.id);
    Ok(())
}

#[cfg(target_os = "linux")]
fn install(names: &[&str]) -> Result<(), String> {
    let user_data = Paths::user_data().ok_or("HOME is unset")?;
    ensure_piper_engine(&user_data)?;
    let voices_dir = user_data.join("voices");
    let targets: &[&str] = if names.is_empty() {
        &["dmitri", "ryan"]
    } else {
        names
    };

    for &name in targets {
        let Some(voice) = PIPER_VOICES.iter().find(|voice| {
            voice.alias.eq_ignore_ascii_case(name) || voice.id.eq_ignore_ascii_case(name)
        }) else {
            let known: Vec<&str> = PIPER_VOICES.iter().map(|voice| voice.alias).collect();
            return Err(format!(
                "Unknown neural voice {name:?}. Available voices: {}",
                known.join(", ")
            ));
        };
        install_piper_voice(&voices_dir, voice)?;
    }
    println!("Done. Mikra will use neural voices automatically.");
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
    println!("Fallback eSpeak NG is not installed.");
    println!("  Fedora:  sudo dnf install espeak-ng");
    println!("  Debian:  sudo apt install espeak-ng");
}

#[cfg(test)]
mod tests {
    use super::parse_sample_rate;

    #[test]
    fn extracts_sample_rate_from_piper_config() {
        let sample = r#"{"audio": {"sample_rate": 22050, "quality": "medium"}}"#;
        assert_eq!(parse_sample_rate(sample), Some(22050));
        assert_eq!(parse_sample_rate("{}"), None);
    }
}
