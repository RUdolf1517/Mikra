use crate::{
    config::{Config, Paths, EXAMPLE, MAX_SUGGESTIONS, MIN_SUGGESTIONS},
    speech::Speech,
    suggest::Dictionary,
};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    sync::atomic::{AtomicUsize, Ordering},
};

pub const VISIBLE_ROWS: usize = 5;

struct Field {
    key: &'static str,
    default: &'static str,
    value: String,
}

pub struct Settings {
    original: String,
    fields: Vec<Field>,
    pub selected: usize,
}

pub struct Prepared {
    pub contents: String,
    pub config: Config,
    pub dictionary: Dictionary,
    pub speech: Speech,
}

fn assignment(line: &str) -> Option<(&str, &str)> {
    if line.trim_start().starts_with('#') {
        return None;
    }
    let (key, value) = line.split_once('=')?;
    Some((key.trim(), value.trim()))
}

impl Settings {
    pub fn open(paths: &Paths) -> Result<Self, String> {
        let original = paths.read()?;
        let effective = Config::parse(paths, &original)?;
        let fields = EXAMPLE
            .lines()
            .filter_map(assignment)
            .filter(|(key, _)| *key != "hotkey" || cfg!(target_os = "macos"))
            .map(|(key, default)| Field {
                key,
                default,
                value: if key == "suggestions" {
                    effective.suggestions.to_string()
                } else {
                    original
                        .lines()
                        .filter_map(assignment)
                        .find_map(|(name, value)| (name == key).then_some(value))
                        .unwrap_or(default)
                        .into()
                },
            })
            .collect();
        Ok(Self {
            original,
            fields,
            selected: 0,
        })
    }

    pub fn key(&self) -> &str {
        self.fields[self.selected].key
    }

    pub fn value(&self) -> &str {
        &self.fields[self.selected].value
    }

    pub fn edit(&mut self, text: &str) -> bool {
        let value = &mut self.fields[self.selected].value;
        if value == text {
            return false;
        }
        *value = text.to_owned();
        true
    }

    pub fn reset(&mut self) {
        let field = &mut self.fields[self.selected];
        field.value = field.default.into();
    }

    pub fn step(&mut self, forwards: bool) {
        let len = self.fields.len();
        self.selected = (self.selected + if forwards { 1 } else { len - 1 }) % len;
    }

    pub fn rows(&self) -> (Vec<String>, usize) {
        let first = self
            .selected
            .saturating_sub(VISIBLE_ROWS / 2)
            .min(self.fields.len().saturating_sub(VISIBLE_ROWS));
        let rows = self.fields[first..]
            .iter()
            .take(VISIBLE_ROWS)
            .map(|field| {
                let value = if field.value.is_empty() {
                    "Default"
                } else {
                    &field.value
                };
                format!("{} · {value}", field.key.replace('_', " "))
            })
            .collect();
        (rows, self.selected - first)
    }

    pub fn candidate(&self) -> Result<String, String> {
        let mut contents = String::new();
        let mut written = Vec::with_capacity(self.fields.len());
        for field in &self.fields {
            if field.value.contains(['\n', '\r', '\0']) {
                return Err(format!("{} must fit on one line", field.key));
            }
            if field.key == "suggestions"
                && !field
                    .value
                    .trim()
                    .parse::<usize>()
                    .is_ok_and(|n| (MIN_SUGGESTIONS..=MAX_SUGGESTIONS).contains(&n))
            {
                return Err("Suggestions must be between 3 and 9".into());
            }
        }
        for line in self.original.lines() {
            if let Some((key, old)) = assignment(line) {
                if let Some(field) = self.fields.iter().find(|field| field.key == key) {
                    written.push(key);
                    if field.value.trim() != old {
                        contents.push_str(&format!("{key} = {}\n", field.value.trim()));
                        continue;
                    }
                }
            }
            contents.push_str(line);
            contents.push('\n');
        }
        for field in &self.fields {
            if !written.contains(&field.key) && field.value.trim() != field.default {
                contents.push_str(&format!("{} = {}\n", field.key, field.value.trim()));
            }
        }
        Ok(contents)
    }

    pub fn persist(&self, paths: &Paths, contents: &str) -> Result<(), String> {
        if paths.read()? != self.original {
            return Err("The config was changed on disk. Reopen settings before saving.".into());
        }
        if contents == self.original {
            return Ok(());
        }
        let path = match fs::symlink_metadata(&paths.config) {
            Ok(meta) if meta.file_type().is_symlink() => fs::canonicalize(&paths.config)
                .map_err(|error| format!("{}: {error}", paths.config.display()))?,
            Ok(_) => paths.config.clone(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => paths.config.clone(),
            Err(error) => return Err(format!("{}: {error}", paths.config.display())),
        };
        let parent = path.parent().expect("absolute config path");
        static SEQUENCE: AtomicUsize = AtomicUsize::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temporary = parent.join(format!(".mikra-{}-{sequence}.tmp", std::process::id()));
        let persist = || -> io::Result<()> {
            fs::create_dir_all(parent)?;
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&temporary)?;
            let result = (|| {
                file.write_all(contents.as_bytes())?;
                file.sync_all()?;
                fs::rename(&temporary, &path)
            })();
            if result.is_err() {
                let _ = fs::remove_file(&temporary);
            }
            result
        };
        persist().map_err(|error| format!("{}: {error}", path.display()))
    }
}

impl Prepared {
    pub fn load(paths: &Paths, contents: String) -> Result<Self, String> {
        let config = Config::parse(paths, &contents)?;
        let dictionary = Dictionary::load(&config)?;
        let speech = Speech::new(&config);
        speech.validate()?;
        Ok(Self {
            contents,
            config,
            dictionary,
            speech,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_keep_comments_and_migrate_old_suggestion_counts() {
        let root = std::env::temp_dir().join(format!("mikra-settings-test-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let paths = Paths {
            config: root.join("config.conf"),
            data: root.clone(),
        };
        fs::write(&paths.config, "# keep me\nsuggestions = 1\nwidth = 640\n").unwrap();
        let mut settings = Settings::open(&paths).unwrap();
        settings.selected = settings
            .fields
            .iter()
            .position(|item| item.key == "suggestions")
            .unwrap();
        assert_eq!(settings.value(), "3");
        settings.edit("2");
        assert!(settings.candidate().is_err());
        settings.reset();
        let contents = settings.candidate().unwrap();
        assert_eq!(contents, "# keep me\nsuggestions = 3\nwidth = 640\n");
        settings.persist(&paths, &contents).unwrap();
        assert!(settings.persist(&paths, &contents).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
