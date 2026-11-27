use crate::config::Config;
use std::{collections::HashSet, fs, ops::Range, path::Path};

struct Entry {
    text: String,
    key: String,
}

pub struct Dictionary {
    ru: Vec<Entry>,
    en: Vec<Entry>,
    phrases: Vec<Entry>,
}

pub struct Suggestion {
    pub text: String,
    pub range: Range<usize>,
}

fn normalize(text: &str) -> String {
    text.to_lowercase().replace('ё', "е")
}

fn is_word(character: char) -> bool {
    character.is_alphabetic() || matches!(character, '\'' | '’')
}

pub fn is_cyrillic(character: char) -> bool {
    matches!(character, '\u{0400}'..='\u{052f}')
}

fn list(lines: &str, words: bool) -> Vec<Entry> {
    let mut seen = HashSet::new();
    lines
        .lines()
        .map(str::trim)
        .filter_map(|line| {
            if line.is_empty()
                || line.starts_with('#')
                || line.contains('\0')
                || (words && !line.chars().all(is_word))
            {
                return None;
            }
            let key = normalize(line);
            seen.insert(key.clone()).then(|| Entry {
                text: line.into(),
                key,
            })
        })
        .collect()
}

impl Dictionary {
    pub fn load(config: &Config) -> Result<Self, String> {
        let read = |path: &Path, words| {
            fs::read_to_string(path)
                .map(|contents| list(&contents, words))
                .map_err(|error| format!("{}: {error}", path.display()))
        };
        Ok(Self {
            ru: read(&config.ru, true)?,
            en: read(&config.en, true)?,
            phrases: read(&config.phrases, false)?,
        })
    }

    pub fn suggest(&self, text: &str, caret: usize, limit: usize) -> Vec<Suggestion> {
        let mut matches = Vec::with_capacity(limit);
        let phrase_prefix = normalize(text.trim_start());
        if !phrase_prefix.is_empty() {
            for entry in &self.phrases {
                if entry.key.starts_with(&phrase_prefix) && entry.key != phrase_prefix {
                    matches.push(Suggestion {
                        text: entry.text.clone(),
                        range: 0..text.len(),
                    });
                    if matches.len() == limit {
                        return matches;
                    }
                }
            }
        }
        let start = text[..caret]
            .char_indices()
            .rev()
            .find(|&(_, character)| !is_word(character))
            .map_or(0, |(index, character)| index + character.len_utf8());
        if start == caret {
            return matches;
        }
        let end = text[caret..]
            .find(|character: char| !is_word(character))
            .map_or(text.len(), |offset| caret + offset);
        let prefix = normalize(&text[start..caret]);
        let current = normalize(&text[start..end]);
        let words = if prefix.chars().any(is_cyrillic) {
            &self.ru
        } else {
            &self.en
        };
        for entry in words {
            if entry.key.starts_with(&prefix)
                && entry.key != current
                && !matches
                    .iter()
                    .any(|item| normalize(&item.text) == entry.key)
            {
                let mut completion = entry.text.clone();
                if text[start..caret].starts_with(char::is_uppercase) {
                    let first = completion.chars().next().unwrap();
                    completion.replace_range(..first.len_utf8(), &first.to_uppercase().to_string());
                }
                matches.push(Suggestion {
                    text: completion,
                    range: start..end,
                });
                if matches.len() == limit {
                    break;
                }
            }
        }
        matches
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_phrases_first_and_deduplicates_words() {
        let dictionary = Dictionary {
            ru: list("добрый\nДобрый\nдоброго\n", true),
            en: vec![],
            phrases: list("Добрый день!\nдобрый день!\n", false),
        };
        let result = dictionary.suggest("Доб", "Доб".len(), 3);
        assert_eq!(
            result
                .iter()
                .map(|item| item.text.as_str())
                .collect::<Vec<_>>(),
            ["Добрый день!", "Добрый", "Доброго"]
        );
    }

    #[test]
    fn replaces_whole_word_around_utf8_caret() {
        let dictionary = Dictionary {
            ru: list("добрый", true),
            en: vec![],
            phrases: vec![],
        };
        let mut text = String::from("Очень дохлый пример");
        let mut items = dictionary.suggest(&text, "Очень до".len(), 1);
        let item = items.pop().unwrap();
        text.replace_range(item.range, &item.text);
        assert_eq!(text, "Очень добрый пример");
    }
}
