use std::{process::Command, str};

#[cfg(target_os = "linux")]
use crate::config::{Language, Paths};
#[cfg(target_os = "linux")]
use std::{
    fs,
    path::{Path, PathBuf},
};

#[cfg(target_os = "macos")]
use crate::macos::audio::mikra_install_voice;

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
pub struct RhvoiceVoice {
    pub alias: &'static str,
    pub profile: &'static str,
    pub lang: &'static str,
    pub lang_dir: &'static str,
    pub repo: &'static str,
    pub gender: &'static str,
    pub default_for_lang: bool,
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

#[cfg(target_os = "linux")]
pub const RHVOICE_VOICES: &[RhvoiceVoice] = &[
    RhvoiceVoice {
        alias: "yuriy",
        profile: "Yuriy",
        lang: "ru",
        lang_dir: "Russian",
        repo: "yuriy-rus",
        gender: "male",
        default_for_lang: true,
    },
    RhvoiceVoice {
        alias: "aleksandr",
        profile: "Aleksandr",
        lang: "ru",
        lang_dir: "Russian",
        repo: "aleksandr-rus",
        gender: "male",
        default_for_lang: false,
    },
    RhvoiceVoice {
        alias: "aleksandr-hq",
        profile: "Aleksandr-hq",
        lang: "ru",
        lang_dir: "Russian",
        repo: "aleksandr-hq-rus",
        gender: "male",
        default_for_lang: false,
    },
    RhvoiceVoice {
        alias: "pavel",
        profile: "Pavel",
        lang: "ru",
        lang_dir: "Russian",
        repo: "pavel-rus",
        gender: "male",
        default_for_lang: false,
    },
    RhvoiceVoice {
        alias: "artemiy",
        profile: "Artemiy",
        lang: "ru",
        lang_dir: "Russian",
        repo: "artemiy-rus",
        gender: "male",
        default_for_lang: false,
    },
    RhvoiceVoice {
        alias: "bdl",
        profile: "Bdl",
        lang: "en",
        lang_dir: "English",
        repo: "bdl-eng",
        gender: "male",
        default_for_lang: true,
    },
    RhvoiceVoice {
        alias: "slt",
        profile: "Slt",
        lang: "en",
        lang_dir: "English",
        repo: "slt-eng",
        gender: "female",
        default_for_lang: false,
    },
    RhvoiceVoice {
        alias: "rhvoice-alan",
        profile: "Alan",
        lang: "en",
        lang_dir: "English",
        repo: "alan-eng",
        gender: "male",
        default_for_lang: false,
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
    println!("Mikra defaults: Yuri (ru), Daniel (en), Carmit (he).");
    println!("Install with: mikra voices install Yuri Daniel");
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn find_piper_binary(user_data: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = user_data {
        let bundled = dir.join("piper/piper");
        if is_executable(&bundled) {
            return Some(bundled);
        }
    }
    executable("piper")
}

#[cfg(target_os = "linux")]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(target_os = "linux")]
fn executable(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(name))
        .find(|path| is_executable(path))
}

#[cfg(target_os = "linux")]
pub fn find_rhvoice_binary(user_data: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = user_data {
        let bundled = dir.join("rhvoice/RHVoice-test");
        if bundled.is_file() {
            return Some(bundled);
        }
    }
    executable("RHVoice-test").or_else(|| executable("rhvoice.test"))
}

#[cfg(target_os = "linux")]
fn model_ready(model: &Path) -> bool {
    let json = PathBuf::from(format!("{}.json", model.display()));
    model.is_file()
        && json.is_file()
        && fs::metadata(model).is_ok_and(|meta| meta.len() > 1024)
        && model_sample_rate(model).is_ok()
}

#[cfg(target_os = "linux")]
fn info_ready(path: &Path) -> bool {
    path.is_file() && fs::metadata(path).is_ok_and(|meta| meta.len() > 8)
}

#[cfg(target_os = "linux")]
fn rhvoice_voice_ready(data_dir: &Path, voice: &RhvoiceVoice) -> bool {
    info_ready(
        &data_dir
            .join("languages")
            .join(voice.lang_dir)
            .join("language.info"),
    ) && info_ready(&data_dir.join("voices").join(voice.alias).join("voice.info"))
}

#[cfg(target_os = "linux")]
fn system_rhvoice_has_voice(voice: &RhvoiceVoice) -> bool {
    for root in [
        "/usr/share/RHVoice/voices",
        "/usr/local/share/RHVoice/voices",
    ] {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if (name.eq_ignore_ascii_case(voice.alias) || name.eq_ignore_ascii_case(voice.profile))
                && info_ready(&entry.path().join("voice.info"))
            {
                return true;
            }
        }
    }
    false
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
pub fn resolve_rhvoice(
    user_data: Option<&Path>,
    language: Language,
    requested: &str,
) -> Result<Option<(String, Option<PathBuf>)>, String> {
    let data_dir = user_data.map(|dir| dir.join("rhvoice/data"));
    if requested.is_empty() {
        let Some(dir) = data_dir else {
            return Ok(None);
        };
        let code = language.code();
        if let Some(voice) = RHVOICE_VOICES
            .iter()
            .find(|voice| voice.lang == code && voice.default_for_lang)
            .filter(|voice| rhvoice_voice_ready(&dir, voice))
            .or_else(|| {
                RHVOICE_VOICES
                    .iter()
                    .find(|voice| voice.lang == code && rhvoice_voice_ready(&dir, voice))
            })
        {
            return Ok(Some((voice.profile.to_owned(), Some(dir))));
        }
        return Ok(None);
    }

    if let Some(profile) = requested.strip_prefix("rhvoice:") {
        let profile = profile.trim();
        if profile.is_empty() {
            return Err(
                "Specify a profile name after \"rhvoice:\" (for example rhvoice:Yuriy).".into(),
            );
        }
        let custom_dir = data_dir.filter(|dir| dir.join("languages").is_dir());
        return Ok(Some((profile.to_owned(), custom_dir)));
    }

    if let Some(voice) = RHVOICE_VOICES
        .iter()
        .find(|voice| voice.alias.eq_ignore_ascii_case(requested))
    {
        if let Some(dir) = data_dir.filter(|dir| rhvoice_voice_ready(dir, voice)) {
            return Ok(Some((voice.profile.to_owned(), Some(dir))));
        }
        if system_rhvoice_has_voice(voice) {
            return Ok(Some((voice.profile.to_owned(), None)));
        }
        return Err(format!(
            "Compact voice {:?} is not installed. Run: mikra voices install {}",
            voice.alias, voice.alias
        ));
    }

    Ok(None)
}

#[cfg(target_os = "linux")]
pub fn model_sample_rate(model: &Path) -> Result<u32, String> {
    let json_path = PathBuf::from(format!("{}.json", model.display()));
    fs::read_to_string(json_path)
        .ok()
        .and_then(|contents| parse_sample_rate(&contents))
        .ok_or_else(|| {
            format!(
                "Missing or invalid sample_rate in {}. Reinstall this voice.",
                model.display()
            )
        })
}

#[cfg(any(target_os = "linux", test))]
fn parse_sample_rate(json: &str) -> Option<u32> {
    let (_, rest) = json.split_once("\"sample_rate\"")?;
    let rest = rest.trim_start().strip_prefix(':')?.trim_start();
    let digits: String = rest.chars().take_while(|ch| ch.is_ascii_digit()).collect();
    digits
        .parse::<u32>()
        .ok()
        .filter(|rate| (8000..=384000).contains(rate))
}

#[cfg(target_os = "linux")]
pub fn has_downloadable_pack(language: Language) -> bool {
    let code = language.code();
    PIPER_VOICES.iter().any(|voice| voice.lang == code)
        || RHVOICE_VOICES.iter().any(|voice| voice.lang == code)
}

#[cfg(target_os = "linux")]
fn list() -> Result<(), String> {
    let user_data = Paths::user_data();
    let piper_installed = find_piper_binary(user_data.as_deref()).is_some();
    let rhvoice_installed = find_rhvoice_binary(user_data.as_deref()).is_some();
    let voices_dir = user_data.as_deref().map(|dir| dir.join("voices"));
    let rhvoice_data = user_data.as_deref().map(|dir| dir.join("rhvoice/data"));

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
            "  {:<13} {:<3} {:<24} {:<7} {state}{default_note}",
            voice.alias, voice.lang, voice.id, voice.gender
        );
    }

    println!();
    println!(
        "Compact synthetic voices (RHVoice engine: {}):",
        if rhvoice_installed {
            "installed"
        } else {
            "not installed — run `mikra voices install yuriy bdl`"
        }
    );
    for voice in RHVOICE_VOICES {
        let installed = rhvoice_data
            .as_ref()
            .is_some_and(|dir| rhvoice_voice_ready(dir, voice))
            || system_rhvoice_has_voice(voice);
        let state = if installed { "installed" } else { "available" };
        println!(
            "  {:<13} {:<3} {:<24} {:<7} {state}",
            voice.alias, voice.lang, voice.profile, voice.gender
        );
    }

    println!();
    println!("Install natural neural voices: mikra voices install");
    println!("Install compact Yuri + Bdl:    mikra voices install yuriy bdl");
    println!("Select in config.conf:         voice_ru = yuriy / voice_en = bdl");
    println!("Robotic mode for Piper:        robotic = true");

    if let Ok(output) = Command::new("espeak-ng").arg("--version").output() {
        if output.status.success() {
            println!(
                "\nFallback engine: eSpeak NG (used automatically for he and when no Piper or RHVoice voice is active)."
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
fn extract_github_archive(url: &str, destination: &Path) -> Result<(), String> {
    let parent = destination
        .parent()
        .ok_or_else(|| format!("Invalid destination {}", destination.display()))?;
    fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    let pid = std::process::id();
    let tarball = parent.join(format!(".archive-{pid}.tar.gz"));
    let staging = parent.join(format!(".staging-{pid}"));
    let _ = fs::remove_dir_all(&staging);
    download_to(url, &tarball)?;
    fs::create_dir_all(&staging).map_err(|error| {
        let _ = fs::remove_file(&tarball);
        format!("{}: {error}", staging.display())
    })?;
    let extract = Command::new("tar")
        .arg("-xzf")
        .arg(&tarball)
        .arg("--strip-components=1")
        .arg("-C")
        .arg(&staging)
        .status();
    let _ = fs::remove_file(&tarball);
    match extract {
        Ok(status) if status.success() => {}
        Ok(status) => {
            let _ = fs::remove_dir_all(&staging);
            return Err(format!("Extracting {url} failed ({status})."));
        }
        Err(error) => {
            let _ = fs::remove_dir_all(&staging);
            return Err(format!("Could not run tar: {error}"));
        }
    }
    let _ = fs::remove_dir_all(destination);
    fs::rename(&staging, destination).map_err(|error| {
        let _ = fs::remove_dir_all(&staging);
        format!("{}: {error}", destination.display())
    })
}

#[cfg(target_os = "linux")]
fn ensure_piper_engine(user_data: &Path) -> Result<(), String> {
    let dest = user_data.join("piper");
    if let Some(binary) = find_piper_binary(Some(user_data)) {
        if crate::speech::piper_works(&binary) {
            return Ok(());
        }
    }
    if dest.is_symlink() || (dest.exists() && !dest.is_dir()) {
        return Err(format!(
            "Cannot replace {}. Repair the Piper path manually.",
            dest.display()
        ));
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
    let stage = user_data.join(format!(".piper-install-{}", std::process::id()));
    fs::create_dir(&stage).map_err(|e| format!("{}: {e}", stage.display()))?;
    let result = (|| -> Result<(), String> {
        let candidate = stage.join("engine");
        println!("Downloading Piper neural speech engine (~26 MB)...");
        extract_github_archive(&url, &candidate)?;
        if !crate::speech::piper_works(&candidate.join("piper")) {
            return Err("Downloaded Piper failed its startup check.".into());
        }

        // Keep the entire old engine (including any local additions) outside
        // staging. Never overwrite an earlier recovery copy.
        let backup = user_data.join(format!("piper-backup-{}", std::process::id()));
        let replacing = dest.try_exists().map_err(|e| e.to_string())?;
        if replacing {
            fs::create_dir(&backup).map_err(|e| format!("{}: {e}", backup.display()))?;
            fs::rename(&dest, backup.join("piper")).map_err(|e| e.to_string())?;
        }
        if let Err(e) = fs::rename(&candidate, &dest) {
            if replacing {
                fs::rename(backup.join("piper"), &dest).map_err(|err| {
                    format!("{e}. Restore Piper from {}: {err}", backup.display())
                })?;
                let _ = fs::remove_dir(&backup);
            }
            return Err(e.to_string());
        }
        if replacing {
            println!("Previous Piper saved in {}", backup.display());
        }
        println!("Piper engine installed in {}", dest.display());
        Ok(())
    })();
    let _ = fs::remove_dir_all(&stage);
    result
}

#[cfg(target_os = "linux")]
fn ensure_rhvoice_engine(user_data: &Path) -> Result<(), String> {
    if find_rhvoice_binary(Some(user_data)).is_some() {
        return Ok(());
    }
    if std::env::consts::ARCH != "x86_64" {
        return Err(format!(
            "No prebuilt RHVoice binary for {}. Install `RHVoice-test` in PATH.",
            std::env::consts::ARCH
        ));
    }
    fs::create_dir_all(user_data).map_err(|error| format!("{}: {error}", user_data.display()))?;
    let tarball = user_data.join(format!("rhvoice-{}.tar.gz", std::process::id()));
    let version = env!("CARGO_PKG_VERSION");
    let versioned = format!(
        "https://github.com/RUdolf1517/Mikra/releases/download/v{version}/rhvoice-fedora-44-x86_64.tar.gz"
    );
    let latest =
        "https://github.com/RUdolf1517/Mikra/releases/latest/download/rhvoice-fedora-44-x86_64.tar.gz";
    println!("Downloading compact RHVoice speech engine (~1 MB)...");
    if download_to(&versioned, &tarball).is_err() {
        download_to(latest, &tarball)?;
    }

    let extract = Command::new("tar")
        .arg("-xzf")
        .arg(&tarball)
        .arg("-C")
        .arg(user_data)
        .status();
    let _ = fs::remove_file(&tarball);
    match extract {
        Ok(status) if status.success() && user_data.join("rhvoice/RHVoice-test").is_file() => {
            let dir = user_data.join("rhvoice");
            println!("RHVoice engine installed in {}", dir.display());
            Ok(())
        }
        Ok(status) => Err(format!("Extracting RHVoice archive failed ({status}).")),
        Err(error) => Err(format!("Could not run tar: {error}")),
    }
}

#[cfg(target_os = "linux")]
fn install_piper_voice(
    voices_dir: &Path,
    voice: &PiperVoice,
    binary: &Path,
    force: bool,
) -> Result<(), String> {
    let onnx = voices_dir.join(format!("{}.onnx", voice.id));
    let json = voices_dir.join(format!("{}.onnx.json", voice.id));
    if !force && model_ready(&onnx) && crate::speech::check_model(binary, &onnx).is_ok() {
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
    fs::create_dir_all(voices_dir).map_err(|e| e.to_string())?;
    let stage = voices_dir.join(format!(".{}-{}", voice.id, std::process::id()));
    fs::create_dir(&stage).map_err(|e| format!("{}: {e}", stage.display()))?;
    let result = (|| -> Result<(), String> {
        let model = stage.join("voice.onnx");
        let config = stage.join("voice.onnx.json");
        download_to(&format!("{base}.onnx.json"), &config)?;
        model_sample_rate(&model)?;
        download_to(&format!("{base}.onnx"), &model)?;
        if !model_ready(&model) {
            return Err("Incomplete Piper download.".into());
        }
        crate::speech::check_model(binary, &model)?;
        let backup = stage.join("previous.json");
        let had_config = json.try_exists().map_err(|e| e.to_string())?;
        if had_config {
            fs::hard_link(&json, &backup).map_err(|e| e.to_string())?;
        }
        fs::rename(config, &json).map_err(|e| e.to_string())?;
        if let Err(e) = fs::rename(model, &onnx) {
            let rollback = if had_config {
                fs::rename(&backup, &json)
            } else {
                fs::remove_file(&json)
            };
            rollback.map_err(|err| format!("{e}. Cannot restore {}: {err}", json.display()))?;
            return Err(e.to_string());
        }
        Ok(())
    })();
    if result.is_ok() || !stage.join("previous.json").exists() {
        let _ = fs::remove_dir_all(&stage);
    }
    result?;
    println!("{} ({}): installed", voice.alias, voice.id);
    Ok(())
}

#[cfg(target_os = "linux")]
fn install_rhvoice_voice(user_data: &Path, voice: &RhvoiceVoice) -> Result<(), String> {
    let data_dir = user_data.join("rhvoice/data");
    let lang_dir = data_dir.join("languages").join(voice.lang_dir);
    if !info_ready(&lang_dir.join("language.info")) {
        let lang_url = format!(
            "https://github.com/RHVoice/{}/archive/HEAD.tar.gz",
            voice.lang_dir
        );
        println!("Downloading RHVoice {} language pack...", voice.lang_dir);
        extract_github_archive(&lang_url, &lang_dir)?;
    }

    let voice_dir = data_dir.join("voices").join(voice.alias);
    if info_ready(&voice_dir.join("voice.info")) {
        println!("{} ({}): already installed", voice.alias, voice.profile);
        return Ok(());
    }
    let voice_url = format!(
        "https://github.com/RHVoice/{}/archive/HEAD.tar.gz",
        voice.repo
    );
    println!(
        "Downloading compact voice {} ({})...",
        voice.alias, voice.profile
    );
    extract_github_archive(&voice_url, &voice_dir)?;
    if !info_ready(&voice_dir.join("voice.info")) {
        return Err(format!(
            "Downloaded {} archive did not contain voice.info.",
            voice.alias
        ));
    }
    println!("{} ({}): installed", voice.alias, voice.profile);
    Ok(())
}

#[cfg(target_os = "linux")]
enum InstallTarget {
    Piper(&'static PiperVoice),
    Rhvoice(&'static RhvoiceVoice),
}

#[cfg(target_os = "linux")]
fn install(names: &[&str]) -> Result<(), String> {
    let user_data = Paths::user_data().ok_or("HOME is unset")?;
    let force = names.first() == Some(&"--force");
    let names = names.strip_prefix(&["--force"]).unwrap_or(names);
    let mut expanded: Vec<&str> = Vec::new();
    if names.is_empty() {
        expanded.extend(["dmitri", "ryan"]);
    } else {
        for &name in names {
            if name.eq_ignore_ascii_case("rhvoice") {
                expanded.extend(["yuriy", "bdl"]);
            } else if name.eq_ignore_ascii_case("piper") {
                expanded.extend(["dmitri", "ryan"]);
            } else {
                expanded.push(name);
            }
        }
    }

    let mut plan = Vec::with_capacity(expanded.len());
    for name in expanded {
        if let Some(voice) = PIPER_VOICES.iter().find(|voice| {
            voice.alias.eq_ignore_ascii_case(name) || voice.id.eq_ignore_ascii_case(name)
        }) {
            plan.push(InstallTarget::Piper(voice));
        } else if let Some(voice) = RHVOICE_VOICES
            .iter()
            .find(|voice| voice.alias.eq_ignore_ascii_case(name))
        {
            if force {
                return Err("--force is supported for Piper voices only.".into());
            }
            plan.push(InstallTarget::Rhvoice(voice));
        } else {
            let known: Vec<&str> = PIPER_VOICES
                .iter()
                .map(|voice| voice.alias)
                .chain(RHVOICE_VOICES.iter().map(|voice| voice.alias))
                .collect();
            return Err(format!(
                "Unknown voice {name:?}. Available voices: {}",
                known.join(", ")
            ));
        }
    }

    if plan
        .iter()
        .any(|target| matches!(target, InstallTarget::Piper(_)))
    {
        ensure_piper_engine(&user_data)?;
    }
    if plan
        .iter()
        .any(|target| matches!(target, InstallTarget::Rhvoice(_)))
    {
        ensure_rhvoice_engine(&user_data)?;
    }

    let voices_dir = user_data.join("voices");
    let mut installed_rhvoice = false;
    for target in plan {
        match target {
            InstallTarget::Piper(voice) => install_piper_voice(
                &voices_dir,
                voice,
                &find_piper_binary(Some(&user_data)).ok_or("Missing Piper engine")?,
                force,
            )?,
            InstallTarget::Rhvoice(voice) => {
                install_rhvoice_voice(&user_data, voice)?;
                installed_rhvoice = true;
            }
        }
    }
    if installed_rhvoice {
        println!(
            "Done. Select compact voices in config.conf (for example voice_ru = yuriy and voice_en = bdl)."
        );
    } else {
        println!("Done. Mikra will use neural voices automatically.");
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
        "he" | "iw" => "Hebrew",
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
        assert_eq!(parse_sample_rate(r#"{"sample_rate":4294967295}"#), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn resolves_rhvoice_profiles_and_installed_packs() {
        use super::resolve_rhvoice;
        use crate::config::Language;
        use std::fs;

        let root = std::env::temp_dir().join(format!("mikra-rhvoice-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let lang_info = root.join("rhvoice/data/languages/Russian/language.info");
        let voice_info = root.join("rhvoice/data/voices/yuriy/voice.info");
        fs::create_dir_all(lang_info.parent().unwrap()).unwrap();
        fs::create_dir_all(voice_info.parent().unwrap()).unwrap();
        fs::write(&lang_info, "name=Russian\nformat=2\n").unwrap();
        fs::write(&voice_info, "name=Yuriy\nlanguage=Russian\n").unwrap();

        let resolved = resolve_rhvoice(Some(&root), Language::Ru, "yuriy")
            .unwrap()
            .unwrap();
        assert_eq!(resolved.0, "Yuriy");
        assert_eq!(resolved.1, Some(root.join("rhvoice/data")));

        let fallback = resolve_rhvoice(Some(&root), Language::Ru, "")
            .unwrap()
            .unwrap();
        assert_eq!(fallback.0, "Yuriy");

        let custom = resolve_rhvoice(Some(&root), Language::Ru, "rhvoice:Yuriy+Bdl")
            .unwrap()
            .unwrap();
        assert_eq!(custom.0, "Yuriy+Bdl");

        assert!(resolve_rhvoice(Some(&root), Language::Ru, "rhvoice:").is_err());
        assert!(resolve_rhvoice(Some(&root), Language::Ru, "pavel").is_err());

        let _ = fs::remove_dir_all(&root);
    }
}
