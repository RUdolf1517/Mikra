use crate::{
    cache::Cache,
    config::{Config, Language, Paths},
    suggest::{is_cyrillic, is_hebrew},
};
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, OnceLock,
    },
    thread,
};

#[cfg(target_os = "linux")]
use crate::{cache::MAX_ENTRY_BYTES, voices};
#[cfg(target_os = "macos")]
use std::ffi::{c_char, c_int, c_void, CString};
#[cfg(target_os = "linux")]
use std::{
    env,
    ffi::OsString,
    io::{Read, Write},
    path::Path,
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
    cache: Cache,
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
            #[cfg(target_os = "linux")]
            if let LinuxEngine::Piper { binary, model } = self.engine(language)? {
                // A version string alone cannot verify the model or its runtime libraries.
                let mut cmd = self.build_piper_synth(&binary, &model);
                let text = if language == Language::Ru {
                    "Проверка"
                } else {
                    "Test"
                };
                let pcm =
                    synthesize_raw_pcm(&mut cmd, "Piper", text, false, &AtomicBool::new(false))?;
                if pcm.len() < 2 || pcm.len() % 2 != 0 || pcm.iter().all(|&b| b == 0) {
                    return Err(format!(
                        "Piper produced no usable speech for {}",
                        model.display()
                    ));
                }
            }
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
            if self.warm_one(self.detect_language(text), text, &cancel)? {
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
                    let _ = speech.warm_one(speech.detect_language(&text), &text, &worker_cancel);
                }
            })
            .ok()?;
        Some(cancel)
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
    fn mikra_synthesize_file(
        voice: *const c_char,
        rate: f32,
        text: *const c_char,
        output_path: *const c_char,
        cancelled: extern "C" fn(*const c_void) -> bool,
        context: *const c_void,
    ) -> c_int;
    fn mikra_play_file(
        device: u32,
        path: *const c_char,
        cancelled: extern "C" fn(*const c_void) -> bool,
        context: *const c_void,
    ) -> c_int;
    fn mikra_play_pcm(
        device: u32,
        sample_rate: u32,
        samples: *const i16,
        frame_count: usize,
        cancelled: extern "C" fn(*const c_void) -> bool,
        context: *const c_void,
    ) -> c_int;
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
extern "C" fn macos_cancelled(context: *const c_void) -> bool {
    unsafe { &*context.cast::<AtomicBool>() }.load(Ordering::Relaxed)
}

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
        let utterance = text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .replace("[[", "[ [");
        let c_text = CString::new(utterance).map_err(|error| error.to_string())?;
        let staged_str = staged.to_str().ok_or("Cache path is not valid UTF-8.")?;
        let c_out = CString::new(staged_str).map_err(|error| error.to_string())?;
        let status = unsafe {
            mikra_synthesize_file(
                c_voice.as_ptr(),
                self.rate.parse().expect("validated rate"),
                c_text.as_ptr(),
                c_out.as_ptr(),
                macos_cancelled,
                std::ptr::from_ref(cancel).cast(),
            )
        };
        if status != 0 {
            let _ = fs::remove_file(&staged);
            return Err(match status {
                1 => "Speech cancelled".into(),
                2 => format!("Could not initialize voice {voice:?}."),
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
        let language = forced.unwrap_or_else(|| self.detect_language(text));
        let voice_name = self.voice(language)?;
        let cache_dest = self.cache_entry(&voice_name, language, text);

        if let Some(dest) = &cache_dest {
            if self.cache.lookup(dest).is_none() {
                if let Err(error) = self.synthesize_to_cache(&voice_name, text, dest, cancel) {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(error);
                    }
                }
            }
            if let Some(hit) = self.cache.lookup(dest) {
                if let Some(hit_str) = hit.to_str() {
                    if let Ok(c_path) = CString::new(hit_str) {
                        let status = unsafe {
                            mikra_play_file(
                                device,
                                c_path.as_ptr(),
                                macos_cancelled,
                                std::ptr::from_ref(cancel).cast(),
                            )
                        };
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
                macos_cancelled,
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

    fn play_typing_cue(&self, count: usize, cancel: &AtomicBool) -> Result<(), String> {
        let device = self.output_id()?;
        let samples = typing_cue_samples().repeat(count);
        let status = unsafe {
            mikra_play_pcm(
                device,
                TYPING_CUE_RATE,
                samples.as_ptr(),
                samples.len(),
                macos_cancelled,
                std::ptr::from_ref(cancel).cast(),
            )
        };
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
            Self::Piper { model, .. } => format!("piper:{}", model.display()),
            Self::Rhvoice {
                profile, data_dir, ..
            } => format!(
                "rhvoice:{profile}:{}",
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
        command.arg("--output-raw");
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

    fn warm_one(
        &self,
        language: Language,
        text: &str,
        cancel: &AtomicBool,
    ) -> Result<bool, String> {
        let engine = self.engine(language)?;
        let Some(destination) = self.cache_entry(&engine, language, text) else {
            return Ok(false);
        };
        if destination.is_file() {
            return Ok(false);
        }
        let (sample_rate, pcm) = match &engine {
            LinuxEngine::Piper { binary, model } => {
                let rate = voices::model_sample_rate(model);
                let mut cmd = self.build_piper_synth(binary, model);
                let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
                let pcm = synthesize_raw_pcm(&mut cmd, "Piper", &line, false, cancel)?;
                (rate, pcm)
            }
            LinuxEngine::Rhvoice {
                binary,
                profile,
                data_dir,
            } => {
                let mut cmd = self.build_rhvoice_synth(binary, profile, data_dir.as_deref());
                synthesize_wav_pcm(&mut cmd, "RHVoice", text, cancel)?
            }
            LinuxEngine::Espeak { voice } => {
                let mut cmd = self.build_espeak_synth(voice);
                synthesize_wav_pcm(&mut cmd, "eSpeak NG", text, cancel)?
            }
        };
        if pcm.is_empty() {
            return Ok(false);
        }
        self.cache.store_wav_pcm(&destination, sample_rate, &pcm)?;
        Ok(destination.is_file())
    }

    fn play(
        &self,
        text: &str,
        forced: Option<Language>,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let device = self.target()?;
        let language = forced.unwrap_or_else(|| self.detect_language(text));
        let engine = self.engine(language)?;
        if cancel.load(Ordering::Relaxed) {
            return Err("Speech cancelled".into());
        }
        let cache_dest = self.cache_entry(&engine, language, text);
        if let Some(hit) = cache_dest
            .as_deref()
            .and_then(|path| self.cache.lookup(path))
        {
            if let Ok(mut file) = fs::File::open(&hit) {
                match wav_rate(&mut file, "Cached speech") {
                    Ok(Some(sample_rate)) => {
                        return stream_to_pw_play(&mut file, sample_rate, &device, None, cancel);
                    }
                    _ => {
                        let _ = fs::remove_file(&hit);
                    }
                }
            }
        }

        let cache_target = cache_dest.as_deref().map(|path| (&self.cache, path));
        match engine {
            LinuxEngine::Piper { binary, model } => self.play_piper(
                &binary,
                &model,
                &device,
                text,
                cache_dest.as_deref(),
                cancel,
            ),
            LinuxEngine::Rhvoice {
                binary,
                profile,
                data_dir,
            } => {
                let mut cmd = self.build_rhvoice_synth(&binary, &profile, data_dir.as_deref());
                play_wav_stream(&mut cmd, "RHVoice", &device, text, cache_target, cancel)
            }
            LinuxEngine::Espeak { voice } => {
                let mut cmd = self.build_espeak_synth(&voice);
                play_wav_stream(&mut cmd, "eSpeak NG", &device, text, cache_target, cancel)
            }
        }
    }

    fn play_typing_cue(&self, count: usize, cancel: &AtomicBool) -> Result<(), String> {
        let device = self.target()?;
        if cancel.load(Ordering::Relaxed) {
            return Err("Speech cancelled".into());
        }
        let mut cursor = std::io::Cursor::new(typing_cue_pcm().repeat(count));
        stream_to_pw_play(&mut cursor, TYPING_CUE_RATE, &device, None, cancel)
    }

    fn play_piper(
        &self,
        binary: &Path,
        model: &Path,
        device: &str,
        text: &str,
        cache_dest: Option<&Path>,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let sample_rate = voices::model_sample_rate(model);
        let mut command = self.build_piper_synth(binary, model);
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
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
            let mut captured_pcm = cache_dest.map(|_| Vec::new());
            let result = (|| {
                stream_to_pw_play(
                    &mut audio,
                    sample_rate,
                    device,
                    captured_pcm.as_mut(),
                    cancel,
                )?;
                wait_for("Piper", &mut synth, cancel)
            })();
            if result.is_err() {
                stop(&mut synth);
            }
            let feed = feed
                .join()
                .map_err(|_| "The speech input worker failed.".to_owned())?;
            let final_res = result
                .and_then(|()| feed.map_err(|error| format!("Could not feed speech: {error}")));
            if final_res.is_ok() {
                if let (Some(dest), Some(pcm)) = (cache_dest, captured_pcm) {
                    let _ = self.cache.store_wav_pcm(dest, sample_rate, &pcm);
                }
            }
            final_res
        })
    }
}

#[cfg(target_os = "linux")]
fn read_stream_checked(
    audio: &mut impl Read,
    cancel: &AtomicBool,
    label: &str,
) -> Result<Vec<u8>, String> {
    let mut pcm = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("Speech cancelled".into());
        }
        match audio.read(&mut buffer) {
            Ok(0) => return Ok(pcm),
            Ok(count) => {
                if pcm.len().saturating_add(count) > MAX_ENTRY_BYTES {
                    return Err(format!("{label} exceeded cache size limit."));
                }
                pcm.extend_from_slice(&buffer[..count]);
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(format!("Could not read {label} audio: {error}")),
        }
    }
}

#[cfg(target_os = "linux")]
fn synthesize_raw_pcm(
    command: &mut Command,
    label: &str,
    text: &str,
    has_wav_header: bool,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, String> {
    command.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut synth = start(command, label)?;
    let mut input = synth.stdin.take().unwrap();
    let mut audio = synth.stdout.take().unwrap();
    let line = text.to_owned();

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
            if has_wav_header && wav_rate(&mut audio, label)?.is_none() {
                wait_for(label, &mut synth, cancel)?;
                return Ok(Vec::new());
            }
            let pcm = read_stream_checked(&mut audio, cancel, label)?;
            wait_for(label, &mut synth, cancel)?;
            Ok(pcm)
        })();
        if result.is_err() {
            stop(&mut synth);
        }
        let feed = feed
            .join()
            .map_err(|_| "The speech input worker failed.".to_owned())?;
        feed.map_err(|error| format!("Could not feed speech: {error}"))?;
        result
    })
}

#[cfg(target_os = "linux")]
fn synthesize_wav_pcm(
    command: &mut Command,
    label: &str,
    text: &str,
    cancel: &AtomicBool,
) -> Result<(u32, Vec<u8>), String> {
    command.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut synth = start(command, label)?;
    let mut input = synth.stdin.take().unwrap();
    let mut audio = synth.stdout.take().unwrap();
    let line = text.to_owned();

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
            let Some(rate) = wav_rate(&mut audio, label)? else {
                wait_for(label, &mut synth, cancel)?;
                return Ok((22050, Vec::new()));
            };
            let pcm = read_stream_checked(&mut audio, cancel, label)?;
            wait_for(label, &mut synth, cancel)?;
            Ok((rate, pcm))
        })();
        if result.is_err() {
            stop(&mut synth);
        }
        let feed = feed
            .join()
            .map_err(|_| "The speech input worker failed.".to_owned())?;
        feed.map_err(|error| format!("Could not feed speech: {error}"))?;
        result
    })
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
    audio: &mut impl Read,
    sample_rate: u32,
    device: &str,
    mut capture: Option<&mut Vec<u8>>,
    cancel: &AtomicBool,
) -> Result<(), String> {
    use std::io::{BufRead, BufReader};
    // Wait for the first samples before opening a real-time playback stream.
    let mut audio = BufReader::new(audio);
    if audio
        .fill_buf()
        .map_err(|e| format!("Could not read audio: {e}"))?
        .is_empty()
    {
        return Err("No audio samples received.".into());
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("Speech cancelled".into());
    }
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
                    if let Some(pcm) = capture.as_mut() {
                        if pcm.len().saturating_add(count) <= MAX_ENTRY_BYTES {
                            pcm.extend_from_slice(&buffer[..count]);
                        } else {
                            // The caller still owns the buffer and would save its prefix.
                            pcm.clear();
                            capture = None;
                        }
                    }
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
    cache_target: Option<(&Cache, &Path)>,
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
        let mut captured_pcm = cache_target.map(|_| Vec::new());
        let mut detected_rate = None;
        let result = (|| {
            if let Some(sample_rate) = wav_rate(&mut audio, label)? {
                detected_rate = Some(sample_rate);
                stream_to_pw_play(
                    &mut audio,
                    sample_rate,
                    device,
                    captured_pcm.as_mut(),
                    cancel,
                )?;
            } else {
                wait_for(label, &mut synth, cancel)?;
                return Err(format!("{label} returned no WAV audio."));
            }
            wait_for(label, &mut synth, cancel)
        })();
        if result.is_err() {
            stop(&mut synth);
        }
        let feed = feed
            .join()
            .map_err(|_| "The speech input worker failed.".to_owned())?;
        let final_res =
            result.and_then(|()| feed.map_err(|error| format!("Could not feed speech: {error}")));
        if final_res.is_ok() {
            if let (Some((cache, dest)), Some(rate), Some(pcm)) =
                (cache_target, detected_rate, captured_pcm)
            {
                let _ = cache.store_wav_pcm(dest, rate, &pcm);
            }
        }
        final_res
    })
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
    fn empty_synthesis_fails_before_playback() {
        let cancel = AtomicBool::new(false);
        let err =
            stream_to_pw_play(&mut std::io::empty(), 22050, "unused", None, &cancel).unwrap_err();
        assert!(err.contains("No audio samples"));
        let err = play_wav_stream(
            Command::new("sh").args(["-c", "cat >/dev/null"]),
            "test",
            "unused",
            "hello",
            None,
            &cancel,
        )
        .unwrap_err();
        assert!(err.contains("no WAV audio"));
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
        let play = || unsafe {
            mikra_play_file(
                device,
                c_path.as_ptr(),
                macos_cancelled,
                std::ptr::from_ref(&cancel).cast(),
            )
        };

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
