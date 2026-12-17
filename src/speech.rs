mod segments;
use segments::segments;
#[cfg(target_os = "linux")]
mod output;
#[cfg(target_os = "linux")]
mod runtime;
use crate::{
    cache::Cache,
    config::{Config, Language, Paths},
    suggest::{is_cyrillic, is_hebrew},
};
use std::{
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, OnceLock,
    },
    thread,
};

#[cfg(target_os = "linux")]
use crate::{cache::MAX_ENTRY_BYTES, voices};
#[cfg(target_os = "macos")]
use std::ffi::CString;
#[cfg(target_os = "linux")]
use std::{env, ffi::OsString, io::Read, path::Path, process::Command, time::Duration};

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
    cache: Cache,
    #[cfg(target_os = "linux")]
    robotic: bool,
    #[cfg(target_os = "linux")]
    user_data: Option<PathBuf>,
    #[cfg(target_os = "linux")]
    runtime: Arc<runtime::Runtime>,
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

const TYPING_CUE_RATE: u32 = 22_050;

fn append_cue_note(
    samples_out: &mut Vec<i16>,
    freq_hz: f32,
    harmonic: f32,
    samples: usize,
    decay: f32,
) {
    let fade = 88usize.min(samples / 4).max(1);
    for idx in 0..samples {
        let t = idx as f32 / TYPING_CUE_RATE as f32;
        let attack = if idx < fade {
            0.5 * (1.0 - (std::f32::consts::PI * idx as f32 / fade as f32).cos())
        } else {
            1.0
        };
        let tail_pos = samples - 1 - idx;
        let release = if tail_pos < fade {
            0.5 * (1.0 - (std::f32::consts::PI * tail_pos as f32 / fade as f32).cos())
        } else {
            1.0
        };
        let env = attack * release * (-t * decay).exp();
        let phase = std::f32::consts::TAU * freq_hz * t;
        let wave = phase.sin() + harmonic * (2.0 * phase).sin();
        let sample = (wave * env * 18000.0).round().clamp(-32767.0, 32767.0) as i16;
        samples_out.push(sample);
    }
}

fn typing_cue_samples() -> &'static [i16] {
    static SAMPLES: OnceLock<Vec<i16>> = OnceLock::new();
    SAMPLES.get_or_init(|| {
        let mut out = Vec::with_capacity(1100);
        append_cue_note(&mut out, 660.0, 0.20, 750, 45.0);
        out.resize(1100, 0);
        out
    })
}

#[cfg(any(target_os = "linux", test))]
fn typing_cue_pcm() -> &'static [u8] {
    static CUE: OnceLock<Vec<u8>> = OnceLock::new();
    CUE.get_or_init(|| {
        let samples = typing_cue_samples();
        let mut pcm = Vec::with_capacity(samples.len() * 2);
        for &sample in samples {
            pcm.extend_from_slice(&sample.to_le_bytes());
        }
        pcm
    })
}

#[cfg(target_os = "linux")]
pub(crate) fn captured(command: &mut Command, label: &str) -> Result<String, String> {
    let output = run(
        command,
        label,
        &[],
        Duration::from_secs(5),
        &AtomicBool::new(false),
    )?;
    Ok(String::from_utf8_lossy(&output).into_owned())
}

#[cfg(target_os = "linux")]
mod process;
#[cfg(target_os = "linux")]
use process::run;

impl Speech {
    pub fn new(config: &Config, paths: &Paths) -> Self {
        Self {
            language: config.language,
            rate: config.rate.to_string(),
            ru: config.voice_ru.clone(),
            en: config.voice_en.clone(),
            he: config.voice_he.clone(),
            has_he_pack: config.he.is_some(),
            extra_voice: config.voice.clone(),
            device: config.device.clone(),
            cache: Cache::new(paths.cache.clone(), config.cache_mb),
            #[cfg(target_os = "linux")]
            robotic: config.robotic,
            #[cfg(target_os = "linux")]
            user_data: Paths::user_data(),
            #[cfg(target_os = "linux")]
            runtime: Arc::new(runtime::Runtime::new(config.cache_mb)),
        }
    }

    fn warm_phrase(&self, text: &str, cancel: &AtomicBool) -> Result<bool, String> {
        let mut wrote = false;
        for (language, part) in segments(text, self.language) {
            if cancel.load(Ordering::Relaxed) {
                return Err("Speech cancelled".into());
            }
            wrote |= self.warm_one(language, part, cancel)?;
        }
        Ok(wrote)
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

    pub fn test_output(&self) -> Result<(), String> {
        let languages = match &self.language {
            Language::Auto => &[Language::Ru, Language::En][..],
            language => std::slice::from_ref(language),
        };
        let mut errors = Vec::new();
        for &language in languages {
            println!("Sending {} speech to {}…", language.code(), self.device);
            let text = sample_text(language);
            let cancel = AtomicBool::new(false);
            #[cfg(target_os = "linux")]
            let result = if self.device == "mikra_sink" {
                output::verify(|reference| {
                    self.play_inner(text, Some(language), &cancel, Some(reference))
                })
            } else {
                self.play(text, Some(language), &cancel)
            };
            #[cfg(target_os = "macos")]
            let result = self.play(text, Some(language), &cancel);
            if let Err(error) = result {
                errors.push(format!("{}: {error}", language.code()));
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join(" / "))
        }
    }

    pub fn check(&self) -> Result<(), String> {
        let device = self.target()?;
        #[cfg(target_os = "linux")]
        captured(Command::new("pw-play").arg("--version"), "pw-play")?;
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
            for (kind, name) in [("sink", "mikra_sink"), ("source", "mikra_microphone")] {
                let mute = captured(
                    Command::new("pactl")
                        .env("LC_ALL", "C")
                        .args([&format!("get-{kind}-mute"), name]),
                    "PipeWire mute status",
                )?;
                if mute.trim().ends_with("yes") {
                    return Err(format!(
                        "{name} is muted. To enable it, run pactl set-{kind}-mute {name} 0"
                    ));
                }
            }
            // An idle loopback may only connect once a client starts streaming.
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

    #[cfg(test)]
    pub fn submit(&self, text: String, previous: Option<Job>) -> Result<Job, String> {
        self.submit_with_language(text, None, previous, None)
    }

    pub fn submit_with_language(
        &self,
        text: String,
        forced: Option<Language>,
        previous: Option<Job>,
        cue: Option<Job>,
    ) -> Result<Job, String> {
        let speech = self.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (sender, result) = mpsc::channel();
        thread::Builder::new()
            .name("mikra-speech".into())
            .spawn(move || {
                // Never wait for PipeWire or Core Audio on the UI thread.
                if let Some(cue) = cue {
                    cue.cancel_and_wait();
                }
                if let Some(previous) = previous {
                    // Reap the previous process(es) before starting another utterance.
                    previous.cancel_and_wait();
                }
                let response = if worker_cancel.load(Ordering::Relaxed) {
                    Err("Speech cancelled".into())
                } else {
                    speech.play(&text, forced, &worker_cancel)
                };
                let _ = sender.send(response);
            })
            .map_err(|error| format!("Could not start speech: {error}"))?;
        Ok(Job { cancel, result })
    }

    pub fn submit_typing_cue(&self, count: usize) -> Result<Job, String> {
        let speech = self.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (sender, result) = mpsc::channel();
        thread::Builder::new()
            .name("mikra-typing".into())
            .spawn(move || {
                let response = if worker_cancel.load(Ordering::Relaxed) {
                    Err("Speech cancelled".into())
                } else {
                    speech.play_typing_cue(count, &worker_cancel)
                };
                let _ = sender.send(response);
            })
            .map_err(|error| format!("Could not start typing cue: {error}"))?;
        Ok(Job { cancel, result })
    }

    pub fn play_typing_cue_blocking(&self) -> Result<(), String> {
        let cancel = AtomicBool::new(false);
        self.play_typing_cue(1, &cancel)
    }
}

pub fn typing_command(paths: &Paths, default_config: &str, args: &[String]) -> Result<(), String> {
    let usage = "Usage: mikra typing [status | enable [1..30] | disable | test]";
    match args.first().map(String::as_str) {
        None | Some("status") if args.len() <= 1 => {
            let config = Config::load(paths)?;
            println!(
                "Typing indicator: {}",
                if config.typing_sound {
                    "enabled (typing_sound = true)"
                } else {
                    "disabled (typing_sound = false)"
                }
            );
            println!("Plays a click on each insertion.");
            println!("Audio target:     {}", config.device);
            println!("Local monitor:    press F3 inside Mikra to hear virtual-mic cues locally");
            if !config.typing_sound {
                println!("Enable with:      mikra typing enable");
            }
            Ok(())
        }
        Some("enable") if args.len() <= 2 => {
            if let Some(raw_secs) = args.get(1) {
                if !raw_secs.parse::<u32>().is_ok_and(|n| (1..=30).contains(&n)) {
                    return Err(usage.into());
                }
                println!("The legacy interval is ignored.");
            }
            crate::config::update_options(
                &paths.config,
                default_config,
                &[("typing_sound", "true")],
            )?;
            let config = Config::load(paths)?;
            println!("Enabled typing indicator in {}.", paths.config.display());
            println!(
                "Audio target: {} (press F3 inside Mikra to hear it in your speakers/headphones).",
                config.device
            );
            Ok(())
        }
        Some("disable") if args.len() == 1 => {
            crate::config::update_options(
                &paths.config,
                default_config,
                &[("typing_sound", "false")],
            )?;
            println!("Disabled typing indicator in {}.", paths.config.display());
            Ok(())
        }
        Some("test") if args.len() == 1 => {
            let config = Config::load(paths)?;
            let speech = Speech::new(&config, paths);
            speech.play_typing_cue_blocking()?;
            println!(
                "Played typing indicator cue on {} (enable F3 monitor inside Mikra or listen on {} to hear it).",
                config.device, config.device
            );
            Ok(())
        }
        _ => Err(usage.into()),
    }
}

impl Speech {
    pub fn warm_blocking(&self, texts: &[String]) -> Result<usize, String> {
        let cancel = AtomicBool::new(false);
        let mut warmed = 0usize;
        for text in texts {
            if self.warm_phrase(text, &cancel)? {
                warmed += 1;
            }
        }
        Ok(warmed)
    }

    pub fn spawn_warmup(&self, texts: Vec<String>) -> Option<Arc<AtomicBool>> {
        if !self.cache.enabled() || texts.is_empty() {
            return None;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let speech = self.clone();
        thread::Builder::new()
            .name("mikra-warmup".into())
            .spawn(move || {
                for text in texts {
                    if worker_cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let _ = speech.warm_phrase(&text, &worker_cancel);
                }
            })
            .ok()?;
        Some(cancel)
    }
}

#[cfg(target_os = "macos")]
fn mac_text(text: &str) -> Result<CString, String> {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    CString::new(line.replace("[[", "[ [")).map_err(|e| e.to_string())
}

#[cfg(target_os = "macos")]
fn select_macos_voice<'list>(
    voices: &'list [(String, String, String)],
    requested: &str,
    language: Language,
) -> Option<&'list str> {
    let base = |name: &str, wanted: &str| {
        name.split_once(" (")
            .map_or(name, |(value, _)| value)
            .eq_ignore_ascii_case(wanted)
    };
    if !requested.is_empty() {
        return voices
            .iter()
            .find(|(name, _, id)| name.eq_ignore_ascii_case(requested) || id == requested)
            .or_else(|| voices.iter().find(|(name, _, _)| base(name, requested)))
            .map(|(_, _, id)| id.as_str());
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
    voices
        .iter()
        .filter(|(_, locale, _)| locale.split(['_', '-']).next() == Some(language.code()))
        .min_by_key(|(name, _, _)| {
            preferred
                .iter()
                .position(|wanted| base(name, wanted))
                .unwrap_or(usize::MAX)
        })
        .map(|(_, _, id)| id.as_str())
}

#[cfg(target_os = "macos")]
use crate::macos::audio::{
    mikra_play_file, mikra_play_pcm, mikra_speak_text, mikra_speech_output, mikra_synthesize_file,
};

#[cfg(target_os = "macos")]
impl Speech {
    fn output_id(&self) -> Result<u32, String> {
        let name = CString::new(self.device.as_str()).expect("validated device");
        let device = unsafe { mikra_speech_output(name.as_ptr()) };
        if device == 0 {
            Err(format!(
                "Audio device {:?} is missing or ambiguous. Select the exact name of BlackHole 2ch.",
                self.device
            ))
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
        let voices = crate::macos::audio::installed_voices();
        select_macos_voice(&voices, requested, language)
            .map(str::to_owned)
            .ok_or_else(|| {
                if !requested.is_empty() {
                    format!("macOS voice {requested:?} is not installed.")
                } else if language == Language::Ru {
                    "Install the Russian voice Yuri in System Settings → Accessibility → Read & Speak."
                        .into()
                } else if language == Language::En {
                    "Install a male English voice such as Daniel in System Settings → Accessibility → Read & Speak."
                        .into()
                } else if language == Language::He {
                    "Install the Hebrew voice Carmit with `mikra voices install Carmit` or in System Settings → Accessibility → Read & Speak."
                        .into()
                } else {
                    format!(
                        "Install a {} system voice in Accessibility → Read & Speak. Set voice in config.conf to select it.",
                        language.code()
                    )
                }
            })
    }

    fn cache_entry(&self, voice: &str, language: Language, text: &str) -> Option<PathBuf> {
        (self.cache.enabled() && text.len() <= 1024).then(|| {
            self.cache.entry_path(
                &format!("macos:{voice}"),
                language.code(),
                &self.rate,
                false,
                text,
            )
        })
    }

    fn synthesize_to_cache(
        &self,
        voice: &str,
        text: &str,
        destination: &std::path::Path,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let staged = self.cache.staged_path(destination)?;
        let c_voice = CString::new(voice).map_err(|error| error.to_string())?;
        let c_text = mac_text(text)?;
        let staged_str = staged.to_str().ok_or("Cache path is not valid UTF-8.")?;
        let c_out = CString::new(staged_str).map_err(|error| error.to_string())?;
        let status = unsafe {
            mikra_synthesize_file(
                c_voice.as_ptr(),
                self.rate.parse().expect("validated rate"),
                c_text.as_ptr(),
                c_out.as_ptr(),
                cancel,
            )
        };
        if status != 0 {
            let _ = fs::remove_file(&staged);
            return Err(match status {
                1 => "Speech cancelled".into(),
                2 => format!("Could not initialize voice {voice:?}."),
                5 => "Speech synthesis timed out.".into(),
                _ => "Could not synthesize speech to cache.".into(),
            });
        }
        self.cache.finalize_staged(&staged, destination)
    }

    fn warm_one(
        &self,
        language: Language,
        text: &str,
        cancel: &AtomicBool,
    ) -> Result<bool, String> {
        let voice = self.voice(language)?;
        let Some(destination) = self.cache_entry(&voice, language, text) else {
            return Ok(false);
        };
        if destination.is_file() {
            return Ok(false);
        }
        self.synthesize_to_cache(&voice, text, &destination, cancel)?;
        Ok(destination.is_file())
    }

    fn play(
        &self,
        text: &str,
        forced: Option<Language>,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let device = self.output_id()?;
        for (language, part) in segments(text, forced.unwrap_or(self.language)) {
            if cancel.load(Ordering::Relaxed) {
                return Err("Speech cancelled".into());
            }
            self.play_part(device, part, language, cancel)?;
        }
        Ok(())
    }

    fn play_part(
        &self,
        device: u32,
        text: &str,
        language: Language,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let voice_name = self.voice(language)?;
        let cache_dest = self.cache_entry(&voice_name, language, text);

        if let Some(dest) = &cache_dest {
            let hit = match self.cache.lookup(dest) {
                Some(path) => Some(path),
                None => {
                    let result = self.synthesize_to_cache(&voice_name, text, dest, cancel);
                    if cancel.load(Ordering::Relaxed) {
                        return Err("Speech cancelled".into());
                    }
                    if let Err(error) = &result {
                        if error == "Speech synthesis timed out." {
                            return Err(error.clone());
                        }
                    }
                    result.ok().and_then(|_| self.cache.lookup(dest))
                }
            };
            if let Some(hit) = hit {
                if let Some(hit_str) = hit.to_str() {
                    if let Ok(c_path) = CString::new(hit_str) {
                        let status = unsafe { mikra_play_file(device, c_path.as_ptr(), cancel) };
                        match status {
                            0 => return Ok(()),
                            1 => return Err("Speech cancelled".into()),
                            3 => return Err("The selected audio output is unavailable.".into()),
                            _ => {
                                let _ = fs::remove_file(&hit);
                            }
                        }
                    }
                }
            }
        }

        let voice = CString::new(voice_name).map_err(|error| error.to_string())?;
        // Keep sentence prosody identical with caching enabled or disabled.
        let utterance = mac_text(text)?;
        let status = unsafe {
            mikra_speak_text(
                device,
                voice.as_ptr(),
                self.rate.parse().expect("validated rate"),
                utterance.as_ptr(),
                cancel,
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
            5 => Err("Speech synthesis timed out.".into()),
            _ => Err("The speech engine could not read the text.".into()),
        }
    }

    fn play_typing_cue(&self, count: usize, cancel: &AtomicBool) -> Result<(), String> {
        let device = self.output_id()?;
        let samples = typing_cue_samples().repeat(count);
        let status = unsafe { mikra_play_pcm(device, TYPING_CUE_RATE, &samples, cancel) };
        match status {
            0 => Ok(()),
            1 => Err("Speech cancelled".into()),
            3 => Err("The selected audio output is unavailable.".into()),
            _ => Err("Could not play typing cue.".into()),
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
impl LinuxEngine {
    fn cache_id(&self) -> String {
        match self {
            Self::Piper { binary, model } => {
                use std::os::unix::fs::MetadataExt;
                let stamp = |path: &Path| {
                    fs::metadata(path)
                        .ok()
                        .map(|m| (m.ino(), m.len(), m.mtime(), m.mtime_nsec()))
                };
                format!(
                    "piper:{}:{:?}:{:?}:{:?}",
                    model.display(),
                    stamp(model),
                    stamp(&model.with_extension("onnx.json")),
                    stamp(binary)
                )
            }
            Self::Rhvoice {
                profile,
                data_dir,
                binary,
            } => format!(
                "rhvoice:{profile}:{:?}:{}",
                runtime::rhvoice_stamp(binary, data_dir.as_deref(), profile),
                data_dir
                    .as_deref()
                    .and_then(|path| path.to_str())
                    .unwrap_or("")
            ),
            Self::Espeak { voice } => format!("espeak:{voice}"),
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn piper_works(binary: &Path) -> bool {
    let mut command = piper_command(binary);
    command.arg("--version");
    run(
        &mut command,
        "Piper",
        &[],
        Duration::from_secs(5),
        &AtomicBool::new(false),
    )
    .is_ok_and(|version| !version.trim_ascii().is_empty())
}

#[cfg(target_os = "linux")]
fn piper_audio(wav: Vec<u8>, rate: u32) -> Result<Audio, String> {
    let audio = Audio::wav(wav, "Piper", false)?;
    if audio.rate != rate {
        return Err("Piper sample rate differs from model configuration.".into());
    }
    Ok(audio)
}

#[cfg(target_os = "linux")]
pub(crate) fn check_model(binary: &Path, model: &Path) -> Result<(), String> {
    let rate = voices::model_sample_rate(model)?;
    let mut command = piper_command(binary);
    command.args(["-q", "-m"]).arg(model).args(["-f", "-"]);
    let mut child = process::Process::spawn(&mut command, "Piper", true)?;
    let deadline = std::time::Instant::now() + process::WAV_TIMEOUT;
    let wav = child.wav("123.\n", &AtomicBool::new(false), deadline)?;
    piper_audio(wav, rate).map(|_| ())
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
        let engine = self.engine(language)?;
        let text = sample_text(language);
        self.synthesize(&engine, text, &AtomicBool::new(false))?;
        let mode = if self.robotic { ", robotic" } else { "" };
        Ok(match engine {
            LinuxEngine::Piper { model, .. } => format!("{} (Piper neural{mode})", model.display()),
            LinuxEngine::Rhvoice { profile, .. } => format!("{profile} (RHVoice compact)"),
            LinuxEngine::Espeak { voice } => {
                let hint = if !self.robotic && voices::has_downloadable_pack(language) {
                    " — run `mikra voices install` for natural or compact voices"
                } else {
                    ""
                };
                format!("{voice} (eSpeak NG{mode}{hint})")
            }
        })
    }

    fn cache_entry(&self, engine: &LinuxEngine, lang: Language, text: &str) -> Option<PathBuf> {
        (self.cache.enabled() && text.len() <= 1024).then(|| {
            self.cache.entry_path(
                &engine.cache_id(),
                lang.code(),
                &self.rate,
                self.robotic,
                text,
            )
        })
    }

    fn build_piper_synth(&self, binary: &Path, model: &Path) -> Command {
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
        command.args(["-f", "-"]);
        command
    }

    fn build_rhvoice_synth(
        &self,
        binary: &Path,
        profile: &str,
        data_dir: Option<&Path>,
    ) -> Command {
        let wpm: f32 = self.rate.parse().unwrap_or(175.0);
        let rate_percent = ((wpm / 175.0) * 100.0).round().clamp(50.0, 200.0) as u32;
        let mut command = rhvoice_command(binary, data_dir);
        command.args(["-p", profile, "-r", &rate_percent.to_string(), "-o", "-"]);
        command
    }

    fn build_espeak_synth(&self, voice: &str) -> Command {
        let mut command = Command::new("espeak-ng");
        command.args(["-v", voice, "-s", &self.rate]);
        if self.robotic {
            command.args(["-p", "38", "-g", "3"]);
        }
        command.args(["--stdin", "--stdout"]);
        command
    }

    fn synthesize(
        &self,
        engine: &LinuxEngine,
        text: &str,
        cancel: &AtomicBool,
    ) -> Result<Audio, String> {
        let mut line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        line.push('\n');
        let (mut command, label) = match engine {
            LinuxEngine::Piper { binary, model } => {
                let expected = voices::model_sample_rate(model)?;
                return self.runtime.piper(
                    engine.cache_id(),
                    self.build_piper_synth(binary, model),
                    &line,
                    expected,
                    cancel,
                );
            }
            LinuxEngine::Rhvoice {
                binary,
                profile,
                data_dir,
            } => (
                self.build_rhvoice_synth(binary, profile, data_dir.as_deref()),
                "RHVoice",
            ),
            LinuxEngine::Espeak { voice } => (self.build_espeak_synth(voice), "eSpeak NG"),
        };
        let bytes = run(
            &mut command,
            label,
            line.as_bytes(),
            Duration::from_secs(30),
            cancel,
        )?;
        Audio::wav(bytes, label, false)
    }

    fn cached(&self, destination: &Path) -> Option<Audio> {
        let path = destination.to_owned();
        if let Some(hit) = self.runtime.recall(&path) {
            return Some(hit);
        }
        let path = self.cache.lookup(&path)?;
        let file = fs::File::open(&path).ok()?;
        let mut bytes = Vec::new();
        (&file)
            .take(MAX_ENTRY_BYTES as u64 + 45)
            .read_to_end(&mut bytes)
            .ok()?;
        let audio = Audio::wav(bytes, "Cached speech", true).ok()?;
        self.runtime.remember(&path, &audio, &file.metadata().ok()?);
        Some(audio)
    }

    fn warm_one(
        &self,
        language: Language,
        text: &str,
        cancel: &AtomicBool,
    ) -> Result<bool, String> {
        let engine = self.engine(language)?;
        let Some(dest) = self.cache_entry(&engine, language, text) else {
            return Ok(false);
        };
        if self.cached(&dest).is_some() {
            return Ok(false);
        }
        let audio = self.synthesize(&engine, text, cancel)?;
        self.cache.store_wav_pcm(&dest, audio.rate, &audio.pcm)?;
        Ok(dest.is_file())
    }

    fn render(
        &self,
        engine: &LinuxEngine,
        language: Language,
        text: &str,
        cancel: &AtomicBool,
    ) -> Result<Audio, String> {
        let dest = self.cache_entry(engine, language, text);
        if let Some(hit) = dest.as_deref().and_then(|path| self.cached(path)) {
            return Ok(hit);
        }
        let audio = self.synthesize(engine, text, cancel)?;
        if let Some(dest) = dest {
            self.runtime.store(&self.cache, dest, &audio);
        }
        Ok(audio)
    }

    fn play(
        &self,
        text: &str,
        forced: Option<Language>,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        self.play_inner(text, forced, cancel, None)
    }

    fn play_inner(
        &self,
        text: &str,
        forced: Option<Language>,
        cancel: &AtomicBool,
        mut reference: Option<&mut Vec<f32>>,
    ) -> Result<(), String> {
        if cancel.load(Ordering::Relaxed) {
            return Err("Speech cancelled".into());
        }
        let device = self.runtime.route(|| self.target())?;
        let parts = segments(text, forced.unwrap_or(self.language));
        let (tx, rx) = mpsc::sync_channel::<Audio>(0);
        // The producer prepares only one chunk ahead. Dropping the receiver
        // wakes a blocked sender on cancellation or device loss.
        thread::scope(|scope| {
            let producer = thread::Builder::new()
                .name("mikra-render".into())
                .spawn_scoped(scope, move || -> Result<(), String> {
                    let mut engines = Vec::<(Language, LinuxEngine)>::new();
                    for (language, part) in parts {
                        if cancel.load(Ordering::Relaxed) {
                            return Err("Speech cancelled".into());
                        }
                        let fresh = !engines.iter().any(|(l, _)| *l == language);
                        if fresh {
                            engines.push((language, self.engine(language)?));
                        }
                        let engine =
                            &mut engines.iter_mut().find(|(l, _)| *l == language).unwrap().1;
                        let audio = match self.render(engine, language, part, cancel) {
                            Ok(audio) => audio,
                            Err(err)
                                if fresh
                                    && self.requested_voice(language).is_empty()
                                    && !matches!(engine, LinuxEngine::Espeak { .. })
                                    && !cancel.load(Ordering::Relaxed) =>
                            {
                                eprintln!("Mikra: {err}. Using eSpeak NG for this utterance.");
                                let voice = if language == Language::En {
                                    "en-us"
                                } else {
                                    language.code()
                                };
                                *engine = LinuxEngine::Espeak {
                                    voice: voice.to_owned(),
                                };
                                self.render(engine, language, part, cancel)
                                    .map_err(|other| format!("{err}. Fallback failed: {other}"))?
                            }
                            Err(err) => return Err(err),
                        };
                        if tx.send(audio).is_err() {
                            break;
                        }
                    }
                    Ok(())
                })
                .map_err(|e| e.to_string())?;
            let mut output = output::Output::new(device);
            let result = rx.into_iter().try_for_each(|audio| {
                if let Some(levels) = reference.as_deref_mut() {
                    output::levels(levels, &audio.pcm, audio.rate);
                }
                output.push(&audio, cancel)
            });
            if result.is_err() {
                // The next chunk may already be in synthesis. Interrupt its I/O
                // before joining, and return the original device error.
                cancel.store(true, Ordering::Relaxed);
            }
            let rendered = producer.join().map_err(|_| "Speech renderer failed.")?;
            result?;
            rendered?;
            output.finish(cancel)
        })
    }

    fn play_typing_cue(&self, count: usize, cancel: &AtomicBool) -> Result<(), String> {
        let mut output = output::Output::new(self.runtime.route(|| self.target())?);
        output.push(
            &Audio {
                rate: TYPING_CUE_RATE,
                pcm: typing_cue_pcm().repeat(count).into(),
            },
            cancel,
        )?;
        output.finish(cancel)
    }
}

#[cfg(target_os = "linux")]
#[derive(Clone)]
struct Audio {
    rate: u32,
    pcm: Arc<[u8]>,
}

#[cfg(target_os = "linux")]
impl Audio {
    fn checked(rate: u32, pcm: Vec<u8>, label: &str) -> Result<Self, String> {
        if pcm.len() % 2 != 0
            || !pcm
                .chunks_exact(2)
                .any(|v| i16::from_le_bytes([v[0], v[1]]).unsigned_abs() > 8)
        {
            return Err(format!("{label} returned silent or incomplete audio."));
        }
        Ok(Self {
            rate,
            pcm: pcm.into(),
        })
    }

    fn wav(mut bytes: Vec<u8>, label: &str, cached: bool) -> Result<Self, String> {
        let rate = wav_rate(&mut bytes.as_slice(), label)?
            .ok_or_else(|| format!("{label} returned no WAV audio."))?;
        let declared = u32::from_le_bytes(bytes[40..44].try_into().unwrap()) as usize;
        // Streaming synthesizers use a placeholder when the length is unknown.
        if cached && (declared != bytes.len() - 44 || declared > MAX_ENTRY_BYTES) {
            return Err("Invalid cached WAV length.".into());
        }
        bytes.drain(..44);
        Self::checked(rate, bytes, label)
    }
}

fn sample_text(language: Language) -> &'static str {
    match language {
        Language::Ru => "Проверка микрофона.",
        Language::He => "בדיקת מיקרופון",
        Language::Extra("fr") => "Test du microphone.",
        Language::Extra("es") => "Prueba de micrófono.",
        Language::Extra("de") => "Mikrofontest.",
        _ => "Microphone test.",
    }
}

#[cfg(any(target_os = "linux", test))]
fn mikra_loopback_linked(links: &str) -> bool {
    let mut in_mikra_sink = false;
    let mut in_capture = false;
    for line in links.lines() {
        if !line.starts_with(char::is_whitespace) {
            in_mikra_sink = line.trim_end().starts_with("mikra_sink:");
            in_capture = line.starts_with("mikra_capture:");
        } else if in_capture {
            if line.trim_start().starts_with("|<- mikra_sink:") {
                return true;
            }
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
    let rate = u32::from_le_bytes(header[24..28].try_into().unwrap());
    if !(8000..=384000).contains(&rate) {
        return Err(format!("{label} returned an invalid sample rate."));
    }
    Ok(Some(rate))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "macos")]
    use std::time::Duration;

    #[test]
    fn rejects_impossible_sample_rates() {
        for rate in [0, 1, 999999] {
            let header = crate::cache::wav_header(rate, 4);
            assert!(wav_rate(&mut &header[..], "test").is_err());
        }
    }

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

    #[cfg(target_os = "linux")]
    #[test]
    fn rejects_silent_truncated_and_unaligned_audio() {
        assert!(Audio::checked(22050, vec![0; 100], "test").is_err());
        assert!(Audio::checked(22050, vec![1, 2, 3], "test").is_err());
        let mut bytes = crate::cache::wav_header(22050, 8).to_vec();
        bytes.extend([10, 1, 10, 1]);
        assert!(Audio::wav(bytes.clone(), "cached", true).is_err());
        bytes.extend([10, 1, 10, 1]);
        assert_eq!(Audio::wav(bytes, "cached", true).unwrap().pcm.len(), 8);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn piper_replacement_invalidates_cached_speech() {
        let dir = std::env::temp_dir().join(format!("mikra-model-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let model = dir.join("voice.onnx");
        let engine = LinuxEngine::Piper {
            binary: dir.join("piper"),
            model: model.clone(),
        };
        fs::write(&model, "model").unwrap();
        let before = engine.cache_id();
        fs::write(&model, "replacement").unwrap();
        assert_ne!(before, engine.cache_id());
        let before = engine.cache_id();
        fs::write(model.with_extension("onnx.json"), "{}").unwrap();
        assert_ne!(before, engine.cache_id());
        assert!(voices::model_sample_rate(&model).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires PipeWire or an isolated playback fixture"]
    fn continuous_speech() {
        let paths = Paths::resolve().unwrap();
        let config = Config::load(&paths).unwrap();
        let speech = Speech::new(&config, &paths);
        let text="Добрый день! Проверяю звук и произношение нескольких слов. Слушаю второе предложение. Это третья фраза.";
        let cancel = AtomicBool::new(false);
        speech.play(text, Some(Language::Ru), &cancel).unwrap();
        speech
            .play("Привет, Mikra! Hello again.", None, &cancel)
            .unwrap();
    }

    #[test]
    fn detects_mikra_loopback_link_only_from_mikra_sink() {
        let valid = concat!(
            "alsa_output.pci:monitor_FL\n  |-> other:input_FL\n",
            "mikra_sink:monitor_MONO\n  |-> mikra_capture:input_MONO\n",
        );
        assert!(mikra_loopback_linked(valid));
        assert!(mikra_loopback_linked(
            "mikra_capture:input_MONO\n  |<- mikra_sink:monitor_MONO\n"
        ));

        let hijacked = concat!(
            "alsa_output.pci:monitor_FL\n  |-> mikra_capture:input_MONO\n",
            "mikra_sink:monitor_MONO\n",
        );
        assert!(!mikra_loopback_linked(hijacked));
        assert!(!mikra_loopback_linked(""));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn prefers_configured_voice_then_installed_voice_in_same_language() {
        let voices = vec![
            ("Milena".into(), "ru_RU".into(), "milena-id".into()),
            ("Samantha".into(), "en_US".into(), "sam-id".into()),
            ("Daniel (Enhanced)".into(), "en-GB".into(), "dan-id".into()),
        ];
        assert_eq!(
            select_macos_voice(&voices, "", Language::Ru),
            Some("milena-id")
        );
        assert_eq!(
            select_macos_voice(&voices, "", Language::En),
            Some("dan-id")
        );
        assert_eq!(
            select_macos_voice(&voices, "Daniel", Language::En),
            Some("dan-id")
        );
        assert_eq!(
            select_macos_voice(&voices, "Samantha", Language::En),
            Some("sam-id")
        );
        assert_eq!(select_macos_voice(&voices, "Yuri", Language::Ru), None);
        assert_eq!(select_macos_voice(&voices, "", Language::He), None);
    }

    #[test]
    fn generates_clean_typing_cue_waveform() {
        let samples = typing_cue_samples();
        let pcm = typing_cue_pcm();
        assert_eq!(pcm.len(), samples.len() * 2);
        assert_eq!(samples.first().copied(), Some(0));
        assert_eq!(samples.last().copied(), Some(0));
        let voiced = samples.iter().filter(|sample| sample.abs() > 256).count();
        assert!(voiced > 350, "expected audible cue, got {voiced} samples");
        let peak = samples.iter().map(|sample| sample.abs()).max().unwrap_or(0);
        assert!((12000..=24000).contains(&peak), "unexpected peak {peak}");

        let header = crate::cache::wav_header(TYPING_CUE_RATE, pcm.len() as u32);
        assert_eq!(&header[..4], b"RIFF");
        assert_eq!(&header[8..12], b"WAVE");
    }

    #[test]
    fn typing_cli_enables_and_disables_options() {
        let dir = std::env::temp_dir().join(format!("mikra-typing-cli-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let paths = Paths {
            config: dir.join("config.conf"),
            data: PathBuf::from("data"),
            cache: dir.join("cache"),
        };
        typing_command(&paths, "", &["enable".into(), "5".into()]).unwrap();
        let enabled = Config::load(&paths).unwrap();
        assert!(enabled.typing_sound);

        typing_command(&paths, "", &["disable".into()]).unwrap();
        let disabled = Config::load(&paths).unwrap();
        assert!(!disabled.typing_sound);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "requires the platform virtual microphone"]
    fn typing_cue_virtual_microphone() {
        let paths = Paths::resolve().unwrap();
        let config = Config::load(&paths).unwrap();
        let speech = Speech::new(&config, &paths);
        thread::sleep(Duration::from_millis(300));
        let cue = speech.submit_typing_cue(3).unwrap();
        cue.result
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        for _ in 0..5 {
            let cue = speech.submit_typing_cue(1).unwrap();
            thread::sleep(Duration::from_millis(10));
            cue.cancel_and_wait();
        }
        thread::sleep(Duration::from_millis(300));
    }

    #[test]
    #[ignore = "requires the platform virtual microphone"]
    fn virtual_microphone() {
        let paths = Paths::resolve().unwrap();
        let config = Config::load(&paths).unwrap();
        let speech = Speech::new(&config, &paths);
        speech.check().unwrap();
        let warmed = speech
            .warm_blocking(&["Добрый день, это тест.".into()])
            .unwrap();
        assert_eq!(warmed, 1);
        assert_eq!(
            speech
                .warm_blocking(&["Добрый день, это тест.".into()])
                .unwrap(),
            0
        );
        #[cfg(target_os = "linux")]
        let samples: &[&str] = &[
            "Добрый день, это тест.",
            "Hello, this is a test.",
            "שלום, זו בדיקה.",
            "Hello, this is a test.",
        ];
        #[cfg(not(target_os = "linux"))]
        let samples: &[&str] = &[
            "Добрый день, это тест.",
            "Hello, this is a test.",
            "Hello, this is a test.",
        ];
        for &text in samples {
            let job = speech.submit(text.into(), None).unwrap();
            job.result
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
                .unwrap();
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires BlackHole 2ch"]
    fn cached_audio_replays_and_cancels() {
        let path =
            std::env::temp_dir().join(format!("mikra-cache-playback-{}.wav", std::process::id()));
        let pcm = typing_cue_pcm().repeat(3);
        let mut wav = crate::cache::wav_header(TYPING_CUE_RATE, pcm.len() as u32).to_vec();
        wav.extend(pcm);
        fs::write(&path, wav).unwrap();
        let c_path = CString::new(path.to_str().unwrap()).unwrap();
        let device = unsafe { mikra_speech_output(c"BlackHole 2ch".as_ptr()) };
        assert_ne!(device, 0);
        let cancel = AtomicBool::new(false);
        let play = || unsafe { mikra_play_file(device, c_path.as_ptr(), &cancel) };

        assert_eq!(play(), 0);
        thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(100));
                cancel.store(true, Ordering::Relaxed);
            });
            assert_eq!(play(), 1);
        });
        cancel.store(false, Ordering::Relaxed);
        assert_eq!(play(), 0);
        fs::remove_file(path).unwrap();
    }

    #[test]
    #[ignore = "requires the platform virtual microphone"]
    fn replaces_speech_and_reports_missing_device() {
        let paths = Paths::resolve().unwrap();
        let config = Config::load(&paths).unwrap();
        let mut speech = Speech::new(&config, &paths);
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
