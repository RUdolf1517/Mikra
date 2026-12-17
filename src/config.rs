use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

pub const SHIFT: u32 = 1;
pub const CTRL: u32 = 2;
pub const ALT: u32 = 4;
pub const SUPER: u32 = 8;
pub const MIN_SUGGESTIONS: usize = 3;
pub const MAX_SUGGESTIONS: usize = 9;

#[cfg(target_os = "macos")]
const SUPER_NAME: &str = "Cmd";
#[cfg(not(target_os = "macos"))]
const SUPER_NAME: &str = "Super";

#[cfg(target_os = "macos")]
const SETTINGS_DEFAULT: &str = "Cmd+,";
#[cfg(not(target_os = "macos"))]
const SETTINGS_DEFAULT: &str = "Ctrl+,";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub code: u32,
    pub mods: u32,
}

// Non-printing keys use their XKB keysym values on both platforms.
impl Key {
    fn parse(value: &str) -> Result<Self, String> {
        let mut parts = value.rsplit('+');
        let name = parts.next().unwrap().trim().to_ascii_uppercase();
        let code = match name.as_str() {
            "SPACE" => 32,
            "UP" => 0xff52,
            "DOWN" => 0xff54,
            "LEFT" => 0xff51,
            "RIGHT" => 0xff53,
            "TAB" => 0xff09,
            "ENTER" => 0xff0d,
            "ESCAPE" => 0xff1b,
            "BACKSPACE" => 0xff08,
            "DELETE" => 0xffff,
            "HOME" => 0xff50,
            "END" => 0xff57,
            "PAGEUP" => 0xff55,
            "PAGEDOWN" => 0xff56,
            _ if name.len() == 1 && name.as_bytes()[0].is_ascii_graphic() => {
                name.as_bytes()[0].to_ascii_lowercase().into()
            }
            _ => name
                .strip_prefix('F')
                .and_then(|number| number.parse::<u32>().ok())
                .filter(|number| (1..=12).contains(number))
                .map(|number| 0xffbd + number)
                .ok_or_else(|| format!("unknown key in {value:?}"))?,
        };
        let mut mods = 0;
        for part in parts {
            let bit = match part.trim().to_ascii_lowercase().as_str() {
                "shift" => SHIFT,
                "ctrl" => CTRL,
                "alt" => ALT,
                "super" | "cmd" | "command" => SUPER,
                _ => return Err(format!("unknown modifier in {value:?}")),
            };
            if mods & bit != 0 {
                return Err(format!("repeated modifier in {value:?}"));
            }
            mods |= bit;
        }
        if code < 128 && mods & (CTRL | ALT | SUPER) == 0 {
            return Err(format!(
                "add Ctrl, Alt or Super to {value:?} to keep normal typing available"
            ));
        }
        Ok(Self { code, mods })
    }
}

impl std::fmt::Display for Key {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (bit, name) in [
            (CTRL, "Ctrl"),
            (ALT, "Alt"),
            (SHIFT, "Shift"),
            (SUPER, SUPER_NAME),
        ] {
            if self.mods & bit != 0 {
                write!(output, "{name}+")?;
            }
        }
        let name = match self.code {
            32 => "Space",
            0xff52 => "Up",
            0xff54 => "Down",
            0xff51 => "Left",
            0xff53 => "Right",
            0xff09 => "Tab",
            0xff0d => "Enter",
            0xff1b => "Escape",
            0xff08 => "Backspace",
            0xffff => "Delete",
            0xff50 => "Home",
            0xff57 => "End",
            0xff55 => "PageUp",
            0xff56 => "PageDown",
            0xffbe..=0xffc9 => return write!(output, "F{}", self.code - 0xffbd),
            key => return write!(output, "{}", (key as u8 as char).to_ascii_uppercase()),
        };
        output.write_str(name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Auto,
    Ru,
    En,
    He,
    Extra(&'static str),
}

impl Language {
    pub fn code(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Ru => "ru",
            Self::En => "en",
            Self::He => "he",
            Self::Extra(code) => code,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Phrase {
    pub alias: Option<String>,
    pub text: String,
}

pub struct Config {
    pub hotkey: Key,
    pub keys: [Key; 10],
    pub layout_pair: crate::layout::Pair,
    pub monitor_on_start: bool,
    pub typing_sound: bool,
    pub update_interval_hours: u32,
    pub width: u32,
    pub suggestions: usize,
    pub ru: PathBuf,
    pub en: PathBuf,
    pub he: Option<PathBuf>,
    pub he_required: bool,
    pub phrases: PathBuf,
    pub phrase_entries: Vec<Phrase>,
    pub dictionary: Option<PathBuf>,
    pub voice: String,
    triggers: std::collections::HashMap<String, String>,
    pub language: Language,
    pub rate: u32,
    pub robotic: bool,
    pub translate: bool,
    pub cache_mb: u32,
    pub cache_warmup: bool,
    pub voice_ru: String,
    pub voice_en: String,
    pub voice_he: String,
    pub device: String,
}

#[derive(Clone)]
pub struct Paths {
    pub config: PathBuf,
    pub data: PathBuf,
    pub cache: PathBuf,
}

impl Paths {
    #[cfg(target_os = "linux")]
    pub fn user_data() -> Option<PathBuf> {
        let home = env::var_os("HOME")?;
        let data_home = env::var_os("XDG_DATA_HOME")
            .filter(|path| Path::new(path).is_absolute())
            .map_or_else(|| Path::new(&home).join(".local/share"), PathBuf::from);
        Some(data_home.join("mikra"))
    }

    pub fn language_file(&self, code: &str) -> PathBuf {
        self.config
            .with_file_name("languages")
            .join(format!("{code}.txt"))
    }

    pub fn read(&self) -> Result<String, String> {
        match fs::read_to_string(&self.config) {
            Ok(contents) => Ok(contents),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
            Err(error) => Err(format!("{}: {error}", self.config.display())),
        }
    }

    pub fn resolve() -> Result<Self, String> {
        let home = env::var_os("HOME").ok_or("HOME is unset")?;
        let config_home = env::var_os("XDG_CONFIG_HOME")
            .filter(|path| Path::new(path).is_absolute())
            .map_or_else(|| Path::new(&home).join(".config"), PathBuf::from);
        let data_home = env::var_os("XDG_DATA_HOME")
            .filter(|path| Path::new(path).is_absolute())
            .map_or_else(|| Path::new(&home).join(".local/share"), PathBuf::from);
        let cache_home = env::var_os("XDG_CACHE_HOME")
            .filter(|path| Path::new(path).is_absolute())
            .map_or_else(|| Path::new(&home).join(".cache"), PathBuf::from);
        let mut data = data_home.join("mikra");
        if !data.is_dir() {
            let exe = env::current_exe().map_err(|error| error.to_string())?;
            if let Some(root) = exe.parent().and_then(Path::parent).and_then(Path::parent) {
                let dev_data = root.join("data");
                if root.join("Cargo.toml").is_file() && dev_data.is_dir() {
                    data = dev_data;
                }
            }
        }
        Ok(Self {
            config: config_home.join("mikra/config.conf"),
            data,
            cache: cache_home.join("mikra"),
        })
    }
}

fn default_data(data: &Path, bundled: Option<&Path>, name: &str) -> PathBuf {
    let path = data.join(name);
    if matches!(path.try_exists(), Ok(false)) {
        if let Some(file) = bundled.map(|dir| dir.join(name)).filter(|p| p.is_file()) {
            return file;
        }
    }
    path
}

impl Config {
    pub fn trigger_for(&self, input: &str) -> Option<&str> {
        self.triggers.get(input.trim()).map(String::as_str)
    }

    pub fn warmup_texts(&self) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        let mut items = Vec::new();
        let mut push = |value: &str| {
            let trimmed = value.trim();
            if !trimmed.is_empty()
                && !trimmed.contains('\0')
                && trimmed.len() <= 1024
                && seen.insert(trimmed.to_owned())
            {
                items.push(trimmed.to_owned());
            }
        };
        for entry in &self.phrase_entries {
            push(&entry.text);
        }
        if let Ok(contents) = fs::read_to_string(&self.phrases) {
            for line in contents.lines() {
                let line = line.trim();
                if !line.starts_with('#') {
                    push(line);
                }
            }
        }
        let mut triggers: Vec<&str> = self.triggers.values().map(String::as_str).collect();
        triggers.sort_unstable();
        for text in triggers {
            push(text);
        }
        items
    }
}

pub(crate) fn update_options(
    config_path: &Path,
    default_config: &str,
    updates: &[(&str, &str)],
) -> Result<(), String> {
    if let Some(parent) = config_path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    let existing = match fs::read_to_string(config_path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => default_config.to_owned(),
        Err(error) => return Err(format!("{}: {error}", config_path.display())),
    };
    let mut current = existing;
    for &(name, value) in updates {
        current = rewrite_option(&current, name, value);
    }
    fs::write(config_path, current).map_err(|error| format!("{}: {error}", config_path.display()))
}

pub(crate) fn rewrite_option(contents: &str, name: &str, value: &str) -> String {
    let mut replaced = false;
    let mut lines: Vec<String> = contents
        .lines()
        .map(|line| {
            let trimmed = line.trim();
            if !trimmed.starts_with('#') {
                if let Some((key, _)) = trimmed.split_once('=') {
                    if key.trim() == name {
                        replaced = true;
                        return format!("{name} = {value}");
                    }
                }
            }
            line.to_owned()
        })
        .collect();
    if !replaced {
        if lines.last().is_some_and(|line| !line.is_empty()) {
            lines.push(String::new());
        }
        lines.push(format!("{name} = {value}"));
    }
    let mut output = lines.join("\n");
    output.push('\n');
    output
}

impl Config {
    pub fn load(paths: &Paths) -> Result<Self, String> {
        Self::parse(paths, &paths.read()?)
    }

    pub fn parse(paths: &Paths, contents: &str) -> Result<Self, String> {
        // Homebrew installs libexec/mikra next to share/mikra. Resolve
        // defaults independently, leaving explicit config paths untouched.
        let bundled = env::current_exe().ok().and_then(|exe| {
            let dir = exe.parent()?;
            if dir.file_name()? != "libexec" {
                return None;
            }
            Some(dir.parent()?.join("share/mikra"))
        });
        let default_path = |name: &str| default_data(&paths.data, bundled.as_deref(), name);
        let mut config = Self {
            hotkey: Key::parse("Ctrl+Alt+Space").unwrap(),
            keys: [
                "Up",
                "Down",
                "Tab",
                "Enter",
                "Escape",
                "Ctrl+Q",
                "F3",
                SETTINGS_DEFAULT,
                "F4",
                "F5",
            ]
            .map(|key| Key::parse(key).unwrap()),
            layout_pair: [crate::suggest::Script::Ru, crate::suggest::Script::En],
            monitor_on_start: false,
            typing_sound: false,
            update_interval_hours: 0,
            width: 580,
            suggestions: MIN_SUGGESTIONS,
            ru: default_path("ru.txt"),
            en: default_path("en.txt"),
            he: None,
            he_required: false,
            phrases: default_path("phrases.txt"),
            phrase_entries: Vec::new(),
            dictionary: None,
            voice: String::new(),
            triggers: Default::default(),
            language: Language::Auto,
            rate: 175,
            robotic: false,
            translate: false,
            cache_mb: 64,
            cache_warmup: false,
            voice_ru: String::new(),
            voice_en: String::new(),
            voice_he: String::new(),
            device: if cfg!(target_os = "macos") {
                "BlackHole 2ch"
            } else {
                "mikra_sink"
            }
            .into(),
        };
        let mut seen = std::collections::HashSet::new();
        let mut phrase_names = std::collections::HashSet::new();
        for (index, line) in contents.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let error =
                |message: &str| format!("{}:{}: {message}", paths.config.display(), index + 1);
            let (key, value) = line
                .split_once('=')
                .ok_or_else(|| error("expected key = value"))?;
            let (key, value) = (key.trim(), value.trim());
            if key != "phrase" && !seen.insert(key) {
                return Err(error(&format!("duplicate option {key:?}")));
            }
            if key.contains('\0') || value.contains('\0') {
                return Err(error("unexpected NUL"));
            }
            if key == "phrase" {
                if value.is_empty() {
                    return Err(error("a phrase must not be empty"));
                }
                config.phrase_entries.push(Phrase {
                    alias: None,
                    text: value.into(),
                });
                continue;
            }
            if let Some(name) = key.strip_prefix("phrase.") {
                let name = name.trim();
                if name.is_empty() || value.is_empty() {
                    return Err(error("a phrase name and its text must both be nonempty"));
                }
                if !phrase_names.insert(name) {
                    return Err(error(&format!("duplicate phrase {name:?}")));
                }
                config.phrase_entries.push(Phrase {
                    alias: Some(name.into()),
                    text: value.into(),
                });
                continue;
            }
            if let Some(trigger) = key.strip_prefix("trigger.") {
                let trigger = trigger.trim();
                if trigger.is_empty() || value.is_empty() {
                    return Err(error("a trigger and its spoken text must both be nonempty"));
                }
                if config
                    .triggers
                    .insert(trigger.into(), value.into())
                    .is_some()
                {
                    return Err(error(&format!("duplicate trigger {trigger:?}")));
                }
                continue;
            }
            let number = |min, max| {
                value
                    .parse::<u32>()
                    .ok()
                    .filter(|n| (min..=max).contains(n))
                    .ok_or_else(|| error(&format!("{key} must be between {min} and {max}")))
            };
            let binding = || Key::parse(value).map_err(|message| error(&message));
            let path = || paths.config.parent().unwrap().join(value);
            match key {
                "hotkey" => config.hotkey = binding()?,
                "up" => config.keys[0] = binding()?,
                "down" => config.keys[1] = binding()?,
                "accept" => config.keys[2] = binding()?,
                "speak" => config.keys[3] = binding()?,
                "close" => config.keys[4] = binding()?,
                "quit" => config.keys[5] = binding()?,
                "settings" if value.is_empty() => {}
                "settings" => config.keys[7] = binding()?,
                "monitor" => config.keys[6] = binding()?,
                "layout_word" => config.keys[8] = binding()?,
                "layout_line" => config.keys[9] = binding()?,
                "layout_pair" => {
                    use crate::suggest::Script::*;
                    config.layout_pair = match value {
                        "ru-en" | "en-ru" => [Ru, En],
                        "ru-he" | "he-ru" => [Ru, He],
                        "en-he" | "he-en" => [En, He],
                        _ => return Err(error("layout_pair must be ru-en, ru-he or en-he")),
                    };
                }
                "monitor_on_start" => {
                    config.monitor_on_start = match value {
                        "true" => true,
                        "false" => false,
                        _ => return Err(error("monitor_on_start must be true or false")),
                    };
                }
                "typing_sound" => {
                    config.typing_sound = match value {
                        "true" => true,
                        "false" => false,
                        _ => return Err(error("typing_sound must be true or false")),
                    };
                }
                "typing_interval_secs" => {
                    number(1, 30)?;
                } // Legacy setting.
                "width" => config.width = number(280, 1200)?,
                "suggestions" => {
                    config.suggestions =
                        (number(1, MAX_SUGGESTIONS as u32)? as usize).max(MIN_SUGGESTIONS)
                }
                "dictionary_ru" | "dictionary_en" | "dictionary_he" | "phrases"
                    if value.is_empty() => {}
                "dictionary_ru" => config.ru = path(),
                "dictionary_en" => config.en = path(),
                "dictionary_he" => {
                    config.he = Some(path());
                    config.he_required = true;
                }
                "phrases" => config.phrases = path(),
                "dictionary" if !value.is_empty() => config.dictionary = Some(path()),
                "dictionary" => {}
                "voice" => config.voice = value.into(),
                "language" => {
                    config.language = match value {
                        "auto" => Language::Auto,
                        "ru" => Language::Ru,
                        "en" => Language::En,
                        "he" => Language::He,
                        code => Language::Extra(
                            crate::languages::PACKS
                                .iter()
                                .copied()
                                .find(|known| *known == code)
                                .ok_or_else(|| {
                                    error("language must be auto, ru, en, he, de, es or fr")
                                })?,
                        ),
                    };
                }
                "rate" => config.rate = number(80, 450)?,
                "robotic" => {
                    config.robotic = match value {
                        "true" => true,
                        "false" => false,
                        _ => return Err(error("robotic must be true or false")),
                    };
                }
                "translate" => {
                    config.translate = match value {
                        "true" => true,
                        "false" => false,
                        _ => return Err(error("translate must be true or false")),
                    };
                }
                "cache_mb" => config.cache_mb = number(0, 2048)?,
                "cache_warmup" => {
                    config.cache_warmup = match value {
                        "true" => true,
                        "false" => false,
                        _ => return Err(error("cache_warmup must be true or false")),
                    };
                }
                "update_interval_hours" => config.update_interval_hours = number(0, 168)?,
                "voice_ru" => config.voice_ru = value.into(),
                "voice_en" => config.voice_en = value.into(),
                "voice_he" => config.voice_he = value.into(),
                "audio_device" if value.is_empty() => {}
                "audio_device" => config.device = value.into(),
                _ => return Err(error(&format!("unknown option {key:?}"))),
            }
        }
        // A v0.2.0 config may map the legacy GUI settings shortcut to the same
        // key the monitor uses; fall back to the current platform default.
        if config.keys[7] == config.keys[6] {
            config.keys[7] = Key::parse(SETTINGS_DEFAULT).unwrap();
        }
        // Do not reject an existing config that already uses F4 or F5.
        for (i, name) in [(8, "layout_word"), (9, "layout_line")] {
            if !seen.contains(name)
                && (config.keys[..i].contains(&config.keys[i])
                    || config.hotkey == config.keys[i]
                    || (i == 8 && seen.contains("layout_line") && config.keys[8] == config.keys[9]))
            {
                config.keys[i] = (1..=12)
                    .map(|n| Key {
                        code: 0xffbd + n,
                        mods: CTRL | SHIFT,
                    })
                    .find(|k| !config.keys.contains(k) && *k != config.hotkey)
                    .unwrap();
            }
        }
        for (index, key) in config.keys.iter().enumerate() {
            if ((cfg!(target_os = "macos") || index >= 8) && *key == config.hotkey)
                || config.keys[..index].contains(key)
            {
                return Err(format!(
                    "{}: keyboard shortcuts must be distinct",
                    paths.config.display()
                ));
            }
        }
        match config.language {
            Language::Extra(code) => {
                config
                    .dictionary
                    .get_or_insert_with(|| paths.language_file(code));
            }
            Language::He => {
                if let Some(custom) = config.dictionary.take() {
                    config.he = Some(custom);
                } else if config.he.is_none() {
                    config.he = Some(paths.language_file("he"));
                }
                config.he_required = true;
            }
            Language::Auto => {
                config.dictionary = None;
                if config.he.is_none() {
                    let installed = paths.language_file("he");
                    if installed.is_file() {
                        config.he = Some(installed);
                    }
                }
            }
            Language::Ru | Language::En => {
                config.dictionary = None;
            }
        }
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_fall_back_per_file() {
        let root = env::temp_dir().join(format!("mikra-share-{}", std::process::id()));
        let user = root.join("user");
        fs::create_dir_all(&user).unwrap();
        fs::write(user.join("ru.txt"), "custom").unwrap();
        for name in ["en.txt", "ru.txt", "phrases.txt"] {
            fs::write(root.join(name), "stock").unwrap();
            let found = default_data(&user, Some(&root), name);
            assert_eq!(
                found,
                if name == "ru.txt" {
                    user.join(name)
                } else {
                    root.join(name)
                }
            );
        }
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn validates_bindings_and_resolves_relative_paths() {
        let paths = Paths {
            config: "/config/mikra/config.conf".into(),
            data: "/share/mikra".into(),
            cache: "/cache/mikra".into(),
        };
        let old = Config::parse(&paths, "monitor = F4\nquit = F5").unwrap();
        assert_ne!(old.keys[6], old.keys[8]);
        assert_ne!(old.keys[5], old.keys[9]);
        let layout = Config::parse(
            &paths,
            "layout_word = Alt+V\nlayout_line = F9\nlayout_pair = en-he",
        )
        .unwrap();
        assert_eq!(layout.keys[8], Key::parse("Alt+V").unwrap());
        assert_eq!(layout.keys[9], Key::parse("F9").unwrap());
        assert!(Config::parse(&paths, "layout_word = F3").is_err());
        assert!(Config::parse(&paths, "layout_pair = unknown").is_err());
        let config = Config::parse(
            &paths,
            "phrases = custom.txt\naccept = Alt+1\nsettings = F3\nrobotic = true\ntranslate = true\ncache_mb = 32\ncache_warmup = true\ntyping_sound = true\ntyping_interval_secs = 5",
        )
        .unwrap();
        assert_eq!(config.phrases, Path::new("/config/mikra/custom.txt"));
        assert!(config.robotic);
        assert!(config.translate);
        assert_eq!(config.cache_mb, 32);
        assert!(config.cache_warmup);
        assert!(config.typing_sound);
        assert_eq!(
            config.keys[2],
            Key {
                code: 49,
                mods: ALT
            }
        );
        assert_eq!(
            Key::parse("Cmd+,").unwrap(),
            Key {
                code: b','.into(),
                mods: SUPER
            }
        );
        for invalid in [
            "width = 10",
            "accept = A",
            "up = Down",
            "rate = 90\nrate = 100",
            "robotic = maybe",
            "translate = yes",
            "cache_mb = 5000",
            "cache_warmup = 1",
            "typing_sound = yes",
            "typing_interval_secs = 0",
            "typing_interval_secs = 31",
            "invalid = true",
        ] {
            assert!(Config::parse(&paths, invalid).is_err(), "{invalid}");
        }
    }
    #[test]
    fn triggers_require_unique_nonempty_pairs_and_match_the_whole_input() {
        let paths = Paths {
            config: "/config/mikra/config.conf".into(),
            data: "/share/mikra".into(),
            cache: "/cache/mikra".into(),
        };
        let config = Config::parse(&paths, "trigger.пауза = Подождите = одну минуту.").unwrap();
        assert_eq!(
            config.trigger_for(" пауза "),
            Some("Подождите = одну минуту.")
        );
        assert_eq!(config.trigger_for("пау"), None);
        assert_eq!(config.trigger_for("пауза сейчас"), None);
        for input in [
            "trigger. = text",
            "trigger.short = ",
            "trigger.short = first\ntrigger. short = another",
            "phrase =",
            "phrase. = text",
            "phrase.short = ",
            "phrase.short = first\nphrase. short = another",
        ] {
            assert!(Config::parse(&paths, input).is_err(), "{input}");
        }
        let with_phrases = Config::parse(
            &paths,
            "phrase = Добрый день!\nphrase.проверка = Секунду, сейчас проверю.\ntrigger.пауза = Добрый день!",
        )
        .unwrap();
        assert_eq!(
            with_phrases.phrase_entries,
            [
                Phrase {
                    alias: None,
                    text: "Добрый день!".into(),
                },
                Phrase {
                    alias: Some("проверка".into()),
                    text: "Секунду, сейчас проверю.".into(),
                },
            ]
        );
        assert_eq!(
            with_phrases.warmup_texts(),
            ["Добрый день!", "Секунду, сейчас проверю."]
        );
    }

    #[test]
    fn configures_hebrew_in_explicit_and_auto_modes() {
        let paths = Paths {
            config: "/config/mikra/config.conf".into(),
            data: "/share/mikra".into(),
            cache: "/cache/mikra".into(),
        };
        let explicit = Config::parse(&paths, "language = he\nvoice_he = Carmit").unwrap();
        assert_eq!(explicit.language, Language::He);
        assert_eq!(
            explicit.he.as_deref(),
            Some(Path::new("/config/mikra/languages/he.txt"))
        );
        assert!(explicit.he_required);
        assert_eq!(explicit.voice_he, "Carmit");

        let custom = Config::parse(&paths, "language = he\ndictionary = custom_he.txt").unwrap();
        assert_eq!(
            custom.he.as_deref(),
            Some(Path::new("/config/mikra/custom_he.txt"))
        );
        assert!(custom.he_required);

        let auto_custom = Config::parse(&paths, "dictionary_he = words_he.txt").unwrap();
        assert_eq!(auto_custom.language, Language::Auto);
        assert_eq!(
            auto_custom.he.as_deref(),
            Some(Path::new("/config/mikra/words_he.txt"))
        );
        assert!(auto_custom.he_required);
    }
}
