use crate::{
    config::{Config, Language},
    suggest::{is_cyrillic, is_hebrew},
};
use std::{
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
};

#[cfg(target_os = "linux")]
use crate::{config::Paths, voices};
#[cfg(target_os = "macos")]
use std::ffi::{c_char, c_int, c_void, CString};
#[cfg(target_os = "linux")]
use std::{
    env,
    ffi::OsString,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Stdio},
    time::Duration,
};

#[derive(Clone)]
pub struct Speech {
    language: Language,
    rate: String,
    ru: String,
    en: String,
    he: String,
    has_he_pack: bool,
    extra_voice: String,
    device: String,
    #[cfg(target_os = "linux")]
    robotic: bool,
    #[cfg(target_os = "linux")]
    user_data: Option<PathBuf>,
}

pub struct Job {
    cancel: Arc<AtomicBool>,
    pub result: mpsc::Receiver<Result<(), String>>,
}

impl Job {
    pub fn cancel_and_wait(self) {
        self.cancel.store(true, Ordering::Relaxed);
        let _ = self.result.recv();
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub(crate) fn captured(command: &mut Command, label: &str) -> Result<String, String> {
    let output = command
        .output()
        .map_err(|error| format!("{label}: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{label}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(target_os = "linux")]
fn start(command: &mut Command, label: &str) -> Result<Child, String> {
    command
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|error| format!("{label}: {error}"))
}

#[cfg(target_os = "linux")]
fn stop(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(target_os = "linux")]
fn finish(label: &str, child: &mut Child, cancel: &AtomicBool) -> Result<bool, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Speech cancelled".into());
    }
    match child.try_wait() {
        Ok(None) => Ok(false),
        Ok(Some(status)) if status.success() => Ok(true),
        Ok(Some(status)) => Err(format!("{label} exited with {status}")),
        Err(error) => Err(format!("{label}: {error}")),
    }
}

#[cfg(target_os = "linux")]
fn wait_for(label: &str, child: &mut Child, cancel: &AtomicBool) -> Result<(), String> {
    loop {
        match finish(label, child, cancel) {
            Ok(true) => return Ok(()),
            Ok(false) => thread::sleep(Duration::from_millis(20)),
            Err(error) => {
                stop(child);
                return Err(error);
            }
        }
    }
}

impl Speech {
    pub fn new(config: &Config) -> Self {
        Self {
            language: config.language,
            rate: config.rate.to_string(),
            ru: config.voice_ru.clone(),
            en: config.voice_en.clone(),
            he: config.voice_he.clone(),
            has_he_pack: config.he.is_some(),
            extra_voice: config.voice.clone(),
            device: config.device.clone(),
            #[cfg(target_os = "linux")]
            robotic: config.robotic,
            #[cfg(target_os = "linux")]
            user_data: Paths::user_data(),
        }
    }

    fn detect_language(&self, text: &str) -> Language {
        match self.language {
            Language::Auto => detect_auto_language(text),
            language => language,
        }
    }

    fn requested_voice(&self, language: Language) -> &str {
        match language {
            Language::Ru => &self.ru,
            Language::En => &self.en,
            Language::He if !self.he.is_empty() => &self.he,
            Language::He if self.language == Language::He => &self.extra_voice,
            Language::He => "",
            _ => &self.extra_voice,
        }
    }

    pub fn check(&self) -> Result<(), String> {
        let device = self.target()?;
        let languages: &[Language] = match &self.language {
            Language::Auto if !self.he.is_empty() || self.has_he_pack => {
                &[Language::Ru, Language::En, Language::He]
            }
            Language::Auto => &[Language::Ru, Language::En],
            language => std::slice::from_ref(language),
        };
        for &language in languages {
            let voice = self.check_voice(language)?;
            println!(
                "{} voice: {voice}",
                match language {
                    Language::Ru => "Russian",
                    Language::En => "English",
                    Language::He => "Hebrew",
                    language => language.code(),
                }
            );
        }
        println!("Audio target: {} ({device})", self.device);
        #[cfg(target_os = "linux")]
        if self.device == "mikra_sink" {
            if let Ok(default_sink) = captured(
                Command::new("pactl").arg("get-default-sink"),
                "System audio output",
            ) {
                if default_sink.trim() == "mikra_sink" {
                    println!(
                        "Warning: system output is mikra_sink; select speakers or headphones so desktop audio does not enter Mikra Microphone."
                    );
                }
            }
        }
        Ok(())
    }

    pub fn submit(&self, text: String, previous: Option<Job>) -> Result<Job, String> {
        let speech = self.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (sender, result) = mpsc::channel();
        thread::Builder::new()
            .name("mikra-speech".into())
            .spawn(move || {
                if let Some(previous) = previous {
                    // Reap the previous process(es) before starting another utterance.
                    previous.cancel_and_wait();
                }
                let response = if worker_cancel.load(Ordering::Relaxed) {
                    Err("Speech cancelled".into())
                } else {
                    speech.play(&text, &worker_cancel)
                };
                let _ = sender.send(response);
            })
            .map_err(|error| format!("Could not start speech: {error}"))?;
        Ok(Job { cancel, result })
    }
}

fn detect_auto_language(text: &str) -> Language {
    let mut ru = 0;
    let mut en = 0;
    let mut he = 0;
    for character in text.chars().filter(|character| character.is_alphabetic()) {
        if is_hebrew(character) {
            he += 1;
        } else if is_cyrillic(character) {
            ru += 1;
        } else {
            en += 1;
        }
    }
    if he > ru && he > en {
        Language::He
    } else if ru > en {
        Language::Ru
    } else {
        Language::En
    }
}

#[cfg(target_os = "macos")]
fn select_macos_voice<'list>(
    voices: &'list str,
    requested: &str,
    language: Language,
) -> Option<&'list str> {
    let available = voices.lines().filter_map(|line| {
        let (fields, _) = line.split_once('#')?;
        let (name, locale) = fields.trim().rsplit_once(char::is_whitespace)?;
        Some((name.trim_end(), locale))
    });
    if !requested.is_empty() {
        return available
            .filter_map(|(name, _)| (name == requested).then_some(name))
            .next();
    }

    let preferred: &[&str] = match language.code() {
        "ru" => &["Yuri"],
        "en" => &["Daniel", "Alex", "Tom", "Oliver", "Lee", "Fred"],
        "he" => &["Carmit"],
        "de" => &["Markus", "Yannick"],
        "es" => &["Jorge", "Diego", "Juan"],
        "fr" => &["Thomas", "Nicolas"],
        _ => &[],
    };
    if let Some(found) = preferred.iter().find_map(|wanted| {
        available.clone().find_map(|(name, locale)| {
            let base = name.split_once(" (").map_or(name, |(base, _)| base);
            (locale.split(['_', '-']).next() == Some(language.code()) && base == *wanted)
                .then_some(name)
        })
    }) {
        return Some(found);
    }
    if language == Language::He {
        let mut rest = available;
        return rest.find_map(|(name, locale)| {
            (locale.split(['_', '-']).next() == Some("he")).then_some(name)
        });
    }
    None
}

#[cfg(target_os = "macos")]
extern "C" {
    fn mikra_speech_output(name: *const c_char) -> u32;
    fn mikra_speak_words(
        device: u32,
        voice: *const c_char,
        rate: f32,
        words: *const *const c_char,
        count: usize,
        cancelled: extern "C" fn(*const c_void) -> bool,
        context: *const c_void,
    ) -> c_int;
}

#[cfg(target_os = "macos")]
impl Speech {
    fn output_id(&self) -> Result<u32, String> {
        let name = CString::new(self.device.as_str()).expect("validated device");
        let device = unsafe { mikra_speech_output(name.as_ptr()) };
        if device == 0 {
            Err(format!("Audio device {:?} is missing or ambiguous. Select the exact name of BlackHole 2ch.", self.device))
        } else {
            Ok(device)
        }
    }

    fn target(&self) -> Result<String, String> {
        self.output_id().map(|device| device.to_string())
    }

    fn check_voice(&self, language: Language) -> Result<String, String> {
        self.voice(language)
    }

    fn voice(&self, language: Language) -> Result<String, String> {
        let requested = self.requested_voice(language);
        let voices = captured(
            Command::new("/usr/bin/say").args(["-v", "?"]),
            "macOS voices",
        )?;
        select_macos_voice(&voices, requested, language)
            .map(str::to_owned)
            .ok_or_else(|| {
                if !requested.is_empty() {
                    format!("macOS voice {requested:?} is not installed.")
                } else if language == Language::Ru {
                    "Install the Russian voice Yuri in System Settings → Accessibility → Read & Speak.".into()
                } else if language == Language::En {
                    "Install a male English voice such as Daniel in System Settings → Accessibility → Read & Speak.".into()
                } else if language == Language::He {
                    "Install the Hebrew voice Carmit with `mikra voices install Carmit` or in System Settings → Accessibility → Read & Speak.".into()
                } else {
                    format!("Install a {} system voice in Accessibility → Read & Speak. Set voice in config.conf to select it.", language.code())
                }
            })
    }

    fn play(&self, text: &str, cancel: &AtomicBool) -> Result<(), String> {
        extern "C" fn cancelled(context: *const c_void) -> bool {
            unsafe { &*context.cast::<AtomicBool>() }.load(Ordering::Relaxed)
        }

        let device = self.output_id()?;
        let voice = self.voice(self.detect_language(text))?;
        let voice = CString::new(voice).map_err(|error| error.to_string())?;
        let words = text
            .split_whitespace()
            .map(|word| {
                // Apple's engine otherwise interprets [[...]] as embedded commands.
                CString::new(word.replace("[[", "[ [")).map_err(|error| error.to_string())
            })
            .collect::<Result<Vec<_>, _>>()?;
        let pointers: Vec<_> = words.iter().map(|word| word.as_ptr()).collect();
        let status = unsafe {
            mikra_speak_words(
                device,
                voice.as_ptr(),
                self.rate.parse().expect("validated rate"),
                pointers.as_ptr(),
                pointers.len(),
                cancelled,
                std::ptr::from_ref(cancel).cast(),
            )
        };
        match status {
            0 => Ok(()),
            1 => Err("Speech cancelled".into()),
            2 => Err(format!(
                "Could not initialize voice {:?}.",
                voice.to_string_lossy()
            )),
            3 => Err("The selected audio output is unavailable.".into()),
            _ => Err("The speech engine could not read a word.".into()),
        }
    }
}

#[cfg(target_os = "linux")]
enum LinuxEngine {
    Piper {
        binary: PathBuf,
        model: PathBuf,
    },
    Rhvoice {
        binary: PathBuf,
        profile: String,
        data_dir: Option<PathBuf>,
    },
    Espeak {
        voice: String,
    },
}

#[cfg(target_os = "linux")]
fn piper_command(binary: &Path) -> Command {
    let mut command = Command::new(binary);
    if let Some(dir) = binary.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        if dir.join("espeak-ng-data").is_dir() || dir.join("libonnxruntime.so").exists() {
            let mut ld_path = OsString::from(dir.as_os_str());
            if let Some(existing) = env::var_os("LD_LIBRARY_PATH") {
                ld_path.push(":");
                ld_path.push(existing);
            }
            command.env("LD_LIBRARY_PATH", ld_path);
        } else if Path::new("/usr/share/espeak-ng-data").is_dir() {
            command.args(["--espeak-data", "/usr/share/espeak-ng-data"]);
        }
    } else if Path::new("/usr/share/espeak-ng-data").is_dir() {
        command.args(["--espeak-data", "/usr/share/espeak-ng-data"]);
    }
    command
}

#[cfg(target_os = "linux")]
fn rhvoice_command(binary: &Path, data_dir: Option<&Path>) -> Command {
    let mut command = Command::new(binary);
    if let Some(dir) = data_dir {
        command.env("RHVOICE_DATA_PATH", dir);
    }
    command
}

#[cfg(target_os = "linux")]
impl Speech {
    fn target(&self) -> Result<String, String> {
        let sinks = captured(
            Command::new("pactl").args(["list", "short", "sinks"]),
            "PipeWire sinks",
        )?;
        if !sinks
            .lines()
            .any(|line| line.split_whitespace().nth(1) == Some(&self.device))
        {
            return Err(format!(
                "PipeWire sink {:?} is unavailable. Enable the Mikra microphone configuration.",
                self.device
            ));
        }
        captured(Command::new("pw-play").arg("--version"), "pw-play")?;
        if self.device == "mikra_sink" {
            let sources = captured(
                Command::new("pactl").args(["list", "short", "sources"]),
                "PipeWire sources",
            )?;
            if !sources
                .lines()
                .any(|line| line.split_whitespace().nth(1) == Some("mikra_microphone"))
            {
                return Err(
                    "PipeWire did not create Mikra Microphone. Check the PipeWire configuration."
                        .into(),
                );
            }
            if Command::new("pw-link")
                .arg("--version")
                .output()
                .is_ok_and(|output| output.status.success())
            {
                let mut linked = false;
                for attempt in 0..5 {
                    let links = captured(Command::new("pw-link").arg("-l"), "PipeWire links")?;
                    if mikra_loopback_linked(&links) {
                        linked = true;
                        break;
                    }
                    if attempt < 4 {
                        thread::sleep(Duration::from_millis(50));
                    }
                }
                if !linked {
                    return Err(
                        "Mikra Microphone is not linked to mikra_sink. Update 90-mikra.conf and restart PipeWire."
                            .into(),
                    );
                }
            }
        }
        Ok(self.device.clone())
    }

    fn engine(&self, language: Language) -> Result<LinuxEngine, String> {
        let requested = self.requested_voice(language);
        let code = match language {
            Language::Ru => "ru",
            Language::En => "en-us",
            language => language.code(),
        };
        if let Some(model) =
            voices::resolve_piper_model(self.user_data.as_deref(), language, requested)?
        {
            if let Some(binary) = voices::find_piper_binary(self.user_data.as_deref()) {
                return Ok(LinuxEngine::Piper { binary, model });
            }
            if !requested.is_empty() {
                return Err(
                    "Piper neural engine is not installed. Run: mikra voices install".into(),
                );
            }
        }
        if let Some((profile, data_dir)) =
            voices::resolve_rhvoice(self.user_data.as_deref(), language, requested)?
        {
            if let Some(binary) = voices::find_rhvoice_binary(self.user_data.as_deref()) {
                return Ok(LinuxEngine::Rhvoice {
                    binary,
                    profile,
                    data_dir,
                });
            }
            if !requested.is_empty() {
                return Err(
                    "RHVoice engine is not installed. Run: mikra voices install yuriy bdl".into(),
                );
            }
        }
        let voice = if requested.is_empty() {
            code.to_owned()
        } else {
            requested.to_owned()
        };
        Ok(LinuxEngine::Espeak { voice })
    }

    fn check_voice(&self, language: Language) -> Result<String, String> {
        match self.engine(language)? {
            LinuxEngine::Piper { binary, model } => {
                let mut check = piper_command(&binary);
                check.arg("--version");
                captured(&mut check, "Piper")?;
                let name = model
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or("piper");
                let mode = if self.robotic {
                    "Piper neural, robotic"
                } else {
                    "Piper neural"
                };
                Ok(format!("{name} ({mode})"))
            }
            LinuxEngine::Rhvoice {
                binary,
                profile,
                data_dir,
            } => {
                let mut child = rhvoice_command(&binary, data_dir.as_deref())
                    .args(["-p", &profile, "-o", "-"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .map_err(|error| format!("RHVoice: {error}"))?;
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = writeln!(stdin, "Mikra");
                }
                let output = child
                    .wait_with_output()
                    .map_err(|error| format!("RHVoice: {error}"))?;
                if !output.status.success() || !output.stdout.starts_with(b"RIFF") {
                    let detail = String::from_utf8_lossy(&output.stderr);
                    let detail = detail.trim();
                    return Err(if detail.is_empty() {
                        format!("RHVoice could not initialize profile {profile:?}.")
                    } else {
                        format!("RHVoice ({profile}): {detail}")
                    });
                }
                Ok(format!("{profile} (RHVoice compact)"))
            }
            LinuxEngine::Espeak { voice } => {
                captured(
                    Command::new("espeak-ng").args(["-v", &voice, "-q", "Mikra"]),
                    "eSpeak NG voice",
                )?;
                let mode = if self.robotic {
                    "eSpeak NG, robotic"
                } else if voices::has_downloadable_pack(language) {
                    "eSpeak NG — run `mikra voices install` for natural or compact voices"
                } else {
                    "eSpeak NG"
                };
                Ok(format!("{voice} ({mode})"))
            }
        }
    }

    fn play(&self, text: &str, cancel: &AtomicBool) -> Result<(), String> {
        let device = self.target()?;
        let engine = self.engine(self.detect_language(text))?;
        if cancel.load(Ordering::Relaxed) {
            return Err("Speech cancelled".into());
        }
        match engine {
            LinuxEngine::Piper { binary, model } => {
                self.play_piper(&binary, &model, &device, text, cancel)
            }
            LinuxEngine::Rhvoice {
                binary,
                profile,
                data_dir,
            } => self.play_rhvoice(
                &binary,
                &profile,
                data_dir.as_deref(),
                &device,
                text,
                cancel,
            ),
            LinuxEngine::Espeak { voice } => self.play_espeak(&voice, &device, text, cancel),
        }
    }

    fn play_piper(
        &self,
        binary: &Path,
        model: &Path,
        device: &str,
        text: &str,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let sample_rate = voices::model_sample_rate(model);
        let wpm: f32 = self.rate.parse().unwrap_or(175.0);
        let length_scale = format!("{:.2}", (175.0 / wpm).clamp(0.4, 2.2));
        let mut command = piper_command(binary);
        command
            .args(["-q", "-m"])
            .arg(model)
            .args(["--length-scale", &length_scale]);
        if self.robotic {
            command.args([
                "--noise-scale",
                "0",
                "--noise-w",
                "0",
                "--sentence-silence",
                "0.12",
            ]);
        }
        command
            .arg("--output-raw")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let mut synth = start(&mut command, "Piper")?;
        let mut input = synth.stdin.take().unwrap();
        let mut audio = synth.stdout.take().unwrap();
        let line = text.split_whitespace().collect::<Vec<_>>().join(" ");

        thread::scope(|scope| {
            let feed = match thread::Builder::new()
                .spawn_scoped(scope, move || -> std::io::Result<()> {
                    writeln!(input, "{line}")
                }) {
                Ok(feed) => feed,
                Err(error) => {
                    stop(&mut synth);
                    return Err(format!("Could not feed speech: {error}"));
                }
            };
            let result = (|| {
                stream_to_pw_play(&mut audio, sample_rate, device, cancel)?;
                wait_for("Piper", &mut synth, cancel)
            })();
            if result.is_err() {
                stop(&mut synth);
            }
            let feed = feed
                .join()
                .map_err(|_| "The speech input worker failed.".to_owned())?;
            result.and_then(|()| feed.map_err(|error| format!("Could not feed speech: {error}")))
        })
    }

    fn play_rhvoice(
        &self,
        binary: &Path,
        profile: &str,
        data_dir: Option<&Path>,
        device: &str,
        text: &str,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let wpm: f32 = self.rate.parse().unwrap_or(175.0);
        let rate_percent = ((wpm / 175.0) * 100.0).round().clamp(50.0, 200.0) as u32;
        let mut command = rhvoice_command(binary, data_dir);
        command.args(["-p", profile, "-r", &rate_percent.to_string(), "-o", "-"]);
        play_wav_stream(&mut command, "RHVoice", device, text, cancel)
    }

    fn play_espeak(
        &self,
        voice: &str,
        device: &str,
        text: &str,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let mut command = Command::new("espeak-ng");
        command.args(["-v", voice, "-s", &self.rate]);
        if self.robotic {
            command.args(["-p", "38", "-g", "3"]);
        }
        command.args(["--stdin", "--stdout"]);
        play_wav_stream(&mut command, "eSpeak NG", device, text, cancel)
    }
}

#[cfg(target_os = "linux")]
fn write_silence(output: &mut impl Write, sample_rate: u32, millis: u32) -> std::io::Result<()> {
    let mut remaining = (sample_rate as usize * millis as usize / 1000) * 2;
    let zeros = [0u8; 4096];
    while remaining > 0 {
        let chunk = remaining.min(zeros.len());
        output.write_all(&zeros[..chunk])?;
        remaining -= chunk;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn stream_to_pw_play(
    audio: &mut impl std::io::Read,
    sample_rate: u32,
    device: &str,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let rate = sample_rate.to_string();
    let mut player = start(
        Command::new("pw-play")
            .args([
                "--raw",
                "--rate",
                &rate,
                "--channels",
                "1",
                "--format",
                "s16",
                "--latency",
                "25ms",
                "--target",
                device,
                "--properties",
                "{ node.dont-fallback = true node.dont-reconnect = true node.dont-move = true }",
                "-",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null()),
        "pw-play",
    )?;
    let forward = (|| -> Result<(), String> {
        let mut sink = player.stdin.take().unwrap();
        write_silence(&mut sink, sample_rate, 60).map_err(|error| format!("pw-play: {error}"))?;
        let mut buffer = [0u8; 4096];
        let mut total_bytes = 0usize;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err("Speech cancelled".into());
            }
            match audio.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => {
                    sink.write_all(&buffer[..count])
                        .map_err(|error| format!("pw-play: {error}"))?;
                    total_bytes = total_bytes.wrapping_add(count);
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(format!("Could not read speech audio: {error}")),
            }
        }
        if total_bytes & 1 != 0 {
            sink.write_all(&[0])
                .map_err(|error| format!("pw-play: {error}"))?;
        }
        write_silence(&mut sink, sample_rate, 120).map_err(|error| format!("pw-play: {error}"))?;
        sink.flush().map_err(|error| format!("pw-play: {error}"))
    })();
    if let Err(error) = forward {
        stop(&mut player);
        return Err(error);
    }
    wait_for("pw-play", &mut player, cancel)
}

#[cfg(target_os = "linux")]
fn play_wav_stream(
    command: &mut Command,
    label: &str,
    device: &str,
    text: &str,
    cancel: &AtomicBool,
) -> Result<(), String> {
    command.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut synth = start(command, label)?;
    let mut input = synth.stdin.take().unwrap();
    let mut audio = synth.stdout.take().unwrap();

    thread::scope(|scope| {
        let feed = match thread::Builder::new()
            .spawn_scoped(scope, move || -> std::io::Result<()> {
                writeln!(input, "{text}")
            }) {
            Ok(feed) => feed,
            Err(error) => {
                stop(&mut synth);
                return Err(format!("Could not feed speech: {error}"));
            }
        };
        let result = (|| {
            if let Some(sample_rate) = wav_rate(&mut audio, label)? {
                stream_to_pw_play(&mut audio, sample_rate, device, cancel)?;
            }
            wait_for(label, &mut synth, cancel)
        })();
        if result.is_err() {
            stop(&mut synth);
        }
        let feed = feed
            .join()
            .map_err(|_| "The speech input worker failed.".to_owned())?;
        result.and_then(|()| feed.map_err(|error| format!("Could not feed speech: {error}")))
    })
}

#[cfg(any(target_os = "linux", test))]
fn mikra_loopback_linked(links: &str) -> bool {
    let mut in_mikra_sink = false;
    for line in links.lines() {
        if !line.starts_with(char::is_whitespace) {
            in_mikra_sink = line.trim_end().starts_with("mikra_sink:");
        } else if in_mikra_sink {
            let trimmed = line.trim_start();
            if let Some(peer) = trimmed.strip_prefix("|-> ") {
                if peer.trim().starts_with("mikra_capture:") {
                    return true;
                }
            }
        }
    }
    false
}

#[cfg(any(target_os = "linux", test))]
fn wav_rate(audio: &mut impl std::io::Read, label: &str) -> Result<Option<u32>, String> {
    // Both eSpeak NG and RHVoice write a fixed 44-byte mono s16le PCM header before samples.
    let mut header = [0; 44];
    let mut read = 0;
    while read < header.len() {
        match audio.read(&mut header[read..]) {
            Ok(0) if read == 0 => return Ok(None),
            Ok(0) => return Err(format!("{label} returned truncated WAV audio.")),
            Ok(count) => read += count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(format!("Could not read {label} audio: {error}")),
        }
    }
    if &header[..4] != b"RIFF"
        || &header[8..16] != b"WAVEfmt "
        || &header[16..24] != b"\x10\0\0\0\x01\0\x01\0"
        || &header[32..40] != b"\x02\0\x10\0data"
    {
        return Err(format!("{label} returned an unsupported WAV format."));
    }
    Ok(Some(u32::from_le_bytes(header[24..28].try_into().unwrap())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Paths;
    #[cfg(target_os = "macos")]
    use std::time::Duration;

    #[test]
    fn parses_streamed_wav_headers_and_handles_empty_output() {
        let mut empty = std::io::Cursor::new(Vec::<u8>::new());
        assert_eq!(wav_rate(&mut empty, "RHVoice").unwrap(), None);

        let mut header = Vec::with_capacity(44);
        header.extend_from_slice(b"RIFF\x24\xf0\xff\x7fWAVEfmt ");
        header.extend_from_slice(b"\x10\0\0\0\x01\0\x01\0");
        header.extend_from_slice(&24000u32.to_le_bytes());
        header.extend_from_slice(&48000u32.to_le_bytes());
        header.extend_from_slice(b"\x02\0\x10\0data\0\xf0\xff\x7f");
        let mut cursor = std::io::Cursor::new(header);
        assert_eq!(wav_rate(&mut cursor, "RHVoice").unwrap(), Some(24000));
    }

    #[test]
    fn detects_mikra_loopback_link_only_from_mikra_sink() {
        let valid = concat!(
            "alsa_output.pci:monitor_FL\n  |-> other:input_FL\n",
            "mikra_sink:monitor_MONO\n  |-> mikra_capture:input_MONO\n",
        );
        assert!(mikra_loopback_linked(valid));

        let hijacked = concat!(
            "alsa_output.pci:monitor_FL\n  |-> mikra_capture:input_MONO\n",
            "mikra_sink:monitor_MONO\n",
        );
        assert!(!mikra_loopback_linked(hijacked));
        assert!(!mikra_loopback_linked(""));
    }

    #[test]
    fn detects_russian_english_and_hebrew_scripts_in_auto_mode() {
        assert_eq!(detect_auto_language("Добрый день!"), Language::Ru);
        assert_eq!(detect_auto_language("Hello there!"), Language::En);
        assert_eq!(detect_auto_language("שלום, מה נשמע?"), Language::He);
        assert_eq!(detect_auto_language("שלום OK"), Language::He);
        assert_eq!(detect_auto_language("12345"), Language::En);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn defaults_to_male_voices_only() {
        let voices = "Milena ru_RU # Sample\nSamantha en_US # Sample\nDaniel en_GB # Sample";
        assert_eq!(select_macos_voice(voices, "", Language::Ru), None);
        assert_eq!(select_macos_voice(voices, "", Language::En), Some("Daniel"));
        assert_eq!(select_macos_voice(voices, "", Language::He), None);
        assert_eq!(
            select_macos_voice(voices, "Milena", Language::Ru),
            Some("Milena")
        );
        let russian = "Yuri (Enhanced) ru_RU # Sample";
        assert_eq!(
            select_macos_voice(russian, "", Language::Ru),
            Some("Yuri (Enhanced)")
        );
        let hebrew = "Carmit he_IL # שלום";
        assert_eq!(select_macos_voice(hebrew, "", Language::He), Some("Carmit"));
    }

    #[test]
    #[ignore = "requires the platform virtual microphone"]
    fn virtual_microphone() {
        let config = Config::load(&Paths::resolve().unwrap()).unwrap();
        let speech = Speech::new(&config);
        speech.check().unwrap();
        #[cfg(target_os = "linux")]
        let samples: &[&str] = &[
            "Добрый день, это тест.",
            "Hello, this is a test.",
            "שלום, זו בדיקה.",
        ];
        #[cfg(not(target_os = "linux"))]
        let samples: &[&str] = &["Добрый день, это тест.", "Hello, this is a test."];
        for &text in samples {
            let job = speech.submit(text.into(), None).unwrap();
            job.result
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
                .unwrap();
        }
    }

    #[test]
    #[ignore = "requires the platform virtual microphone"]
    fn replaces_speech_and_reports_missing_device() {
        let config = Config::load(&Paths::resolve().unwrap()).unwrap();
        let mut speech = Speech::new(&config);
        let long = speech
            .submit(
                "This utterance is intentionally very long. ".repeat(30),
                None,
            )
            .unwrap();
        thread::sleep(Duration::from_secs(2));
        let short = speech.submit("Mikra test.".into(), Some(long)).unwrap();
        short
            .result
            .recv_timeout(Duration::from_secs(12))
            .unwrap()
            .unwrap();

        speech.device = "Mikra test: unavailable device".into();
        let failed = speech.submit("This must not play.".into(), None).unwrap();
        assert!(failed
            .result
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .is_err());
    }
}
