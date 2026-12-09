pub fn contains_url_or_email(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("http://")
        || lower.contains("https://")
        || lower.contains("ftp://")
        || lower.contains("www.")
    {
        return true;
    }

    for raw_tok in text.split_whitespace() {
        let tok = raw_tok.trim_matches(|c: char| {
            matches!(
                c,
                '(' | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '<'
                    | '>'
                    | ','
                    | ';'
                    | '"'
                    | '\''
                    | '।'
                    | '.'
                    | '?'
                    | '!'
            )
        });
        if let Some((local, domain)) = tok.split_once('@') {
            if !local.is_empty()
                && !local.contains('@')
                && !domain.is_empty()
                && !domain.starts_with('.')
                && !domain.ends_with('.')
            {
                if let Some((_, tld)) = domain.rsplit_once('.') {
                    if tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

pub fn split_preserving_newlines(text: &str) -> Vec<String> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    normalized.split('\n').map(|s| s.to_string()).collect()
}

pub fn split_sentences(line: &str) -> Vec<&str> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let mut result = Vec::new();
    let mut start = 0usize;
    let chars: Vec<(usize, char)> = trimmed.char_indices().collect();

    for i in 0..chars.len() {
        let (byte_idx, ch) = chars[i];
        let is_break = match ch {
            '।' | '?' | '!' => {
                // Keep consecutive sentence terminators like "?!" together
                let next_is_term = chars
                    .get(i + 1)
                    .map(|(_, nc)| matches!(nc, '।' | '?' | '!' | '.'))
                    .unwrap_or(false);
                !next_is_term
            }
            '.' => {
                let prev_digit = i
                    .checked_sub(1)
                    .and_then(|p| chars.get(p))
                    .map(|(_, pc)| pc.is_ascii_digit())
                    .unwrap_or(false);
                let next_char = chars.get(i + 1).map(|(_, nc)| *nc);
                let next_digit = next_char.map(|nc| nc.is_ascii_digit()).unwrap_or(false);
                let next_is_dot = next_char == Some('.');
                // Do not split decimals (3.5) or ellipses ("...") mid-run
                if (prev_digit && next_digit) || next_is_dot {
                    false
                } else {
                    match next_char {
                        None => true,
                        Some(nc) => nc.is_whitespace() || matches!(nc, '"' | '\'' | ')' | ']'),
                    }
                }
            }
            _ => false,
        };

        if is_break {
            let end = byte_idx + ch.len_utf8();
            let slice = trimmed[start..end].trim();
            if !slice.is_empty() {
                result.push(slice);
            }
            start = end;
        }
    }

    if start < trimmed.len() {
        let tail = trimmed[start..].trim();
        if !tail.is_empty() {
            result.push(tail);
        }
    }

    result
}

pub fn normalize_punctuation(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\r' | '\u{200C}' | '\u{200D}' => {}
            '\u{00A0}' | '\u{2002}'..='\u{200B}' | '\u{FEFF}' | '\t' => out.push(' '),
            '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' | '\u{2032}' | '\u{2035}' => {
                out.push('\'')
            }
            '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' | '\u{2033}' | '\u{2036}'
            | '\u{00AB}' | '\u{00BB}' => out.push('"'),
            '\u{2013}' | '\u{2014}' | '\u{2015}' | '\u{2212}' => out.push('-'),
            '\u{2026}' => out.push_str("..."),
            _ => out.push(ch),
        }
    }
    collapse_spaces(&out)
}

pub fn normalize_devanagari(text: &str) -> String {
    let mut decomposed = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        match ch {
            '\u{0929}' => decomposed.push_str("\u{0928}\u{093C}"), // ऩ -> न + ़
            '\u{0931}' => decomposed.push_str("\u{0930}\u{093C}"), // ऱ -> र + ़
            '\u{0934}' => decomposed.push_str("\u{0933}\u{093C}"), // ऴ -> ळ + ़
            '\u{0958}' => decomposed.push_str("\u{0915}\u{093C}"), // क़ -> क + ़
            '\u{0959}' => decomposed.push_str("\u{0916}\u{093C}"), // ख़ -> ख + ़
            '\u{095A}' => decomposed.push_str("\u{0917}\u{093C}"), // ग़ -> ग + ़
            '\u{095B}' => decomposed.push_str("\u{091C}\u{093C}"), // ज़ -> ज + ़
            '\u{095C}' => decomposed.push_str("\u{0921}\u{093C}"), // ड़ -> ड + ़
            '\u{095D}' => decomposed.push_str("\u{0922}\u{093C}"), // ढ़ -> ढ + ़
            '\u{095E}' => decomposed.push_str("\u{092B}\u{093C}"), // फ़ -> फ + ़
            '\u{095F}' => decomposed.push_str("\u{092F}\u{093C}"), // य़ -> य + ़
            '\u{0966}'..='\u{096F}' => {
                let digit = (ch as u32 - 0x0966) as u8 + b'0';
                decomposed.push(digit as char);
            }
            _ => decomposed.push(ch),
        }
    }

    // Normalize common multi-codepoint Devanagari vowel combinations
    decomposed
        .replace("\u{0905}\u{093E}\u{0947}", "\u{0913}") // अाे -> ओ
        .replace("\u{0905}\u{093E}\u{0948}", "\u{0914}") // अाै -> औ
        .replace("\u{0905}\u{093E}", "\u{0906}") // अा -> आ
        .replace("\u{0906}\u{0947}", "\u{0913}") // आे -> ओ
        .replace("\u{0906}\u{0948}", "\u{0914}") // आै -> औ
        .replace("\u{0905}\u{094B}", "\u{0913}") // अो -> ओ
        .replace("\u{0905}\u{094C}", "\u{0914}") // अौ -> औ
        .replace("\u{0905}\u{0947}", "\u{090F}") // अे -> ए
        .replace("\u{0905}\u{0948}", "\u{0910}") // अै -> ऐ
        .replace("\u{090F}\u{0947}", "\u{0910}") // एे -> ऐ
}

fn is_indic_split_punct(ch: char) -> bool {
    matches!(
        ch,
        '!' | '"'
            | '#'
            | '$'
            | '%'
            | '&'
            | '\''
            | '('
            | ')'
            | '*'
            | '+'
            | ','
            | '-'
            | '.'
            | '/'
            | ':'
            | ';'
            | '<'
            | '='
            | '>'
            | '?'
            | '@'
            | '['
            | '\\'
            | ']'
            | '^'
            | '_'
            | '`'
            | '{'
            | '|'
            | '}'
            | '~'
            | '।'
            | '॥'
    )
}

pub fn trivial_tokenize_indic(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 16);

    for (i, &ch) in chars.iter().enumerate() {
        if is_indic_split_punct(ch) {
            let prev = i.checked_sub(1).and_then(|p| chars.get(p)).copied();
            let next = chars.get(i + 1).copied();
            let keep_num_sep = matches!(ch, '.' | ',')
                && prev.map(|c| c.is_ascii_digit()).unwrap_or(false)
                && next.map(|c| c.is_ascii_digit()).unwrap_or(false);
            if keep_num_sep {
                out.push(ch);
            } else {
                out.push(' ');
                out.push(ch);
                out.push(' ');
            }
        } else {
            out.push(ch);
        }
    }

    collapse_spaces(&out)
}

pub fn moses_tokenize_en(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 16);

    for (i, &ch) in chars.iter().enumerate() {
        let prev = i.checked_sub(1).and_then(|p| chars.get(p)).copied();
        let next = chars.get(i + 1).copied();

        if ch == '\'' {
            let prev_alpha = prev.map(|c| c.is_alphabetic()).unwrap_or(false);
            let next_alpha = next.map(|c| c.is_alphabetic()).unwrap_or(false);
            if prev_alpha && next_alpha {
                // Split contraction like don't -> don 't, I'll -> I 'll (MosesTokenizer style)
                out.push_str(" '");
                continue;
            }
        }

        if is_indic_split_punct(ch) {
            let keep_num_sep = matches!(ch, '.' | ',')
                && prev.map(|c| c.is_ascii_digit()).unwrap_or(false)
                && next.map(|c| c.is_ascii_digit()).unwrap_or(false);
            if keep_num_sep {
                out.push(ch);
            } else {
                out.push(' ');
                out.push(ch);
                out.push(' ');
            }
        } else {
            out.push(ch);
        }
    }

    collapse_spaces(&out)
}

pub fn moses_detokenize_en(text: &str) -> String {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    if tokens.is_empty() {
        return String::new();
    }

    let mut out = String::with_capacity(text.len());
    let mut in_double_quote = false;
    let mut prev_was_open_bracket = false;
    let mut prev_was_open_quote = false;

    for (idx, &tok) in tokens.iter().enumerate() {
        if tok == "\"" {
            if !in_double_quote {
                if idx > 0 && !prev_was_open_bracket {
                    out.push(' ');
                }
                out.push('"');
                in_double_quote = true;
                prev_was_open_quote = true;
                prev_was_open_bracket = false;
            } else {
                out.push('"');
                in_double_quote = false;
                prev_was_open_quote = false;
                prev_was_open_bracket = false;
            }
            continue;
        }

        let is_closing_punct = matches!(
            tok,
            "." | "," | "?" | "!" | ":" | ";" | "%" | ")" | "]" | "}" | "..."
        );
        let is_contraction =
            tok.starts_with('\'') && tok.len() > 1 || tok.eq_ignore_ascii_case("n't");
        let is_single_close_quote = tok == "'";

        if idx == 0 {
            out.push_str(tok);
        } else if is_closing_punct || is_contraction || is_single_close_quote {
            out.push_str(tok);
        } else if prev_was_open_bracket || prev_was_open_quote {
            out.push_str(tok);
        } else {
            out.push(' ');
            out.push_str(tok);
        }

        prev_was_open_quote = false;
        prev_was_open_bracket = matches!(tok, "(" | "[" | "{");
    }

    out.trim().to_string()
}

pub fn trivial_detokenize_indic(text: &str) -> String {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    if tokens.is_empty() {
        return String::new();
    }

    let mut out = String::with_capacity(text.len());
    let mut prev_was_open = false;

    for (idx, &tok) in tokens.iter().enumerate() {
        let is_closing = matches!(
            tok,
            "।" | "॥" | "." | "," | "?" | "!" | ":" | ";" | "%" | ")" | "]" | "}" | "..."
        );
        if idx == 0 {
            out.push_str(tok);
        } else if is_closing || prev_was_open {
            out.push_str(tok);
        } else {
            out.push(' ');
            out.push_str(tok);
        }
        prev_was_open = matches!(tok, "(" | "[" | "{");
    }

    out.trim().to_string()
}

pub fn preprocess_sentence(sentence: &str, src_lang: &str) -> String {
    let punc = normalize_punctuation(sentence);
    if punc.is_empty() {
        return String::new();
    }
    if src_lang == "eng_Latn" {
        moses_tokenize_en(&punc)
    } else {
        let norm = normalize_devanagari(&punc);
        trivial_tokenize_indic(&norm)
    }
}

pub fn postprocess_sentence(decoded: &str, tgt_lang: &str) -> String {
    let clean = collapse_spaces(decoded);
    if clean.is_empty() {
        return String::new();
    }
    if tgt_lang == "eng_Latn" {
        moses_detokenize_en(&clean)
    } else {
        trivial_detokenize_indic(&clean)
    }
}

fn contains_ascii_greeting_word(source: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    if lower.contains("hello world") || lower.contains("salaam") || lower.contains("salam") {
        return false;
    }

    let mut word = String::new();
    for ch in lower.chars().chain(std::iter::once(' ')) {
        if ch.is_ascii_alphabetic() {
            word.push(ch);
        } else if !word.is_empty() {
            if matches!(word.as_str(), "hello" | "hi") {
                return true;
            }
            word.clear();
        }
    }
    false
}

fn is_devanagari_word_char(ch: char) -> bool {
    matches!(ch, '\u{0900}'..='\u{0963}' | '\u{0966}'..='\u{097F}')
}

/// Normalizes transliterated/borrowed EN -> HI greetings ("हैलो", "हेल्लो", "हेलो",
/// "हलो", "हाय", "सलाम") at sentence start into natural Hindi "नमस्ते" when
/// the English source contains "hello" or "hi".
pub fn postprocess_en_hi_greetings(source: &str, translated: &str) -> String {
    if translated.trim().is_empty() || !contains_ascii_greeting_word(source) {
        return translated.to_string();
    }

    const GREETING_VARIANTS: [&str; 6] = ["हैलो", "हेल्लो", "हेलो", "हलो", "हाय", "सलाम"];
    const HINDI_GREETING: &str = "नमस्ते";

    let mut out = String::with_capacity(translated.len() + 16);
    let mut idx = 0usize;
    let mut at_sentence_start = true;

    while idx < translated.len() {
        if at_sentence_start {
            // Preserve leading whitespace / opening quotes before the greeting word
            let rest = &translated[idx..];
            let mut matched_variant: Option<&str> = None;
            for variant in GREETING_VARIANTS {
                if let Some(after) = rest.strip_prefix(variant) {
                    let next_is_word = after
                        .chars()
                        .next()
                        .map(is_devanagari_word_char)
                        .unwrap_or(false);
                    if !next_is_word {
                        matched_variant = Some(variant);
                        break;
                    }
                }
            }
            if let Some(variant) = matched_variant {
                out.push_str(HINDI_GREETING);
                idx += variant.len();
                at_sentence_start = false;
                continue;
            }
        }

        let ch = translated[idx..].chars().next().unwrap();
        out.push(ch);
        idx += ch.len_utf8();

        if matches!(ch, '।' | '॥' | '.' | '!' | '?' | '\n' | '\r') {
            at_sentence_start = true;
        } else if ch.is_whitespace() || matches!(ch, '"' | '\'' | '(' | '[') {
            // Keep at_sentence_start unchanged across spaces or opening quotes after sentence end
        } else {
            at_sentence_start = false;
        }
    }

    out
}

fn collapse_spaces(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = false;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !prev_space && !out.is_empty() {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_devanagari_nuktas_and_digits() {
        // Precomposed क़ (\u0958) -> क + ़ (\u0915\u093C), ५ -> 5
        let input = "क़लम ५ रुपये की है।";
        let out = preprocess_sentence(input, "hin_Deva");
        assert_eq!(out, "\u{0915}\u{093C}लम 5 रुपये की है ।");
    }

    #[test]
    fn splits_sentences_on_danda_question_bang_period_and_newlines() {
        let lines = split_preserving_newlines("पहला वाक्य। दूसरा!\nतीसरा? 3.5 लीटर.");
        assert_eq!(lines.len(), 2);
        assert_eq!(split_sentences(&lines[0]), vec!["पहला वाक्य।", "दूसरा!"]);
        assert_eq!(split_sentences(&lines[1]), vec!["तीसरा?", "3.5 लीटर."]);
    }

    #[test]
    fn detokenizes_english_punctuation_and_contractions() {
        assert_eq!(
            moses_detokenize_en("Hello , how are you ? I 'm fine ."),
            "Hello, how are you? I'm fine."
        );
        assert_eq!(
            moses_detokenize_en("Please send the report before five ."),
            "Please send the report before five."
        );
    }

    #[test]
    fn detects_url_or_email_cleanly() {
        assert!(contains_url_or_email("Visit https://example.com today"));
        assert!(contains_url_or_email("Check www.akshar.in"));
        assert!(contains_url_or_email("Send to user@example.com please"));
        assert!(!contains_url_or_email("आज मौसम बहुत अच्छा है"));
    }

    #[test]
    fn normalizes_english_to_hindi_greetings_to_namaste() {
        assert_eq!(postprocess_en_hi_greetings("Hello", "सलाम"), "नमस्ते");
        assert_eq!(postprocess_en_hi_greetings("Hello!", "हैलो!"), "नमस्ते!");
        assert_eq!(
            postprocess_en_hi_greetings(
                "Hello, how are you? Where are you from?",
                "हैलो, तुम कैसे हो? तुम कहाँ से हो?"
            ),
            "नमस्ते, तुम कैसे हो? तुम कहाँ से हो?"
        );
        assert_eq!(
            postprocess_en_hi_greetings("Yes. Hi, how are you?", "हाँ। हाय, तुम कैसे हो?"),
            "हाँ। नमस्ते, तुम कैसे हो?"
        );
        assert_eq!(
            postprocess_en_hi_greetings("Hello world", "हैलो वर्ल्ड"),
            "हैलो वर्ल्ड"
        );
        assert_eq!(
            postprocess_en_hi_greetings(
                "Please send the report before five.",
                "कृपया रिपोर्ट पांच से पहले भेजें."
            ),
            "कृपया रिपोर्ट पांच से पहले भेजें."
        );
    }
}
