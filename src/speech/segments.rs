use super::{is_cyrillic, is_hebrew, Language};

// Keep punctuation and numbers with the surrounding words. Never split a
// token such as a URL or an identifier just because its script changes.
pub(super) fn segments(text: &str, language: Language) -> Vec<(Language, &str)> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut offset = 0;
    let mut selected = language;
    let mut length = 0;
    let mut end_sentence = false;
    for word in text.split_inclusive(char::is_whitespace) {
        let size = word.chars().count();
        let script = if language == Language::Auto {
            word.chars().find(|c| c.is_alphabetic()).map(|c| {
                if is_cyrillic(c) {
                    Language::Ru
                } else if is_hebrew(c) {
                    Language::He
                } else {
                    Language::En
                }
            })
        } else {
            Some(language)
        };
        let changed = selected != Language::Auto && script.is_some_and(|s| s != selected);
        if changed || (length >= 45 && end_sentence) || length + size > 160 {
            let prev = text[start..offset].trim();
            if !prev.is_empty() && selected != Language::Auto {
                parts.push((selected, prev));
                start = offset;
                length = 0;
            }
        }
        if let Some(script) = script {
            selected = script;
        }
        let token = word.trim_end();
        if !token.is_empty() {
            end_sentence = token.ends_with(['.', '!', '?', '…']);
        }
        length += size;
        offset += word.len();
    }
    let last = text[start..].trim();
    if !last.is_empty() {
        if selected == Language::Auto {
            selected = Language::En;
        }
        parts.push((selected, last));
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn splits_only_between_words_and_honors_forced_language() {
        let text = "Привет, 42 Mikra! שלום мир.";
        assert_eq!(
            segments(text, Language::Auto),
            vec![
                (Language::Ru, "Привет, 42"),
                (Language::En, "Mikra!"),
                (Language::He, "שלום"),
                (Language::Ru, "мир.")
            ]
        );
        assert_eq!(segments(text, Language::Ru), vec![(Language::Ru, text)]);
        let word = "я".repeat(900);
        assert_eq!(
            segments(&word, Language::Ru),
            vec![(Language::Ru, word.as_str())]
        );
        let long = "Пример текста. ".repeat(100);
        let chunks = segments(&long, Language::Auto);
        assert!(
            chunks.len() > 1
                && chunks
                    .iter()
                    .all(|(l, w)| *l == Language::Ru && w.ends_with('.'))
        );
        assert_eq!(
            chunks
                .into_iter()
                .map(|(_, w)| w)
                .collect::<Vec<_>>()
                .join(" "),
            long.trim()
        );
    }
}
