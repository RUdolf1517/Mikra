use crate::{
    config::{Config, Language, Paths},
    suggest::{is_cyrillic, is_hebrew, Suggestion},
};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command as Process, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

pub const TARGETS: &[(&str, Language, &str)] = &[
    ("ru", Language::Ru, "Russian"),
    ("en", Language::En, "English"),
    ("he", Language::He, "Hebrew"),
    ("de", Language::Extra("de"), "German"),
    ("es", Language::Extra("es"), "Spanish"),
    ("fr", Language::Extra("fr"), "French"),
];

const ENDPOINTS: &[&str] = &[
    "https://translate.googleapis.com/translate_a/single",
    "https://translate.google.com/translate_a/single",
];

const DEBOUNCE: Duration = Duration::from_millis(260);
const MAX_CACHED: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command<'a> {
    None,
    Incomplete {
        typed_code: &'a str,
    },
    InvalidCode {
        code: &'a str,
    },
    Target {
        language: Language,
        body: &'a str,
        body_offset: usize,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lookup {
    Ready(String),
    Pending,
    Failed(String),
}

pub fn language_label(language: Language) -> &'static str {
    match language {
        Language::Ru => "Russian (ru)",
        Language::En => "English (en)",
        Language::He => "Hebrew (he)",
        Language::Extra("de") => "German (de)",
        Language::Extra("es") => "Spanish (es)",
        Language::Extra("fr") => "French (fr)",
        _ => language.code(),
    }
}

pub fn parse_command(input: &str) -> Command<'_> {
    let leading = input.len() - input.trim_start().len();
    let rest = &input[leading..];
    let Some(after_arrow) = rest.strip_prefix('>') else {
        return Command::None;
    };
    let code_end = after_arrow
        .find(char::is_whitespace)
        .unwrap_or(after_arrow.len());
    let raw_code = &after_arrow[..code_end];
    let has_space = code_end < after_arrow.len();
    let lower = raw_code.to_ascii_lowercase();

    if let Some(&(_, language, _)) = TARGETS.iter().find(|&&(code, _, _)| code == lower) {
        let after_code = &after_arrow[code_end..];
        let trimmed_body = after_code.trim_start();
        let body_offset = input.len() - trimmed_body.len();
        return Command::Target {
            language,
            body: trimmed_body,
            body_offset,
        };
    }

    if !has_space
        && (lower.is_empty() || TARGETS.iter().any(|&(code, _, _)| code.starts_with(&lower)))
    {
        return Command::Incomplete {
            typed_code: raw_code,
        };
    }

    Command::InvalidCode { code: raw_code }
}

pub fn prefix_completions(typed_code: &str, limit: usize, full_len: usize) -> Vec<Suggestion> {
    let lower = typed_code.to_ascii_lowercase();
    TARGETS
        .iter()
        .filter(|&&(code, _, _)| code.starts_with(&lower))
        .take(limit)
        .map(|&(code, _, _)| Suggestion {
            text: format!(">{code} "),
            range: 0..full_len,
        })
        .collect()
}

pub fn already_in_target(target: Language, text: &str, config_language: Language) -> bool {
    let mut saw_alpha = false;
    for ch in text.chars().filter(|ch| ch.is_alphabetic()) {
        saw_alpha = true;
        let ok = match target {
            Language::Ru => is_cyrillic(ch),
            Language::He => is_hebrew(ch),
            Language::En => {
                matches!(
                    config_language,
                    Language::Auto | Language::Ru | Language::En | Language::He
                ) && ch.is_ascii_alphabetic()
            }
            Language::Extra(code) => {
                config_language == Language::Extra(code) && !is_cyrillic(ch) && !is_hebrew(ch)
            }
            Language::Auto => true,
        };
        if !ok {
            return false;
        }
    }
    saw_alpha || !text.trim().is_empty()
}

fn google_target_code(language: Language) -> &'static str {
    match language {
        Language::He => "iw",
        other => other.code(),
    }
}

pub fn translate_remote(target: Language, text: &str) -> Result<String, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("Enter text to translate.".into());
    }
    let tl = google_target_code(target);
    let mut last_error = String::from("Translation failed.");
    for base in ENDPOINTS {
        let url = format!("{base}?client=gtx&sl=auto&tl={tl}&dt=t&dj=1&ie=UTF-8&oe=UTF-8");
        match request_endpoint(&url, trimmed) {
            Ok(translated) => return Ok(translated),
            Err(error) => last_error = error,
        }
    }
    Err(last_error)
}

fn request_endpoint(url: &str, text: &str) -> Result<String, String> {
    let mut child = Process::new("curl")
        .args([
            "-q",
            "-fsS",
            "--proto",
            "=https",
            "--connect-timeout",
            "4",
            "--max-time",
            "6",
            "--max-filesize",
            "262144",
            "-A",
            "Mozilla/5.0",
            "--data-urlencode",
            "q@-",
            url,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Translation needs curl: {error}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    }
    let output = child
        .wait_with_output()
        .map_err(|error| format!("Translation failed: {error}"))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        let detail = detail.trim();
        return Err(if detail.is_empty() {
            "Could not reach the translation service.".into()
        } else {
            format!("Translation failed: {detail}")
        });
    }
    let body = String::from_utf8_lossy(&output.stdout);
    parse_dj1_response(&body)
}

pub fn parse_dj1_response(body: &str) -> Result<String, String> {
    if body.contains("/sorry/") || body.contains("unusual traffic") {
        return Err("Translation service is temporarily rate-limited.".into());
    }
    let mut cursor = Json::new(body);
    cursor.skip_ws();
    if !cursor.eat(b'{') {
        return Err("Unexpected translation response.".into());
    }
    let mut output = String::new();
    let mut found_sentences = false;
    loop {
        cursor.skip_ws();
        if cursor.eat(b'}') {
            break;
        }
        let key = cursor
            .parse_string()
            .ok_or("Malformed translation response.")?;
        cursor.skip_ws();
        if !cursor.eat(b':') {
            return Err("Malformed translation response.".into());
        }
        cursor.skip_ws();
        if key == "sentences" {
            found_sentences = true;
            parse_sentences_array(&mut cursor, &mut output)?;
        } else if !cursor.skip_value() {
            return Err("Malformed translation response.".into());
        }
        cursor.skip_ws();
        if !cursor.eat(b',') {
            cursor.skip_ws();
            if cursor.eat(b'}') {
                break;
            }
            return Err("Malformed translation response.".into());
        }
    }
    let trimmed = output.trim();
    if !found_sentences || trimmed.is_empty() {
        return Err("The translation service returned an empty translation.".into());
    }
    if trimmed.contains('\0') {
        return Err("Translation contains an invalid null character.".into());
    }
    Ok(trimmed.to_owned())
}

fn parse_sentences_array(cursor: &mut Json<'_>, output: &mut String) -> Result<(), String> {
    if !cursor.eat(b'[') {
        return Err("Malformed sentences list.".into());
    }
    loop {
        cursor.skip_ws();
        if cursor.eat(b']') {
            return Ok(());
        }
        if !cursor.eat(b'{') {
            return Err("Malformed sentence entry.".into());
        }
        loop {
            cursor.skip_ws();
            if cursor.eat(b'}') {
                break;
            }
            let field = cursor.parse_string().ok_or("Malformed sentence field.")?;
            cursor.skip_ws();
            if !cursor.eat(b':') {
                return Err("Malformed sentence field.".into());
            }
            cursor.skip_ws();
            if field == "trans" {
                if cursor.peek() == Some(b'n') {
                    if !cursor.skip_value() {
                        return Err("Malformed translation value.".into());
                    }
                } else {
                    let piece = cursor
                        .parse_string()
                        .ok_or("Malformed translation string.")?;
                    output.push_str(&piece);
                }
            } else if !cursor.skip_value() {
                return Err("Malformed sentence field.".into());
            }
            cursor.skip_ws();
            if !cursor.eat(b',') {
                cursor.skip_ws();
                if cursor.eat(b'}') {
                    break;
                }
                return Err("Malformed sentence entry.".into());
            }
        }
        cursor.skip_ws();
        if !cursor.eat(b',') {
            cursor.skip_ws();
            if cursor.eat(b']') {
                return Ok(());
            }
            return Err("Malformed sentences list.".into());
        }
    }
}

struct Json<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Json<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(b' ' | b'\t' | b'\r' | b'\n') = self.peek() {
            self.pos += 1;
        }
    }

    fn eat(&mut self, expected: u8) -> bool {
        if self.peek() == Some(expected) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn parse_hex4(&mut self) -> Option<u16> {
        let slice = self.bytes.get(self.pos..self.pos + 4)?;
        let text = std::str::from_utf8(slice).ok()?;
        let value = u16::from_str_radix(text, 16).ok()?;
        self.pos += 4;
        Some(value)
    }

    fn parse_string(&mut self) -> Option<String> {
        if !self.eat(b'"') {
            return None;
        }
        let mut raw = Vec::new();
        while self.pos < self.bytes.len() {
            let byte = self.bytes[self.pos];
            self.pos += 1;
            match byte {
                b'"' => return String::from_utf8(raw).ok(),
                b'\\' => {
                    let esc = *self.bytes.get(self.pos)?;
                    self.pos += 1;
                    match esc {
                        b'"' | b'\\' | b'/' => raw.push(esc),
                        b'b' => raw.push(0x08),
                        b'f' => raw.push(0x0c),
                        b'n' => raw.push(b'\n'),
                        b'r' => raw.push(b'\r'),
                        b't' => raw.push(b'\t'),
                        b'u' => {
                            let first = self.parse_hex4()?;
                            let codepoint = if (0xd800..=0xdbff).contains(&first) {
                                if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                    return None;
                                }
                                self.pos += 2;
                                let second = self.parse_hex4()?;
                                if !(0xdc00..=0xdfff).contains(&second) {
                                    return None;
                                }
                                0x10000
                                    + (((u32::from(first) - 0xd800) << 10)
                                        | (u32::from(second) - 0xdc00))
                            } else {
                                u32::from(first)
                            };
                            let ch = char::from_u32(codepoint)?;
                            let mut buf = [0u8; 4];
                            raw.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                        }
                        _ => return None,
                    }
                }
                other => raw.push(other),
            }
        }
        None
    }

    fn skip_value(&mut self) -> bool {
        self.skip_nested(64)
    }

    fn skip_nested(&mut self, remaining: usize) -> bool {
        if remaining == 0 {
            return false;
        }
        self.skip_ws();
        match self.peek() {
            Some(b'"') => self.parse_string().is_some(),
            Some(b'{') => {
                self.pos += 1;
                loop {
                    self.skip_ws();
                    if self.eat(b'}') {
                        return true;
                    }
                    if self.parse_string().is_none() {
                        return false;
                    }
                    self.skip_ws();
                    if !self.eat(b':') || !self.skip_nested(remaining - 1) {
                        return false;
                    }
                    self.skip_ws();
                    if !self.eat(b',') {
                        self.skip_ws();
                        return self.eat(b'}');
                    }
                }
            }
            Some(b'[') => {
                self.pos += 1;
                loop {
                    self.skip_ws();
                    if self.eat(b']') {
                        return true;
                    }
                    if !self.skip_nested(remaining - 1) {
                        return false;
                    }
                    self.skip_ws();
                    if !self.eat(b',') {
                        self.skip_ws();
                        return self.eat(b']');
                    }
                }
            }
            Some(_) => {
                let start = self.pos;
                while let Some(byte) = self.peek() {
                    if matches!(byte, b',' | b']' | b'}' | b' ' | b'\t' | b'\r' | b'\n') {
                        break;
                    }
                    self.pos += 1;
                }
                self.pos > start
            }
            None => false,
        }
    }
}

struct Inflight {
    target: Language,
    source: String,
    rx: Receiver<Result<String, String>>,
}

struct Queued {
    target: Language,
    source: String,
    due: Instant,
}

pub struct Session {
    entries: Vec<(Language, String, String)>,
    last_error: Option<(Language, String, String)>,
    queued: Option<Queued>,
    inflight: Option<Inflight>,
}

impl Session {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            last_error: None,
            queued: None,
            inflight: None,
        }
    }

    pub fn cached(&self, target: Language, source: &str) -> Option<&str> {
        let trimmed = source.trim();
        self.entries
            .iter()
            .rev()
            .find(|(lang, src, _)| *lang == target && src == trimmed)
            .map(|(_, _, dst)| dst.as_str())
    }

    pub fn is_known_target(&self, target: Language, text: &str) -> bool {
        let trimmed = text.trim();
        self.entries
            .iter()
            .any(|(lang, _, dst)| *lang == target && dst == trimmed)
    }

    fn store(&mut self, target: Language, source: String, translated: String) {
        self.entries
            .retain(|(lang, src, _)| !(*lang == target && *src == source));
        if self.entries.len() >= MAX_CACHED {
            self.entries.remove(0);
        }
        self.entries.push((target, source, translated));
    }

    pub fn lookup(&mut self, target: Language, source: &str) -> Lookup {
        let trimmed = source.trim();
        if let Some(hit) = self.cached(target, trimmed) {
            let owned = hit.to_owned();
            self.queued = None;
            return Lookup::Ready(owned);
        }
        if let Some((err_lang, err_src, message)) = &self.last_error {
            if *err_lang == target && err_src == trimmed {
                self.queued = None;
                return Lookup::Failed(message.clone());
            }
        }
        if self
            .inflight
            .as_ref()
            .is_some_and(|job| job.target == target && job.source == trimmed)
        {
            self.queued = None;
            return Lookup::Pending;
        }
        let same_queued = self
            .queued
            .as_ref()
            .is_some_and(|q| q.target == target && q.source == trimmed);
        if !same_queued {
            self.queued = Some(Queued {
                target,
                source: trimmed.to_owned(),
                due: Instant::now() + DEBOUNCE,
            });
        }
        Lookup::Pending
    }

    pub fn has_queued(&self) -> bool {
        self.queued.is_some()
    }

    pub fn poll(&mut self, visible: bool) -> bool {
        let mut changed = false;
        if let Some(inflight) = &self.inflight {
            let result = match inflight.rx.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("Translation worker stopped.".into()))
                }
            };
            if let Some(result) = result {
                let finished = self.inflight.take().unwrap();
                match result {
                    Ok(translated) => {
                        self.last_error = None;
                        self.store(finished.target, finished.source, translated);
                    }
                    Err(error) => {
                        self.last_error = Some((finished.target, finished.source, error));
                    }
                }
                changed = true;
            }
        }
        if visible && self.inflight.is_none() {
            if let Some(queued) = &self.queued {
                if Instant::now() >= queued.due {
                    let next = self.queued.take().unwrap();
                    let (tx, rx) = mpsc::channel();
                    let target = next.target;
                    let source = next.source.clone();
                    if thread::Builder::new()
                        .name("mikra-translate".into())
                        .spawn(move || {
                            let _ = tx.send(translate_remote(target, &source));
                        })
                        .is_ok()
                    {
                        self.inflight = Some(Inflight {
                            target: next.target,
                            source: next.source,
                            rx,
                        });
                    } else {
                        self.last_error = Some((
                            next.target,
                            next.source,
                            "Could not start the translation worker.".into(),
                        ));
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    pub fn cancel_queued(&mut self) {
        self.queued = None;
    }

    pub fn request_now(&mut self, target: Language, source: &str) {
        self.last_error = None;
        self.lookup(target, source);
        if let Some(queued) = &mut self.queued {
            queued.due = Instant::now();
        }
    }
}

pub fn command(paths: &Paths, default_config: &str, args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        None | Some("status") if args.len() <= 1 => {
            let config = Config::load(paths)?;
            println!(
                "Network translation: {}",
                if config.translate {
                    "enabled (translate = true)"
                } else {
                    "disabled (translate = false)"
                }
            );
            println!("Supported prefixes:  >ru, >en, >he, >de, >es, >fr");
            println!("Offline pass-through: text already in the target language speaks directly.");
            if !config.translate {
                println!("Enable with:         mikra translate enable");
            }
            Ok(())
        }
        Some("enable") if args.len() == 1 => {
            set_translate_option(&paths.config, default_config, true)?;
            println!("Enabled network translation in {}.", paths.config.display());
            println!(
                "Typed >code phrases (such as `>en Привет!`) will be sent over HTTPS for translation."
            );
            Ok(())
        }
        Some("disable") if args.len() == 1 => {
            set_translate_option(&paths.config, default_config, false)?;
            println!(
                "Disabled network translation in {}.",
                paths.config.display()
            );
            Ok(())
        }
        _ => Err("Usage: mikra translate [status | enable | disable]".into()),
    }
}

fn set_translate_option(
    config_path: &Path,
    default_config: &str,
    enabled: bool,
) -> Result<(), String> {
    if let Some(parent) = config_path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    let existing = match fs::read_to_string(config_path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => default_config.to_owned(),
        Err(error) => return Err(format!("{}: {error}", config_path.display())),
    };
    let updated = rewrite_bool_option(&existing, "translate", enabled);
    fs::write(config_path, updated).map_err(|error| format!("{}: {error}", config_path.display()))
}

fn rewrite_bool_option(contents: &str, name: &str, value: bool) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_and_disconnected_requests_do_not_block_retries() {
        let mut session = Session::new();
        session.request_now(Language::En, "Привет");
        assert!(!session.poll(false));
        assert!(session.has_queued());
        assert!(session.inflight.is_none());
        session.cancel_queued();
        assert!(!session.poll(true));
        assert!(session.inflight.is_none());
        let (tx, rx) = mpsc::channel();
        drop(tx);
        session.inflight = Some(Inflight {
            target: Language::En,
            source: "Привет".into(),
            rx,
        });
        assert!(session.poll(true));
        assert!(matches!(
            session.lookup(Language::En, "Привет"),
            Lookup::Failed(_)
        ));
        session.request_now(Language::En, "Привет");
        assert!(session.queued.is_some());
        assert!(session.inflight.is_none());
    }

    #[test]
    fn rejects_invalid_native_strings_and_excessive_json_depth() {
        assert!(parse_dj1_response(r#"{"sentences":[{"trans":"a\u0000b"}]}"#).is_err());
        let nested = format!("{}0{}", "[".repeat(128), "]".repeat(128));
        let body = format!(r#"{{"other":{nested},"sentences":[{{"trans":"ok"}}]}}"#);
        assert!(parse_dj1_response(&body).is_err());
    }

    #[test]
    fn parses_prefix_only_at_start_of_input() {
        assert_eq!(parse_command("Привет > всем"), Command::None);
        assert_eq!(parse_command("2 > 1"), Command::None);
        assert_eq!(parse_command(">"), Command::Incomplete { typed_code: "" });
        assert_eq!(parse_command(">e"), Command::Incomplete { typed_code: "e" });
        assert_eq!(
            parse_command(">ja Привет!"),
            Command::InvalidCode { code: "ja" }
        );
        assert_eq!(
            parse_command("> Привет!"),
            Command::InvalidCode { code: "" }
        );
        assert_eq!(
            parse_command(">en Привет!"),
            Command::Target {
                language: Language::En,
                body: "Привет!",
                body_offset: 4,
            }
        );
        assert_eq!(
            parse_command("  >HE   שלום!"),
            Command::Target {
                language: Language::He,
                body: "שלום!",
                body_offset: 8,
            }
        );
    }

    #[test]
    fn detects_when_text_is_already_in_target_language() {
        assert!(already_in_target(
            Language::En,
            "Hello, everyone!",
            Language::Auto
        ));
        assert!(!already_in_target(Language::En, "Привет!", Language::Auto));
        assert!(!already_in_target(Language::En, "שלום!", Language::Auto));
        assert!(already_in_target(Language::Ru, "Привет!", Language::Auto));
        assert!(!already_in_target(Language::Ru, "Hello!", Language::Auto));
        assert!(already_in_target(Language::He, "שלום!", Language::Auto));
        assert!(!already_in_target(Language::He, "Привет!", Language::Auto));
        assert!(!already_in_target(
            Language::Extra("de"),
            "Hello!",
            Language::Auto
        ));
        assert!(already_in_target(
            Language::Extra("de"),
            "Guten Tag!",
            Language::Extra("de")
        ));
    }

    #[test]
    fn parses_dj1_json_including_escapes_and_multiple_sentences() {
        let sample = r#"{
            "sentences": [
                {"trans": "Hello, \"world\"! ", "orig": "Привет, \"мир\"! trans: [1]", "backend": 10},
                {"trans": "שלום \u05dc\u05db\u05d5\u05dc\u05dd", "orig": "Всем шалом", "backend": 10},
                {"src_translit": "Privet"}
            ],
            "src": "ru"
        }"#;
        assert_eq!(
            parse_dj1_response(sample).unwrap(),
            "Hello, \"world\"! שלום לכולם"
        );
        assert!(parse_dj1_response("{}").is_err());
        assert!(parse_dj1_response("<html>/sorry/index</html>").is_err());
    }

    #[test]
    fn updates_translate_flag_in_config_preserving_comments() {
        let original = "# Header comment\nlanguage = auto\ntranslate = false\nrate = 175\n";
        let enabled = rewrite_bool_option(original, "translate", true);
        assert_eq!(
            enabled,
            "# Header comment\nlanguage = auto\ntranslate = true\nrate = 175\n"
        );
        let appended = rewrite_bool_option("# Comment\nrate = 175\n", "translate", true);
        assert_eq!(appended, "# Comment\nrate = 175\n\ntranslate = true\n");
    }
}
