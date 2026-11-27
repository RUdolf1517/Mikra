use crate::{
    config::{Config, Language},
    suggest::is_cyrillic,
};
use std::{
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
};

#[cfg(target_os = "macos")]
use std::ffi::{c_char, c_int, c_void, CString};
#[cfg(target_os = "linux")]
use std::{
    io::{Read, Write},
    process::{Child, Stdio},
    time::Duration,
};

#[derive(Clone)]
pub struct Speech {
    language: Language,
    rate: String,
    ru: String,
    en: String,
    extra_voice: String,
    device: String,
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
            extra_voice: config.voice.clone(),
            device: config.device.clone(),
        }
    }

    fn detect_language(&self, text: &str) -> Language {
        match self.language {
            Language::Auto => {
                let mut ru = 0;
                let mut en = 0;
                for character in text.chars().filter(|character| character.is_alphabetic()) {
                    if is_cyrillic(character) {
                        ru += 1;
                    } else {
                        en += 1;
                    }
                }
                if ru > en {
                    Language::Ru
                } else {
                    Language::En
                }
            }
            language => language,
        }
    }

    pub fn check(&self) -> Result<(), String> {
        let device = self.target()?;
        let languages: &[Language] = match &self.language {
            Language::Auto => &[Language::Ru, Language::En],
            language => std::slice::from_ref(language),
        };
        for &language in languages {
            let voice = self.voice(language)?;
            #[cfg(target_os = "linux")]
            captured(
                Command::new("espeak-ng").args(["-v", &voice, "-q", "Mikra"]),
                "eSpeak NG voice",
            )?;
            println!(
                "{} voice: {voice}",
                match language {
                    Language::Ru => "Russian",
                    Language::En => "English",
                    language => language.code(),
                }
            );
        }
        println!("Audio target: {} ({device})", self.device);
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
        "de" => &["Markus", "Yannick"],
        "es" => &["Jorge", "Diego", "Juan"],
        "fr" => &["Thomas", "Nicolas"],
        _ => &[],
    };
    preferred.iter().find_map(|wanted| {
        available.clone().find_map(|(name, locale)| {
            let base = name.split_once(" (").map_or(name, |(base, _)| base);
            (locale
                .split_once('_')
                .is_some_and(|(code, _)| code == language.code())
                && base == *wanted)
                .then_some(name)
        })
    })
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

    fn voice(&self, language: Language) -> Result<String, String> {
        let requested = match language {
            Language::Ru => &self.ru,
            Language::En => &self.en,
            _ => &self.extra_voice,
        };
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

    fn voice(&self, language: Language) -> Result<String, String> {
        let (requested, code) = match language {
            Language::Ru => (&self.ru, "ru"),
            Language::En => (&self.en, "en-us"),
            language => (&self.extra_voice, language.code()),
        };
        Ok(if requested.is_empty() {
            format!("{code}+m3")
        } else {
            requested.clone()
        })
    }

    fn play(&self, text: &str, cancel: &AtomicBool) -> Result<(), String> {
        let device = self.target()?;
        let voice = self.voice(self.detect_language(text))?;
        if cancel.load(Ordering::Relaxed) {
            return Err("Speech cancelled".into());
        }
        let mut command = Command::new("espeak-ng");
        command.args(["-v", &voice, "-s", &self.rate, "-z", "--stdout"]);
        // eSpeak's line-by-line reader is limited to 999 bytes per line.
        let bulk = text.split_whitespace().any(|word| word.len() >= 999);
        if bulk {
            command.arg("--stdin");
        }
        let mut synth = start(
            command.stdin(Stdio::piped()).stdout(Stdio::piped()),
            "eSpeak NG",
        )?;
        let mut input = synth.stdin.take().unwrap();
        let mut audio = synth.stdout.take().unwrap();

        thread::scope(|scope| {
            let feed =
                match thread::Builder::new().spawn_scoped(scope, move || -> std::io::Result<()> {
                    if bulk {
                        writeln!(input, "{text}")?;
                    } else {
                        for word in text.split_whitespace() {
                            writeln!(input, "{word}")?;
                        }
                    }
                    Ok(())
                }) {
                    Ok(feed) => feed,
                    Err(error) => {
                        stop(&mut synth);
                        return Err(format!("Could not feed speech: {error}"));
                    }
                };
            let result = (|| {
                let rate = wav_rate(&mut audio)?.to_string();
                let mut player = start(Command::new("pw-play").args([
                    "--raw", "--rate", &rate, "--channels", "1", "--format", "s16", "--target", &device,
                    "--properties", "{ node.dont-fallback = true node.dont-reconnect = true node.dont-move = true }", "-",
                ]).stdin(audio).stdout(Stdio::null()), "pw-play")?;
                wait_for("pw-play", &mut player, cancel)?;
                wait_for("eSpeak NG", &mut synth, cancel)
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
}

#[cfg(target_os = "linux")]
fn wav_rate(audio: &mut impl Read) -> Result<u32, String> {
    // eSpeak writes this fixed 44-byte PCM header before streaming samples.
    let mut header = [0; 44];
    audio
        .read_exact(&mut header)
        .map_err(|error| format!("Could not read eSpeak audio: {error}"))?;
    if &header[..4] != b"RIFF"
        || &header[8..16] != b"WAVEfmt "
        || &header[16..24] != b"\x10\0\0\0\x01\0\x01\0"
        || &header[32..40] != b"\x02\0\x10\0data"
    {
        return Err("eSpeak returned an unsupported WAV format.".into());
    }
    Ok(u32::from_le_bytes(header[24..28].try_into().unwrap()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Paths;
    #[cfg(target_os = "macos")]
    use std::time::Duration;

    #[cfg(target_os = "macos")]
    #[test]
    fn defaults_to_male_voices_only() {
        let voices = "Milena ru_RU # Sample\nSamantha en_US # Sample\nDaniel en_GB # Sample";
        assert_eq!(select_macos_voice(voices, "", Language::Ru), None);
        assert_eq!(select_macos_voice(voices, "", Language::En), Some("Daniel"));
        assert_eq!(
            select_macos_voice(voices, "Milena", Language::Ru),
            Some("Milena")
        );
        let russian = "Yuri (Enhanced) ru_RU # Sample";
        assert_eq!(
            select_macos_voice(russian, "", Language::Ru),
            Some("Yuri (Enhanced)")
        );
    }

    #[test]
    #[ignore = "requires the platform virtual microphone"]
    fn virtual_microphone() {
        let config = Config::load(&Paths::resolve().unwrap()).unwrap();
        let speech = Speech::new(&config);
        speech.check().unwrap();
        for text in ["Добрый день, это тест.", "Hello, this is a test."] {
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
