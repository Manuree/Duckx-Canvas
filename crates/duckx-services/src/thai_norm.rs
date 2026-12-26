//! Canonical normalizer for Thai OCR output.
//!
//! Ported from OpenThai 2.2's `runtime/thai_norm.py` (Apache-2.0, iApp Technology):
//! - Maps legacy Thai PUA glyph variants (`U+F700..=U+F71A`) to standard Thai code points.
//! - Drops zero-width/format characters and converts NBSP (`U+00A0`) to ASCII space.
//! - Orders Thai combining marks deterministically (vowel -> tone/thanthakhat/yamakkan -> nikhahit)
//!   and collapses repeated identical marks.
//! - Composes sara am (`[่-๋]?ํ[่-๋]?า` -> `<tones>ำ`) in either typed order.
//! - Collapses `เเ` -> `แ` and `ำำ` -> `ำ`.
//! - Unifies line endings, collapses horizontal whitespace runs, and trims lines.

/// Maps a legacy Thai Private Use Area glyph variant (`U+F700..=U+F71A`) to standard Thai.
fn map_thai_pua(ch: char) -> char {
    match ch as u32 {
        0xF700 => '\u{0E10}',
        0xF701 => '\u{0E34}',
        0xF702 => '\u{0E35}',
        0xF703 => '\u{0E36}',
        0xF704 => '\u{0E37}',
        0xF705 => '\u{0E48}',
        0xF706 => '\u{0E49}',
        0xF707 => '\u{0E4A}',
        0xF708 => '\u{0E4B}',
        0xF709 => '\u{0E4C}',
        0xF70A => '\u{0E48}',
        0xF70B => '\u{0E49}',
        0xF70C => '\u{0E4A}',
        0xF70D => '\u{0E4B}',
        0xF70E => '\u{0E4C}',
        0xF70F => '\u{0E0D}',
        0xF710 => '\u{0E31}',
        0xF711 => '\u{0E4D}',
        0xF712 => '\u{0E47}',
        0xF713 => '\u{0E48}',
        0xF714 => '\u{0E49}',
        0xF715 => '\u{0E4A}',
        0xF716 => '\u{0E4B}',
        0xF717 => '\u{0E4C}',
        0xF718 => '\u{0E38}',
        0xF719 => '\u{0E39}',
        0xF71A => '\u{0E3A}',
        _ => ch,
    }
}

fn is_dropped_format(ch: char) -> bool {
    matches!(
        ch,
        '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{2060}' | '\u{00AD}' | '\u{FEFF}'
    )
}

fn mark_rank(ch: char) -> Option<u8> {
    match ch {
        // Vowel marks
        '\u{0E31}' | '\u{0E34}' | '\u{0E35}' | '\u{0E36}' | '\u{0E37}' | '\u{0E38}'
        | '\u{0E39}' | '\u{0E3A}' | '\u{0E47}' => Some(0),
        // Tone marks, thanthakhat, yamakkan
        '\u{0E48}' | '\u{0E49}' | '\u{0E4A}' | '\u{0E4B}' | '\u{0E4C}' | '\u{0E4E}' => Some(1),
        // Nikhahit
        '\u{0E4D}' => Some(2),
        _ => None,
    }
}

fn is_tone_mark(ch: char) -> bool {
    matches!(ch, '\u{0E48}'..='\u{0E4B}')
}

fn flush_mark_run(run: &mut Vec<char>, out: &mut String) {
    if run.len() >= 2 {
        run.sort_by_key(|&c| mark_rank(c).unwrap_or(9));
        let mut prev: Option<char> = None;
        for &c in run.iter() {
            if prev != Some(c) {
                out.push(c);
                prev = Some(c);
            }
        }
    } else if let Some(&c) = run.first() {
        out.push(c);
    }
    run.clear();
}

fn compose_sara_am(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        // Match: ([่-๋]?)ํ([่-๋]?)า -> <t1><t2>ำ
        if i + 3 < chars.len()
            && is_tone_mark(chars[i])
            && chars[i + 1] == '\u{0E4D}'
            && is_tone_mark(chars[i + 2])
            && chars[i + 3] == '\u{0E32}'
        {
            out.push(chars[i]);
            out.push(chars[i + 2]);
            out.push('\u{0E33}');
            i += 4;
            continue;
        }
        if i + 2 < chars.len()
            && is_tone_mark(chars[i])
            && chars[i + 1] == '\u{0E4D}'
            && chars[i + 2] == '\u{0E32}'
        {
            out.push(chars[i]);
            out.push('\u{0E33}');
            i += 3;
            continue;
        }
        if i + 2 < chars.len()
            && chars[i] == '\u{0E4D}'
            && is_tone_mark(chars[i + 1])
            && chars[i + 2] == '\u{0E32}'
        {
            out.push(chars[i + 1]);
            out.push('\u{0E33}');
            i += 3;
            continue;
        }
        if i + 1 < chars.len() && chars[i] == '\u{0E4D}' && chars[i + 1] == '\u{0E32}' {
            out.push('\u{0E33}');
            i += 2;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Normalizes Thai OCR text into a single canonical Unicode representation.
pub fn canonical(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }

    // 1. PUA mapping, drop format characters, NBSP -> space, normalize CR/LF.
    let mut mapped = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if is_dropped_format(ch) {
            continue;
        }
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            mapped.push('\n');
            continue;
        }
        if ch == '\u{00A0}' {
            mapped.push(' ');
            continue;
        }
        mapped.push(map_thai_pua(ch));
    }

    // 2. Canonicalize mark runs and deduplicate identical marks.
    let mut ordered = String::with_capacity(mapped.len());
    let mut run = Vec::new();
    for ch in mapped.chars() {
        if mark_rank(ch).is_some() {
            run.push(ch);
        } else {
            flush_mark_run(&mut run, &mut ordered);
            ordered.push(ch);
        }
    }
    flush_mark_run(&mut run, &mut ordered);

    // 3. Compose sara am in either typed order.
    let composed = compose_sara_am(&ordered);

    // 4. Collapse double sara e (เเ -> แ) and double sara am (ำำ -> ำ).
    let collapsed = composed
        .replace("\u{0E40}\u{0E40}", "\u{0E41}")
        .replace("\u{0E33}\u{0E33}", "\u{0E33}");

    // 5. Collapse horizontal whitespace per line and trim.
    let lines: Vec<String> = collapsed
        .split('\n')
        .map(|line| {
            let mut line_out = String::with_capacity(line.len());
            let mut in_space = false;
            for ch in line.chars() {
                if matches!(ch, ' ' | '\t' | '\x0C' | '\x0B') {
                    if !in_space {
                        line_out.push(' ');
                        in_space = true;
                    }
                } else {
                    line_out.push(ch);
                    in_space = false;
                }
            }
            line_out.trim().to_string()
        })
        .collect();
    lines.join("\n").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composes_sara_am_in_both_orders() {
        assert_eq!(canonical("น\u{0E4D}\u{0E49}า"), "น้ำ");
        assert_eq!(canonical("น\u{0E49}\u{0E4D}า"), "น้ำ");
        assert_eq!(canonical("ท\u{0E4D}า"), "ทำ");
        assert_eq!(canonical("คำำ"), "คำ");
    }

    #[test]
    fn reorders_and_deduplicates_marks() {
        // Tone before vowel -> vowel before tone
        assert_eq!(canonical("ก\u{0E48}\u{0E35}"), "ก\u{0E35}\u{0E48}");
        // Doubled tone mark collapses
        assert_eq!(canonical("ก\u{0E49}\u{0E49}"), "ก\u{0E49}");
        // Double sara e -> sara ae
        assert_eq!(canonical("\u{0E40}\u{0E40}ล้ว"), "แล้ว");
    }

    #[test]
    fn maps_pua_and_drops_invisible_chars() {
        // F705 -> mai ek (0E48), F70A -> mai ek, zero-width space dropped, NBSP -> space
        assert_eq!(
            canonical("\u{FEFF}ภาษา\u{200B}ไทย\u{00A0}ก\u{F705}อน\r\nบรรทัด\t\tสอง  "),
            "ภาษาไทย ก\u{0E48}อน\nบรรทัด สอง"
        );
    }

    #[test]
    fn preserves_english_and_thai_digits() {
        assert_eq!(canonical("  Hello   World  ๑๒๓  "), "Hello World ๑๒๓");
    }
}
