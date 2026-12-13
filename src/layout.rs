//! Fixed physical key positions, independent of the current desktop keymap.
use crate::suggest::{script_of, Script};
use std::ops::Range;
use Script::{En, He, Ru};

pub type Pair = [Script; 2];

const KEYS: [[char; 33]; 3] = [
    [
        'q', 'w', 'e', 'r', 't', 'y', 'u', 'i', 'o', 'p', '[', ']', 'a', 's', 'd', 'f', 'g', 'h',
        'j', 'k', 'l', ';', '\'', 'z', 'x', 'c', 'v', 'b', 'n', 'm', ',', '.', '`',
    ],
    [
        'й', 'ц', 'у', 'к', 'е', 'н', 'г', 'ш', 'щ', 'з', 'х', 'ъ', 'ф', 'ы', 'в', 'а', 'п', 'р',
        'о', 'л', 'д', 'ж', 'э', 'я', 'ч', 'с', 'м', 'и', 'т', 'ь', 'б', 'ю', 'ё',
    ],
    [
        '/', '\'', 'ק', 'ר', 'א', 'ט', 'ו', 'ן', 'ם', 'פ', ']', '[', 'ש', 'ד', 'ג', 'כ', 'ע', 'י',
        'ח', 'ל', 'ך', 'ף', ',', 'ז', 'ס', 'ב', 'ה', 'נ', 'מ', 'צ', 'ת', 'ץ', ';',
    ],
];

fn keys(layout: Script) -> &'static [char; 33] {
    &KEYS[match layout {
        En => 0,
        Ru => 1,
        He => 2,
    }]
}

pub fn alternatives(source: Script) -> Pair {
    match source {
        En => [Ru, He],
        Ru => [En, He],
        He => [En, Ru],
    }
}

pub fn convert(c: char, from: Script, to: Script) -> char {
    let lower = c.to_lowercase().next().unwrap_or(c);
    let Some(i) = keys(from).iter().position(|&v| v == lower) else {
        return c;
    };
    let mapped = keys(to)[i];
    if c.is_uppercase() {
        mapped.to_uppercase().next().unwrap_or(mapped)
    } else {
        mapped
    }
}

// A prefix belongs to the command language, never to the keyboard layout.
fn body_start(text: &str) -> usize {
    let rest = text.trim_start();
    if rest.starts_with('>') {
        text.len() - rest.len() + rest.find(char::is_whitespace).unwrap_or(rest.len())
    } else {
        0
    }
}
fn token(c: char) -> bool {
    c.is_alphabetic() || matches!(c, '\u{0591}'..='\u{05c7}')
}
// Include physical punctuation keys inside a word (cgfcb,j → спасибо).
// Delimiters, including a comma or period at the end, are kept as typed.
pub fn internal_key(text: &str, i: usize, c: char) -> bool {
    matches!(c, ',' | '.' | ';' | '\'' | '[' | ']' | '`')
        && text[..i].ends_with(|ch: char| ch.is_ascii_alphabetic())
        && text[i + 1..].starts_with(|ch: char| ch.is_ascii_alphabetic())
}

pub fn word_range(text: &str, caret: usize) -> Range<usize> {
    let right = text[caret..]
        .char_indices()
        .take_while(|&(idx, c)| token(c) || internal_key(text, caret + idx, c))
        .last()
        .map_or(caret, |(idx, c)| caret + idx + c.len_utf8());
    let end = text[..right].trim_end_matches(|c| !token(c)).len();
    let start = text[..end]
        .char_indices()
        .rev()
        .take_while(|&(idx, c)| token(c) || internal_key(text, idx, c))
        .last()
        .map_or(end, |(idx, _)| idx);
    start..end
}

pub fn switch(text: &str, caret: usize, whole: bool, pair: Pair) -> Option<(String, usize)> {
    let body = body_start(text);
    if !whole && caret < body {
        return None;
    }
    let range = if whole {
        body..text.len()
    } else {
        let r = word_range(&text[body..], caret - body);
        body + r.start..body + r.end
    };
    let chunk = &text[range.clone()];
    if !chunk.chars().any(token) {
        return None;
    }
    let mut output = String::with_capacity(text.len());
    output.push_str(&text[..range.start]);
    let mut new_caret = caret;
    for (i, c) in chunk.char_indices() {
        let mapped = if token(c) || internal_key(chunk, i, c) {
            let mut buf = [0; 4];
            let from = script_of(c.encode_utf8(&mut buf));
            let to = if from == pair[0] {
                pair[1]
            } else if from == pair[1] {
                pair[0]
            } else {
                from
            };
            if from == to {
                c
            } else {
                convert(c, from, to)
            }
        } else {
            c
        };
        if range.start + i < caret {
            new_caret = new_caret - c.len_utf8() + mapped.len_utf8()
        }
        output.push(mapped);
    }
    output.push_str(&text[range.end..]);
    (output != text).then_some((output, new_caret))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_prefix_punctuation_and_cursor() {
        let text = "  >en Ghbdtn, vbh! 🎵";
        let pos = "  >en Gh".len();
        assert_eq!(
            switch(text, pos, false, [Ru, En]),
            Some(("  >en Привет, vbh! 🎵".into(), "  >en Пр".len()))
        );
        let (changed, caret) = switch(text, pos, true, [Ru, En]).unwrap();
        assert_eq!(changed, "  >en Привет, мир! 🎵");
        assert_eq!(
            switch(&changed, caret, true, [Ru, En]),
            Some((text.into(), pos))
        );
        assert!(switch(text, 3, false, [Ru, En]).is_none());
        assert_eq!(
            switch(text, text.len(), false, [Ru, En]).unwrap().0,
            "  >en Ghbdtn, мир! 🎵"
        );
    }
    #[test]
    fn punctuation_inside_and_around_a_word() {
        let text = "OK, cgfcb,j...";
        let (changed, pos) = switch(text, text.len(), false, [Ru, En]).unwrap();
        assert_eq!(changed, "OK, спасибо...");
        assert_eq!(pos, changed.len());
    }
    #[test]
    fn hebrew_keys() {
        assert_eq!(
            switch("akuo!", 5, true, [En, He]),
            Some(("שלום!".into(), 9))
        );
        assert_eq!(switch("שלום", 8, true, [Ru, He]), Some(("флгщ".into(), 8)));
    }
}
