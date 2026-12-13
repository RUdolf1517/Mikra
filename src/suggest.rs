use crate::config::{Config, Language, Phrase};
use std::{collections::HashSet, fs, ops::Range, path::Path};

struct Entry {
    text: String,
    key: String,
    alias: Option<String>,
}

pub struct Dictionary {
    ru: Vec<Entry>,
    en: Vec<Entry>,
    he: Vec<Entry>,
    phrases: Vec<Entry>,
    extra: Option<Vec<Entry>>,
}

pub struct Suggestion {
    pub text: String,
    pub range: Range<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Script {
    Ru,
    En,
    He,
}

fn normalize(text: &str) -> String {
    text.chars()
        .filter(|character| !matches!(character, '\u{0591}'..='\u{05c7}'))
        .flat_map(char::to_lowercase)
        .map(|character| match character {
            'ё' => 'е',
            '’' | '\u{05f3}' => '\'',
            other => other,
        })
        .collect()
}

fn is_word(character: char) -> bool {
    character.is_alphabetic()
        || matches!(
            character,
            '\'' | '’' | '\u{05f3}' | '\u{05f4}' | '\u{0591}'..='\u{05c7}'
        )
}

pub fn is_cyrillic(character: char) -> bool {
    matches!(character, '\u{0400}'..='\u{052f}')
}

pub fn is_hebrew(character: char) -> bool {
    matches!(character, '\u{0590}'..='\u{05ff}' | '\u{fb1d}'..='\u{fb4f}')
}

pub fn script_of(text: &str) -> Script {
    if text.chars().any(is_hebrew) {
        Script::He
    } else if text.chars().any(is_cyrillic) {
        Script::Ru
    } else {
        Script::En
    }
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
                alias: None,
            })
        })
        .collect()
}

fn merge_phrases(inline: &[Phrase], file_entries: Vec<Entry>) -> Vec<Entry> {
    let mut result = Vec::with_capacity(inline.len() + file_entries.len());
    let mut seen = HashSet::new();
    for item in inline {
        let text = item.text.trim();
        if text.is_empty() {
            continue;
        }
        let key = normalize(text);
        let alias = item.alias.as_deref().map(normalize);
        seen.insert(key.clone());
        result.push(Entry {
            text: text.into(),
            key,
            alias,
        });
    }
    for entry in file_entries {
        if seen.insert(entry.key.clone()) {
            result.push(entry);
        }
    }
    result
}

impl Dictionary {
    pub fn load(config: &Config) -> Result<Self, String> {
        let read = |path: &Path, words| {
            fs::read_to_string(path)
                .map(|contents| list(&contents, words))
                .map_err(|error| format!("{}: {error}", path.display()))
        };
        let he = match &config.he {
            Some(path) if config.he_required => read(path, true).map_err(|error| {
                format!(
                    "{error}. Install the dictionary with mikra languages install he or set dictionary_he."
                )
            })?,
            Some(path) => read(path, true).unwrap_or_default(),
            None => Vec::new(),
        };
        Ok(Self {
            ru: read(&config.ru, true)?,
            en: read(&config.en, true)?,
            he,
            phrases: merge_phrases(&config.phrase_entries, read(&config.phrases, false)?),
            extra: config
                .dictionary
                .as_ref()
                .map(|path| {
                    read(path, true).map_err(|error| {
                        format!(
                            "{error}. Install the dictionary with mikra languages install {} or set dictionary.",
                            config.language.code()
                        )
                    })
                })
                .transpose()?,
        })
    }

    pub fn options(
        &self,
        text: &str,
        caret: usize,
        limit: usize,
        language: Language,
    ) -> Vec<Suggestion> {
        let mut options = self.suggest(text, caret, limit);
        if options.len() == limit {
            return options;
        }

        if let Some((range, typed)) = word_at(text, caret) {
            let prefix = normalize(typed);
            let chars: Vec<_> = prefix.chars().take(33).collect();
            if (3..=32).contains(&chars.len()) {
                let current = normalize(&text[range.clone()]);
                for entry in self.words(&prefix) {
                    if entry.key != current && close_prefix(&chars, &entry.key) {
                        let completion = case_like(&entry.text, typed);
                        if !options
                            .iter()
                            .any(|item| normalize(&item.text) == entry.key)
                        {
                            options.push(Suggestion {
                                text: completion,
                                range: range.clone(),
                            });
                            if options.len() == limit {
                                return options;
                            }
                        }
                    }
                }
            }
        }

        let sentence = text
            .trim_end()
            .trim_end_matches(['.', '?', '!', '…', ':', '—', ';'])
            .trim_end();
        if !sentence.trim().is_empty() {
            for ending in [".", "?", "!", "…", "?!", "!?", ":", " —", ";", "!!"] {
                push_option(&mut options, format!("{sentence}{ending}"), text);
                if options.len() == limit {
                    return options;
                }
            }
        }

        if let Some(extra) = &self.extra {
            let samples = match language.code() {
                "de" => [
                    "Hallo!",
                    "Guten Tag!",
                    "Einen Moment.",
                    "Danke!",
                    "Ja.",
                    "Nein.",
                    "Ich höre Sie.",
                    "Bitte wiederholen.",
                    "Bis später!",
                ],
                "es" => [
                    "¡Hola!",
                    "¡Buenos días!",
                    "Un momento.",
                    "¡Gracias!",
                    "Sí.",
                    "No.",
                    "Te oigo.",
                    "Repite, por favor.",
                    "¡Hasta luego!",
                ],
                _ => [
                    "Bonjour !",
                    "Bonsoir !",
                    "Un instant.",
                    "Merci !",
                    "Oui.",
                    "Non.",
                    "Je vous entends.",
                    "Pouvez-vous répéter ?",
                    "À bientôt !",
                ],
            };
            for phrase in extra.iter().map(|entry| entry.text.as_str()).chain(samples) {
                push_option(&mut options, phrase.to_owned(), text);
                if options.len() == limit {
                    break;
                }
            }
            return options;
        }
        let script = match language {
            Language::Ru => Script::Ru,
            Language::En | Language::Extra(_) => Script::En,
            Language::He => Script::He,
            Language::Auto => {
                if text.chars().any(is_hebrew) {
                    Script::He
                } else if !text.chars().any(char::is_alphabetic) || text.chars().any(is_cyrillic) {
                    Script::Ru
                } else {
                    Script::En
                }
            }
        };
        let samples = match script {
            Script::Ru => [
                "Привет!",
                "Добрый день!",
                "Минуту, пожалуйста.",
                "Спасибо!",
                "Да.",
                "Нет.",
                "Я вас слышу.",
                "Повторите, пожалуйста.",
                "До встречи!",
            ],
            Script::En => [
                "Hello!",
                "Good afternoon!",
                "One moment, please.",
                "Thank you!",
                "Yes.",
                "No.",
                "I can hear you.",
                "Could you repeat that?",
                "See you later!",
            ],
            Script::He => [
                "שלום!",
                "בוקר טוב!",
                "רגע אחד, בבקשה.",
                "תודה!",
                "כן.",
                "לא.",
                "אני שומע אותך.",
                "אפשר לחזור על זה?",
                "להתראות!",
            ],
        };
        for phrase in self
            .phrases
            .iter()
            .filter(|phrase| script_of(&phrase.text) == script)
            .map(|phrase| phrase.text.as_str())
            .chain(samples)
        {
            push_option(&mut options, phrase.to_owned(), text);
            if options.len() == limit {
                break;
            }
        }
        options
    }

    pub fn suggest(&self, text: &str, caret: usize, limit: usize) -> Vec<Suggestion> {
        let mut matches: Vec<Suggestion> = Vec::with_capacity(limit);
        let phrase_prefix = normalize(text.trim_start());
        if !phrase_prefix.is_empty() {
            for entry in &self.phrases {
                let by_text = entry.key.starts_with(&phrase_prefix);
                let by_alias = entry
                    .alias
                    .as_ref()
                    .is_some_and(|alias| alias.starts_with(&phrase_prefix));
                if (by_text || by_alias)
                    && entry.key != phrase_prefix
                    && !matches
                        .iter()
                        .any(|item| normalize(&item.text) == entry.key)
                {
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
        let Some((range, typed)) = word_at(text, caret) else {
            return matches;
        };
        // A punctuation key may be a letter in another layout. Only consume
        // the wider span if the complete remapped word is in the dictionary.
        if self.extra.is_none()
            && range.start > 0
            && text.as_bytes()[range.start - 1].is_ascii_punctuation()
        {
            let extended = crate::layout::word_range(text, caret);
            if extended.start < range.start && extended.end == caret && extended.len() <= 64 {
                let before = matches.len();
                self.layout_match(&text[extended.clone()], extended, &mut matches, limit, true);
                if matches.len() > before {
                    return matches;
                }
            }
        }
        let prefix = normalize(typed);
        let current = normalize(&text[range.clone()]);
        let mut direct = false;
        for entry in self.words(&prefix) {
            let starts = entry.key.starts_with(&prefix);
            direct |= starts;
            if starts
                && entry.key != current
                && !matches
                    .iter()
                    .any(|item| normalize(&item.text) == entry.key)
            {
                matches.push(Suggestion {
                    text: case_like(&entry.text, typed),
                    range: range.clone(),
                });
                if matches.len() == limit {
                    break;
                }
            }
        }
        if !direct && self.extra.is_none() && matches.len() < limit && typed.len() <= 64 {
            self.layout_match(typed, range, &mut matches, limit, false);
        }
        matches
    }

    fn layout_match(
        &self,
        typed: &str,
        range: Range<usize>,
        matches: &mut Vec<Suggestion>,
        limit: usize,
        exact_only: bool,
    ) {
        use crate::layout::{alternatives, convert};
        let source = script_of(typed);
        let mut hits = [None, None];
        for (hit, target) in hits.iter_mut().zip(alternatives(source)) {
            let words = match target {
                Script::En => &self.en,
                Script::Ru => &self.ru,
                Script::He => &self.he,
            };
            if words.is_empty() {
                continue;
            }
            // A bounded stack buffer avoids copying dictionaries or allocating for misses.
            let mut buf = [0u8; 128];
            let mut n = 0;
            for c in typed.chars() {
                let mapped = convert(c, source, target);
                let mut key = mapped.to_lowercase().next().unwrap_or(mapped);
                if key == 'ё' {
                    key = 'е'
                }
                n += key.encode_utf8(&mut buf[n..]).len();
            }
            let Ok(key) = std::str::from_utf8(&buf[..n]) else {
                continue;
            };
            for entry in words {
                if entry.key == key {
                    *hit = Some((true, entry));
                    break;
                }
                if !exact_only && hit.is_none() && entry.key.starts_with(key) {
                    *hit = Some((false, entry))
                }
            }
        }
        for exact in [true, false] {
            for (is_exact, entry) in hits.iter().flatten() {
                if *is_exact != exact || matches.iter().any(|item| item.text == entry.text) {
                    continue;
                }
                let text = if typed.chars().all(char::is_uppercase) {
                    entry.text.to_uppercase()
                } else {
                    case_like(&entry.text, typed)
                };
                matches.push(Suggestion {
                    text,
                    range: range.clone(),
                });
                if matches.len() == limit {
                    return;
                }
            }
        }
    }

    fn words(&self, prefix: &str) -> &[Entry] {
        if let Some(extra) = &self.extra {
            return extra;
        }
        if prefix.chars().any(is_hebrew) {
            &self.he
        } else if prefix.chars().any(is_cyrillic) {
            &self.ru
        } else {
            &self.en
        }
    }
}

fn word_at(text: &str, caret: usize) -> Option<(Range<usize>, &str)> {
    let start = text[..caret]
        .char_indices()
        .rev()
        .find(|&(_, character)| !is_word(character))
        .map_or(0, |(index, character)| index + character.len_utf8());
    if start == caret {
        return None;
    }
    let end = text[caret..]
        .find(|character: char| !is_word(character))
        .map_or(text.len(), |offset| caret + offset);
    Some((start..end, &text[start..caret]))
}

fn case_like(word: &str, typed: &str) -> String {
    let mut completion = word.to_owned();
    if typed.starts_with(char::is_uppercase) {
        let first = completion.chars().next().unwrap();
        completion.replace_range(..first.len_utf8(), &first.to_uppercase().to_string());
    }
    completion
}

fn close_prefix(typed: &[char], word: &str) -> bool {
    fn prefix(mut left: impl Iterator<Item = char>, mut right: impl Iterator<Item = char>) -> bool {
        left.all(|character| right.next() == Some(character))
    }

    let mut remaining = typed.iter().copied().peekable();
    let mut candidate = word.chars().peekable();
    while remaining.peek().is_some() && remaining.peek() == candidate.peek() {
        remaining.next();
        candidate.next();
    }
    if remaining.peek().is_none() {
        return false;
    }

    if prefix(remaining.clone().skip(1), candidate.clone())
        || prefix(remaining.clone(), candidate.clone().skip(1))
        || (candidate.peek().is_some()
            && prefix(remaining.clone().skip(1), candidate.clone().skip(1)))
    {
        return true;
    }
    match (
        remaining.next(),
        remaining.next(),
        candidate.next(),
        candidate.next(),
    ) {
        (Some(a), Some(b), Some(c), Some(d)) if a == d && b == c => prefix(remaining, candidate),
        _ => false,
    }
}

fn push_option(options: &mut Vec<Suggestion>, value: String, text: &str) {
    let normalized = normalize(&value);
    if normalized != normalize(text)
        && !options
            .iter()
            .any(|item| normalize(&item.text) == normalized)
    {
        options.push(Suggestion {
            text: value,
            range: 0..text.len(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_layout_misses_only() {
        let mut dict = Dictionary {
            ru: list("приветствие\nпривет\nспасибо", true),
            en: list("hello", true),
            he: list("שלום", true),
            phrases: vec![],
            extra: None,
        };
        for (input, expected) in [
            ("ghbdtn", "привет"),
            ("Ghbdtn", "Привет"),
            ("руддщ", "hello"),
            ("akuo", "שלום"),
        ] {
            assert_eq!(dict.suggest(input, input.len(), 3)[0].text, expected);
        }
        let items = dict.suggest("cgfcb,j!", 7, 3);
        assert_eq!(items[0].range, 0..7);
        assert_eq!(items[0].text, "спасибо");
        dict.en = list("ghbdtna", true);
        assert_eq!(dict.suggest("ghbdtn", 6, 3)[0].text, "ghbdtna");
        dict.en = list("ghbdtn", true);
        assert!(dict.suggest("ghbdtn", 6, 3).is_empty());
    }
    #[test]
    fn ranks_phrases_first_and_deduplicates_words() {
        let dictionary = Dictionary {
            extra: None,
            ru: list("добрый\nДобрый\nдоброго\n", true),
            en: vec![],
            he: vec![],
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
            extra: None,
            ru: list("добрый", true),
            en: vec![],
            he: vec![],
            phrases: vec![],
        };
        let mut text = String::from("Очень дохлый пример");
        let mut items = dictionary.suggest(&text, "Очень до".len(), 1);
        let item = items.pop().unwrap();
        text.replace_range(item.range, &item.text);
        assert_eq!(text, "Очень добрый пример");
    }

    #[test]
    fn options_fill_the_requested_count_for_empty_and_unknown_input() {
        let dictionary = Dictionary {
            extra: None,
            ru: vec![],
            en: list("help", true),
            he: vec![],
            phrases: list("Привет!\nHello!\n", false),
        };
        for (text, limit) in [("", 3), ("hel", 3), ("НезнакомоеСлово", 9), (".", 9)]
        {
            let choices = dictionary.options(text, text.len(), limit, Language::Auto);
            let distinct = choices
                .iter()
                .map(|option| &option.text)
                .collect::<HashSet<_>>();
            assert_eq!(distinct.len(), limit);
            assert_eq!(choices.len(), limit);
        }
        let choices = dictionary.options("hel", 3, 3, Language::Auto);
        assert_eq!(choices[0].text, "Hello!");
        assert_eq!(choices[1].text, "help");
        let typo = dictionary.options("hepl", 4, 3, Language::Auto);
        assert_eq!(typo[0].text, "help");
    }

    #[test]
    fn inline_phrases_prioritize_and_match_aliases() {
        let inline = [
            Phrase {
                alias: Some("проверка".into()),
                text: "Секунду, сейчас проверю.".into(),
            },
            Phrase {
                alias: None,
                text: "Добрый день, коллеги!".into(),
            },
        ];
        let dictionary = Dictionary {
            extra: None,
            ru: vec![],
            en: vec![],
            he: vec![],
            phrases: merge_phrases(&inline, list("Добрый день!\n", false)),
        };
        let empty = dictionary.options("", 0, 3, Language::Auto);
        assert_eq!(empty[0].text, "Секунду, сейчас проверю.");
        assert_eq!(empty[1].text, "Добрый день, коллеги!");
        assert_eq!(empty[2].text, "Добрый день!");

        let by_alias = dictionary.suggest("пров", "пров".len(), 3);
        assert_eq!(by_alias[0].text, "Секунду, сейчас проверю.");
        let full_alias = dictionary.suggest("проверка", "проверка".len(), 3);
        assert_eq!(full_alias[0].text, "Секунду, сейчас проверю.");
    }

    #[test]
    fn completes_hebrew_words_niqqud_geresh_and_phrases() {
        let dictionary = Dictionary {
            extra: None,
            ru: list("привет", true),
            en: list("hello", true),
            he: list("שלום\nשלוש\nצ׳אט\nצה״ל\nכֵּן\n", true),
            phrases: list("Добрый день!\nHello!\nשָׁלוֹם לכולם!\n", false),
        };
        let auto_he = dictionary.options("של", "של".len(), 3, Language::Auto);
        assert_eq!(auto_he[0].text, "שָׁלוֹם לכולם!");
        assert_eq!(auto_he[1].text, "שלום");
        assert_eq!(auto_he[2].text, "שלוש");

        let geresh = dictionary.suggest("צ'א", "צ'א".len(), 3);
        assert_eq!(geresh[0].text, "צ׳אט");

        let gershayim = dictionary.suggest("צה״", "צה״".len(), 3);
        assert_eq!(gershayim[0].text, "צה״ל");

        let niqqud = dictionary.suggest("כ", "כ".len(), 3);
        assert_eq!(niqqud[0].text, "כֵּן");

        let empty_he = dictionary.options("", 0, 3, Language::He);
        assert_eq!(empty_he[0].text, "שָׁלוֹם לכולם!");
        assert_eq!(empty_he[1].text, "שלום!");
        assert_eq!(empty_he[2].text, "בוקר טוב!");
    }
}
