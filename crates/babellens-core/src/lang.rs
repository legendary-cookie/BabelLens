/// Fast, zero-dependency language detector for transcript & OCR text.
/// Used whenever an STT engine (e.g. local Qwen3-ASR) does not emit an explicit ISO language tag,
/// powering both the "Detected: <Language>" badge and hands-free Person 1 / Person 2 identification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetectedLanguage {
    pub code: &'static str,
    pub name: &'static str,
}

/// Detect the most likely language of `text`, returning `(iso_code, display_name)`.
pub fn detect_language(text: &str) -> Option<DetectedLanguage> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut hiragana_katakana = 0usize;
    let mut hangul = 0usize;
    let mut cjk = 0usize;
    let mut cyrillic = 0usize;
    let mut arabic = 0usize;
    let mut hebrew = 0usize;
    let mut thai = 0usize;
    let mut devanagari = 0usize;
    let mut greek = 0usize;
    let mut bengali = 0usize;
    let mut tamil = 0usize;
    let mut telugu = 0usize;
    let mut vietnamese_marks = 0usize;
    let mut latin = 0usize;

    for ch in trimmed.chars() {
        let u = ch as u32;
        match u {
            0x3040..=0x30FF | 0x31F0..=0x31FF => hiragana_katakana += 1,
            0xAC00..=0xD7AF | 0x1100..=0x11FF => hangul += 1,
            0x4E00..=0x9FFF | 0x3400..=0x4DBF => cjk += 1,
            0x0400..=0x04FF => cyrillic += 1,
            0x0600..=0x06FF | 0x0750..=0x077F => arabic += 1,
            0x0590..=0x05FF => hebrew += 1,
            0x0E00..=0x0E7F => thai += 1,
            0x0900..=0x097F => devanagari += 1,
            0x0370..=0x03FF => greek += 1,
            0x0980..=0x09FF => bengali += 1,
            0x0B80..=0x0BFF => tamil += 1,
            0x0C00..=0x0C7F => telugu += 1,
            0x1EA0..=0x1EF9 | 0x0110 | 0x0111 | 0x01A0 | 0x01A1 | 0x01AF | 0x01B0 => {
                vietnamese_marks += 1;
                latin += 1;
            }
            0x0041..=0x007A | 0x00C0..=0x024F => latin += 1,
            _ => {}
        }
    }

    if hiragana_katakana > 0 {
        return Some(DetectedLanguage { code: "ja", name: "Japanese" });
    }
    if hangul > 0 {
        return Some(DetectedLanguage { code: "ko", name: "Korean" });
    }
    if cjk > 0 {
        return Some(DetectedLanguage { code: "zh", name: "Chinese" });
    }
    if thai > 0 {
        return Some(DetectedLanguage { code: "th", name: "Thai" });
    }
    if devanagari > 0 {
        return Some(DetectedLanguage { code: "hi", name: "Hindi" });
    }
    if arabic > 0 {
        return Some(DetectedLanguage { code: "ar", name: "Arabic" });
    }
    if hebrew > 0 {
        return Some(DetectedLanguage { code: "he", name: "Hebrew" });
    }
    if greek > 0 {
        return Some(DetectedLanguage { code: "el", name: "Greek" });
    }
    if bengali > 0 {
        return Some(DetectedLanguage { code: "bn", name: "Bengali" });
    }
    if tamil > 0 {
        return Some(DetectedLanguage { code: "ta", name: "Tamil" });
    }
    if telugu > 0 {
        return Some(DetectedLanguage { code: "te", name: "Telugu" });
    }
    if cyrillic > 0 {
        if trimmed.chars().any(|c| matches!(c, 'є' | 'ї' | 'ґ' | 'Є' | 'Ї' | 'Ґ')) {
            return Some(DetectedLanguage { code: "uk", name: "Ukrainian" });
        }
        return Some(DetectedLanguage { code: "ru", name: "Russian" });
    }
    if vietnamese_marks > 0 {
        return Some(DetectedLanguage { code: "vi", name: "Vietnamese" });
    }

    if latin == 0 {
        return None;
    }

    // Statistical 69-language trigram detector (`whatlang`) for accurate Latin-script Auto Detect.
    // Guard short Latin strings (< 12 alphabetic chars) unless whatlang explicitly marks them reliable,
    // and always reject non-Latin languages when the required script is absent.
    let alpha_count = trimmed.chars().filter(|c| c.is_alphabetic()).count();
    if let Some(info) = whatlang::detect(trimmed)
        && (info.is_reliable() || (alpha_count >= 12 && info.confidence() >= 0.45))
    {
        let (code, name) = whatlang_to_iso_and_name(info.lang());
        if is_script_compatible(code, trimmed) {
            return Some(DetectedLanguage { code, name });
        }
    }

    // Fallback for very short 1-3 word Latin phrases via distinctive diacritics & stopwords.
    let lower = trimmed.to_lowercase();
    if lower.contains('¿') || lower.contains('¡') || lower.contains('ñ') {
        return Some(DetectedLanguage { code: "es", name: "Spanish" });
    }
    if (lower.contains('ß') || lower.contains('ä') || lower.contains('ö') || lower.contains('ü'))
        && (lower.contains(" ich ")
            || lower.starts_with("ich ")
            || lower.contains(" und ")
            || lower.contains('ß'))
    {
        return Some(DetectedLanguage {
            code: "de",
            name: "German",
        });
    }
    if lower.contains('ğ') || lower.contains('ş') || lower.contains('ı') {
        return Some(DetectedLanguage { code: "tr", name: "Turkish" });
    }
    if lower.contains('ł') || lower.contains('ą') || lower.contains('ę') || lower.contains('ź') {
        return Some(DetectedLanguage { code: "pl", name: "Polish" });
    }
    if (lower.contains('ã') || lower.contains('õ') || lower.contains('ç'))
        && (lower.contains("não") || lower.contains("você") || lower.contains("obrigado"))
    {
        return Some(DetectedLanguage {
            code: "pt",
            name: "Portuguese",
        });
    }

    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .collect();

    let score = |dict: &[&str]| -> usize {
        words.iter().filter(|w| dict.contains(w)).count()
    };

    let candidates: [(&str, &str, usize); 7] = [
        ("es", "Spanish", score(&["el", "la", "de", "que", "y", "hola", "como", "estas", "gracias", "por", "para", "con", "una", "los"])),
        ("fr", "French", score(&["le", "la", "les", "de", "est", "bonjour", "merci", "vous", "nous", "avec", "pour", "dans", "pas", "je"])),
        ("de", "German", score(&["der", "die", "das", "und", "ist", "ich", "nicht", "sie", "wir", "mit", "guten", "danke", "wie"])),
        ("it", "Italian", score(&["il", "la", "che", "di", "non", "ciao", "grazie", "come", "stai", "sono", "per", "con", "una"])),
        ("pt", "Portuguese", score(&["o", "a", "os", "que", "de", "olá", "obrigado", "como", "você", "não", "para", "com", "uma"])),
        ("id", "Indonesian", score(&["yang", "dan", "di", "ini", "itu", "apa", "kabar", "terima", "kasih", "saya", "anda", "tidak"])),
        ("en", "English", score(&["the", "is", "are", "and", "to", "you", "hello", "how", "what", "this", "that", "have", "for", "with", "i"])),
    ];

    if let Some(&(code, name, best)) = candidates.iter().max_by_key(|c| c.2)
        && best > 0
    {
        return Some(DetectedLanguage { code, name });
    }

    Some(DetectedLanguage { code: "en", name: "English" })
}

fn whatlang_to_iso_and_name(lang: whatlang::Lang) -> (&'static str, &'static str) {
    use whatlang::Lang;
    match lang {
        Lang::Eng => ("en", "English"),
        Lang::Spa => ("es", "Spanish"),
        Lang::Fra => ("fr", "French"),
        Lang::Deu => ("de", "German"),
        Lang::Ita => ("it", "Italian"),
        Lang::Por => ("pt", "Portuguese"),
        Lang::Nld => ("nl", "Dutch"),
        Lang::Pol => ("pl", "Polish"),
        Lang::Tur => ("tr", "Turkish"),
        Lang::Ind => ("id", "Indonesian"),
        Lang::Vie => ("vi", "Vietnamese"),
        Lang::Tgl => ("tl", "Filipino"),
        Lang::Swe => ("sv", "Swedish"),
        Lang::Nob => ("no", "Norwegian"),
        Lang::Dan => ("da", "Danish"),
        Lang::Fin => ("fi", "Finnish"),
        Lang::Ces => ("cs", "Czech"),
        Lang::Hun => ("hu", "Hungarian"),
        Lang::Ron => ("ro", "Romanian"),
        Lang::Slk => ("sk", "Slovak"),
        Lang::Hrv => ("hr", "Croatian"),
        Lang::Cat => ("ca", "Catalan"),
        Lang::Rus => ("ru", "Russian"),
        Lang::Ukr => ("uk", "Ukrainian"),
        Lang::Jpn => ("ja", "Japanese"),
        Lang::Cmn => ("zh", "Chinese"),
        Lang::Kor => ("ko", "Korean"),
        Lang::Ara => ("ar", "Arabic"),
        Lang::Hin => ("hi", "Hindi"),
        Lang::Tha => ("th", "Thai"),
        Lang::Ell => ("el", "Greek"),
        Lang::Heb => ("he", "Hebrew"),
        Lang::Pes => ("fa", "Persian"),
        Lang::Ben => ("bn", "Bengali"),
        Lang::Tam => ("ta", "Tamil"),
        Lang::Tel => ("te", "Telugu"),
        Lang::Urd => ("ur", "Urdu"),
        _ => ("en", "English"),
    }
}

/// Normalize a language code or name (e.g. "Japanese", "ja-JP", "zh-Hans") to its short ISO code.
pub fn normalize_lang_code(raw: &str) -> String {
    let lower = raw.trim().to_lowercase();
    match lower.as_str() {
        "english" => "en".into(),
        "chinese" | "mandarin" | "zh-cn" | "zh-hans" | "zh-hant" => "zh".into(),
        "cantonese" => "yue".into(),
        "japanese" => "ja".into(),
        "korean" => "ko".into(),
        "spanish" => "es".into(),
        "french" => "fr".into(),
        "german" => "de".into(),
        "italian" => "it".into(),
        "portuguese" => "pt".into(),
        "russian" => "ru".into(),
        "arabic" => "ar".into(),
        "hindi" => "hi".into(),
        "vietnamese" => "vi".into(),
        "thai" => "th".into(),
        "indonesian" => "id".into(),
        "turkish" => "tr".into(),
        "polish" => "pl".into(),
        "ukrainian" => "uk".into(),
        "bulgarian" => "bg".into(),
        "belarusian" => "be".into(),
        "macedonian" => "mk".into(),
        "persian" | "farsi" => "fa".into(),
        "urdu" => "ur".into(),
        "greek" => "el".into(),
        "hebrew" | "iw" => "he".into(),
        "bengali" => "bn".into(),
        "tamil" => "ta".into(),
        "telugu" => "te".into(),
        other => other.split(['-', '_']).next().unwrap_or(other).to_string(),
    }
}

/// Returns `false` if `lang_code` requires a non-Latin script and `text` contains
/// zero characters from that script (e.g. `"ru"` on pure ASCII `"Previous."`).
pub fn is_script_compatible(lang_code: &str, text: &str) -> bool {
    match normalize_lang_code(lang_code).as_str() {
        "ru" | "uk" | "bg" | "be" | "mk" => text
            .chars()
            .any(|c| matches!(c as u32, 0x0400..=0x052F)),
        "ar" | "fa" | "ur" => text
            .chars()
            .any(|c| matches!(c as u32, 0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF)),
        "zh" | "yue" => text
            .chars()
            .any(|c| matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF)),
        "ja" => text.chars().any(|c| {
            matches!(
                c as u32,
                0x3040..=0x30FF
                    | 0x31F0..=0x31FF
                    | 0x4E00..=0x9FFF
                    | 0x3400..=0x4DBF
                    | 0xF900..=0xFAFF
            )
        }),
        "ko" => text
            .chars()
            .any(|c| matches!(c as u32, 0xAC00..=0xD7AF | 0x1100..=0x11FF | 0x3130..=0x318F)),
        "el" => text
            .chars()
            .any(|c| matches!(c as u32, 0x0370..=0x03FF | 0x1F00..=0x1FFF)),
        "he" => text.chars().any(|c| matches!(c as u32, 0x0590..=0x05FF)),
        "th" => text.chars().any(|c| matches!(c as u32, 0x0E00..=0x0E7F)),
        "hi" => text.chars().any(|c| matches!(c as u32, 0x0900..=0x097F)),
        "bn" => text.chars().any(|c| matches!(c as u32, 0x0980..=0x09FF)),
        "ta" => text.chars().any(|c| matches!(c as u32, 0x0B80..=0x0BFF)),
        "te" => text.chars().any(|c| matches!(c as u32, 0x0C00..=0x0C7F)),
        _ => true,
    }
}

/// Human-readable display name for a language code.
pub fn language_display_name(code: &str) -> String {
    match normalize_lang_code(code).as_str() {
        "en" => "English",
        "zh" => "Chinese",
        "yue" => "Cantonese",
        "ja" => "Japanese",
        "ko" => "Korean",
        "es" => "Spanish",
        "fr" => "French",
        "de" => "German",
        "it" => "Italian",
        "pt" => "Portuguese",
        "ru" => "Russian",
        "ar" => "Arabic",
        "hi" => "Hindi",
        "bn" => "Bengali",
        "ur" => "Urdu",
        "id" => "Indonesian",
        "ms" => "Malay",
        "vi" => "Vietnamese",
        "th" => "Thai",
        "tl" => "Filipino",
        "tr" => "Turkish",
        "nl" => "Dutch",
        "pl" => "Polish",
        "uk" => "Ukrainian",
        "el" => "Greek",
        "he" => "Hebrew",
        "fa" => "Persian",
        "ta" => "Tamil",
        "te" => "Telugu",
        _ => return code.to_uppercase(),
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_major_scripts_and_latin_languages() {
        assert_eq!(detect_language("こんにちは世界").unwrap().code, "ja");
        assert_eq!(detect_language("你好，今天怎么样").unwrap().code, "zh");
        assert_eq!(detect_language("안녕하세요").unwrap().code, "ko");
        assert_eq!(detect_language("Привет мир").unwrap().code, "ru");
        assert_eq!(detect_language("Hola, ¿cómo estás?").unwrap().code, "es");
        assert_eq!(detect_language("Bonjour, merci beaucoup").unwrap().code, "fr");
        assert_eq!(detect_language("Hello, how are you today?").unwrap().code, "en");
    }

    #[test]
    fn rejects_false_positive_non_latin_detection_on_short_english() {
        assert_eq!(detect_language("Previous.").unwrap().code, "en");
        assert!(!is_script_compatible("ru", "Previous."));
        assert!(!is_script_compatible("Russian", "Previous."));
        assert!(is_script_compatible("ru", "Привет"));
        assert!(!is_script_compatible("zh", "Hello"));
        assert!(is_script_compatible("zh", "你好"));
        assert!(!is_script_compatible("ja", "Hello"));
        assert!(is_script_compatible("ja", "こんにちは"));
        assert!(!is_script_compatible("ko", "Hello"));
        assert!(is_script_compatible("ko", "안녕"));
        assert!(is_script_compatible("en", "Previous."));
    }
}
