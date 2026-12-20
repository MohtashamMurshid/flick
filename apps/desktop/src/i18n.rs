//! Desktop interface strings keyed by their English source text.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Display;
use std::sync::OnceLock;

type Catalog = BTreeMap<String, String>;

macro_rules! languages {
    ($( $variant:ident, $tag:literal, $autonym:literal, $english:literal; )+) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
        pub enum Language {
            #[default]
            #[serde(rename = "system")]
            System,
            #[serde(rename = "en")]
            English,
            $(#[serde(rename = $tag)] $variant,)+
        }

        impl Language {
            pub const ALL: &[Self] = &[Self::System, Self::English, $(Self::$variant,)+];

            pub fn label(self) -> &'static str {
                match self {
                    Self::System => tr("System"),
                    Self::English => "English",
                    $(Self::$variant => $autonym,)+
                }
            }

            /// The language's name in English, so it can be found by that
            /// name whatever the interface language is.
            pub fn english_name(self) -> &'static str {
                match self {
                    Self::System => "System",
                    Self::English => "English",
                    $(Self::$variant => $english,)+
                }
            }

            /// The BCP 47 tag, which also names the catalog file.
            pub fn tag(self) -> &'static str {
                match self {
                    Self::System => "",
                    Self::English => "en",
                    $(Self::$variant => $tag,)+
                }
            }

            fn catalog(self) -> Option<&'static Catalog> {
                match self {
                    Self::System | Self::English => None,
                    $(Self::$variant => {
                        static CATALOG: OnceLock<Catalog> = OnceLock::new();
                        Some(CATALOG.get_or_init(|| {
                            serde_json::from_str(include_str!(concat!("../locales/", $tag, ".json")))
                                .expect(concat!("Invalid Flick catalog: ", $tag))
                        }))
                    },)+
                }
            }
        }
    };
}

languages! {
    Spanish, "es", "Español", "Spanish";
    French, "fr", "Français", "French";
    German, "de", "Deutsch", "German";
    Portuguese, "pt-BR", "Português (Brasil)", "Portuguese (Brazil)";
    Italian, "it", "Italiano", "Italian";
    Japanese, "ja", "日本語", "Japanese";
    Chinese, "zh-Hans", "简体中文", "Chinese (Simplified)";
    Korean, "ko", "한국어", "Korean";
    Russian, "ru", "Русский", "Russian";
    Dutch, "nl", "Nederlands", "Dutch";
    Turkish, "tr", "Türkçe", "Turkish";
    Swedish, "sv", "Svenska", "Swedish";
    Slovak, "sk", "Slovenčina", "Slovak";
    Romanian, "ro", "Română", "Romanian";
    Hungarian, "hu", "Magyar", "Hungarian";
    Finnish, "fi", "Suomi", "Finnish";
    Danish, "da", "Dansk", "Danish";
    Czech, "cs", "Čeština", "Czech";
    Polish, "pl", "Polski", "Polish";
    Ukrainian, "uk", "Українська", "Ukrainian";
    Greek, "el", "Ελληνικά", "Greek";
    Catalan, "ca", "Català", "Catalan";
    Valencian, "ca-ES-valencia", "Valencià", "Valencian";
    Basque, "eu", "Euskara", "Basque";
    Galician, "gl", "Galego", "Galician";
    Asturian, "ast", "Asturianu", "Asturian";
    Aragonese, "an", "Aragonés", "Aragonese";
    Occitan, "oc", "Occitan", "Occitan";
    Corsican, "co", "Corsu", "Corsican";
    Friulian, "fur", "Furlan", "Friulian";
    Walloon, "wa", "Walon", "Walloon";
    PortuguesePortugal, "pt-PT", "Português (Portugal)", "Portuguese (Portugal)";
    SpanishLatinAmerica, "es-419", "Español (Latinoamérica)", "Spanish (Latin America)";
    Slovenian, "sl", "Slovenščina", "Slovenian";
    Croatian, "hr", "Hrvatski", "Croatian";
    Bosnian, "bs", "Bosanski", "Bosnian";
    Serbian, "sr", "Српски", "Serbian";
    Macedonian, "mk", "Македонски", "Macedonian";
    NorwegianBokmal, "nb", "Norsk bokmål", "Norwegian Bokmål";
    NorwegianNynorsk, "nn", "Norsk nynorsk", "Norwegian Nynorsk";
    Icelandic, "is", "Íslenska", "Icelandic";
    Frisian, "fy", "Frysk", "West Frisian";
    Estonian, "et", "Eesti", "Estonian";
    Latvian, "lv", "Latviešu", "Latvian";
    Lithuanian, "lt", "Lietuvių", "Lithuanian";
    Belarusian, "be", "Беларуская", "Belarusian";
    Bulgarian, "bg", "Български", "Bulgarian";
    Albanian, "sq", "Shqip", "Albanian";
    Welsh, "cy", "Cymraeg", "Welsh";
    Irish, "ga", "Gaeilge", "Irish";
    Vietnamese, "vi", "Tiếng Việt", "Vietnamese";
    Malay, "ms", "Bahasa Melayu", "Malay";
    Indonesian, "id", "Bahasa Indonesia", "Indonesian";
    Thai, "th", "ไทย", "Thai";
    ChineseTraditional, "zh-Hant", "繁體中文", "Chinese (Traditional)";
    Filipino, "fil", "Filipino", "Filipino";
    Khmer, "km", "ខ្មែរ", "Khmer";
    Kazakh, "kk", "Қазақ тілі", "Kazakh";
    Uzbek, "uz", "Oʻzbekcha", "Uzbek";
    Azerbaijani, "az", "Azərbaycanca", "Azerbaijani";
    Georgian, "ka", "ქართული", "Georgian";
    Armenian, "hy", "Հայերեն", "Armenian";
    Hindi, "hi", "हिन्दी", "Hindi";
    Bengali, "bn", "বাংলা", "Bengali";
    Marathi, "mr", "मराठी", "Marathi";
    Gujarati, "gu", "ગુજરાતી", "Gujarati";
    Kannada, "kn", "ಕನ್ನಡ", "Kannada";
    Malayalam, "ml", "മലയാളം", "Malayalam";
    Tamil, "ta", "தமிழ்", "Tamil";
    Telugu, "te", "తెలుగు", "Telugu";
    Punjabi, "pa", "ਪੰਜਾਬੀ", "Punjabi";
    Assamese, "as", "অসমীয়া", "Assamese";
    Nepali, "ne", "नेपाली", "Nepali";
    Maithili, "mai", "मैथिली", "Maithili";
    Bodo, "brx", "बर’", "Bodo";
    Sinhala, "si", "සිංහල", "Sinhala";
    Arabic, "ar", "العربية", "Arabic";
    Hebrew, "he", "עברית", "Hebrew";
    Persian, "fa", "فارسی", "Persian";
    Urdu, "ur", "اردو", "Urdu";
    Kashmiri, "ks", "کٲشُر", "Kashmiri";
    Uyghur, "ug", "ئۇيغۇرچە", "Uyghur";
    Swahili, "sw", "Kiswahili", "Swahili";
    Afrikaans, "af", "Afrikaans", "Afrikaans";
    Amharic, "am", "አማርኛ", "Amharic";
}

static ACTIVE: OnceLock<Language> = OnceLock::new();

pub fn init(preference: Language) {
    ACTIVE.get_or_init(|| resolve(preference));
}

/// The language Flick uses for the system's preferred languages.
pub fn system_language() -> Language {
    static SYSTEM: OnceLock<Language> = OnceLock::new();
    *SYSTEM.get_or_init(|| select(system_languages().iter().map(String::as_str)))
}

fn resolve(preference: Language) -> Language {
    match preference {
        Language::System => system_language(),
        language => language,
    }
}

/// Whether Flick has to restart to show `preference`: the interface already
/// in that language needs no restart.
pub fn needs_restart(preference: Language) -> bool {
    ACTIVE
        .get()
        .is_some_and(|&active| active != resolve(preference))
}

/// The languages a search for `query` finds, best first, by name in the
/// language itself or in English, or by tag. An empty query lists them all,
/// System first and the rest in English alphabetical order.
pub fn search(query: &str) -> Vec<Language> {
    let query = query.trim().to_lowercase();
    let mut found: Vec<(u8, Language)> = Language::ALL
        .iter()
        .filter_map(|&language| Some((match_rank(language, &query)?, language)))
        .collect();
    found.sort_by_key(|&(rank, language)| {
        (
            rank,
            language != Language::System,
            language.english_name().to_lowercase(),
        )
    });
    found.into_iter().map(|(_, language)| language).collect()
}

fn match_rank(language: Language, query: &str) -> Option<u8> {
    rank_language(
        language.tag(),
        &[language.label(), language.english_name()],
        query,
    )
}

/// How well a language matches a lowercase `query`, lower is better: its
/// code, then a name that starts with it, then a word that does, then a name
/// that contains it anywhere.
pub fn rank_language(code: &str, names: &[&str], query: &str) -> Option<u8> {
    if query.is_empty() {
        return Some(0);
    }
    let code = code.to_ascii_lowercase();
    if code == query || code.split('-').next() == Some(query) {
        return Some(0);
    }
    let names: Vec<String> = names.iter().map(|name| name.to_lowercase()).collect();
    let words = |name: &String| {
        name.split(|c: char| !c.is_alphanumeric())
            .any(|word| word.starts_with(query))
    };
    if names.iter().any(|name| name.starts_with(query)) {
        Some(1)
    } else if names.iter().any(words) {
        Some(2)
    } else if names.iter().any(|name| name.contains(query)) {
        Some(3)
    } else {
        None
    }
}

/// Whether the interface language is written right to left, so windows are
/// laid out mirrored, as on a system set to that language.
/// `FLICK_LAYOUT=rtl` or `ltr` overrides it.
pub fn right_to_left() -> bool {
    match std::env::var("FLICK_LAYOUT").as_deref() {
        Ok("rtl") => return true,
        Ok("ltr") => return false,
        _ => {}
    }
    is_right_to_left(ACTIVE.get().copied().unwrap_or_default().tag())
}

/// `text` kept in its own direction inside a translated sentence: wrapped in
/// a first-strong isolate when the interface is right to left, so a shortcut
/// such as ⌘K or a file name isn't reordered by the words around it. Unchanged
/// otherwise. Only for text that is shown, never for paths or keys.
pub fn isolate(text: &str) -> String {
    if right_to_left() {
        format!("\u{2068}{text}\u{2069}")
    } else {
        text.to_owned()
    }
}

fn is_right_to_left(tag: &str) -> bool {
    matches!(
        tag.split('-').next().unwrap_or_default(),
        "ar" | "ckb" | "dv" | "fa" | "he" | "ks" | "ps" | "sd" | "ug" | "ur" | "yi"
    )
}

/// The interface language as the two-letter ISO 639-1 code a DVD's menus
/// are chosen by. Languages without one use the language discs sold where
/// they're spoken most likely have: Spanish for Asturian, Italian for
/// Friulian, and Hindi for Bodo and Maithili.
pub fn dvd_language() -> &'static str {
    let tag = ACTIVE.get().copied().unwrap_or_default().tag();
    iso_639_1(tag)
}

fn iso_639_1(tag: &'static str) -> &'static str {
    match tag.split('-').next().unwrap_or_default() {
        "" => "en",
        "fil" => "tl",
        "ast" => "es",
        "fur" => "it",
        "brx" | "mai" => "hi",
        primary => primary,
    }
}

/// Match regional variants of supported languages. An explicit English
/// preference wins over later translations. Traditional and Simplified
/// Chinese, Brazilian and European Portuguese, and Spain's and Latin
/// America's Spanish are told apart by script or region, and Valencian from
/// Catalan by its variant. Kashmiri in Devanagari is passed over, since the
/// catalog is in Perso-Arabic script.
fn select<'a>(preferences: impl IntoIterator<Item = &'a str>) -> Language {
    preferences
        .into_iter()
        .find_map(|tag| {
            let tag = tag.to_ascii_lowercase();
            // POSIX locales put a variant or script after `@`, as in
            // `ca_ES.UTF-8@valencia` or `ks_IN@devanagari`.
            let (locale, modifier) = tag.split_once('@').unwrap_or((&tag, ""));
            let mut parts = locale.split('.').next()?.split(['-', '_']);
            let primary = parts.next()?;
            let rest: Vec<&str> = parts
                .chain([modifier])
                .filter(|part| !part.is_empty())
                .collect();
            let region = rest
                .iter()
                .find(|part| {
                    part.len() == 2 || (part.len() == 3 && part.bytes().all(|b| b.is_ascii_digit()))
                })
                .copied();
            let wanted = match primary {
                "en" | "c" | "posix" => return Some(Language::English),
                "zh" if rest.contains(&"hant") || matches!(region, Some("tw" | "hk" | "mo")) => {
                    "zh-hant"
                }
                "zh" => "zh-hans",
                "ca" if rest.contains(&"valencia") => "ca-es-valencia",
                "ks" if rest
                    .iter()
                    .any(|part| matches!(*part, "deva" | "devanagari")) =>
                {
                    return None;
                }
                "pt" if matches!(
                    region,
                    Some(
                        "pt" | "ao" | "mz" | "cv" | "gw" | "st" | "tl" | "lu" | "ch" | "gq" | "mo"
                    )
                ) =>
                {
                    "pt-pt"
                }
                "pt" => "pt-br",
                "es" if region.is_some_and(|region| region != "es" && region != "gq") => "es-419",
                "no" | "nb" => "nb",
                "tl" | "fil" => "fil",
                "iw" => "he",
                "in" => "id",
                other => other,
            };
            Language::ALL
                .iter()
                .copied()
                .find(|language| language.tag().eq_ignore_ascii_case(wanted))
        })
        .unwrap_or(Language::English)
}

#[cfg(target_os = "macos")]
fn system_languages() -> Vec<String> {
    use objc2::rc::autoreleasepool;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use std::ffi::{CStr, c_char};

    autoreleasepool(|_| {
        // NSLocale returns a live NSArray<NSString *> within the autorelease pool.
        unsafe {
            let list: *mut AnyObject = msg_send![class!(NSLocale), preferredLanguages];
            if list.is_null() {
                return Vec::new();
            }
            let count: usize = msg_send![list, count];
            (0..count)
                .filter_map(|index| {
                    let language: *mut AnyObject = msg_send![list, objectAtIndex: index];
                    let utf8: *const c_char = msg_send![language, UTF8String];
                    (!utf8.is_null()).then(|| CStr::from_ptr(utf8).to_string_lossy().into_owned())
                })
                .collect()
        }
    })
}

#[cfg(windows)]
fn system_languages() -> Vec<String> {
    use windows::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
    use windows::core::PWSTR;

    let (mut count, mut size) = (0, 0);
    // The first call measures the double-NUL-terminated UTF-16 list. The
    // second receives a buffer of that size, in UTF-16 code units.
    unsafe {
        if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, None, &mut size).is_err() {
            return Vec::new();
        }
        let mut buffer = vec![0; size as usize];
        if GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            Some(PWSTR(buffer.as_mut_ptr())),
            &mut size,
        )
        .is_err()
        {
            return Vec::new();
        }
        buffer
            .split(|&unit| unit == 0)
            .take(count as usize)
            .map(String::from_utf16_lossy)
            .collect()
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn system_languages() -> Vec<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|key| std::env::var(key).ok())
        .find(|value| !value.is_empty())
        .into_iter()
        .collect()
}

pub fn is_english() -> bool {
    ACTIVE
        .get()
        .is_none_or(|&language| language == Language::English)
}

fn translate(catalog: Option<&'static Catalog>, source: &'static str) -> &'static str {
    catalog
        .and_then(|catalog| catalog.get(source))
        .map_or(source, String::as_str)
}

pub fn tr(source: &'static str) -> &'static str {
    translate(ACTIVE.get().and_then(|language| language.catalog()), source)
}

/// Interpolate numbered placeholders in the translated template in one pass.
/// Values are copied verbatim, including any braces they contain.
pub fn trf(source: &'static str, values: &[&dyn Display]) -> String {
    interpolate(tr(source), values)
}

fn interpolate(template: &str, values: &[&dyn Display]) -> String {
    use std::fmt::Write as _;
    let mut output = String::with_capacity(template.len());
    for (text, index) in placeholders(template) {
        match index.and_then(|index| values.get(index)) {
            Some(value) => write!(output, "{value}").expect("writing to a String"),
            None => output.push_str(text),
        }
    }
    output
}

/// Yield literal text and numbered placeholders as borrowed slices.
fn placeholders(mut remaining: &str) -> impl Iterator<Item = (&str, Option<usize>)> {
    std::iter::from_fn(move || {
        if remaining.is_empty() {
            return None;
        }
        let (text, index) = match remaining.find('{') {
            Some(0) => {
                let end = remaining[1..]
                    .bytes()
                    .take_while(u8::is_ascii_digit)
                    .count()
                    + 1;
                if end > 1
                    && remaining.as_bytes().get(end) == Some(&b'}')
                    && let Ok(index) = remaining[1..end].parse()
                {
                    (&remaining[..=end], Some(index))
                } else {
                    (&remaining[..1], None)
                }
            }
            Some(start) => (&remaining[..start], None),
            None => (remaining, None),
        };
        remaining = &remaining[text.len()..];
        Some((text, index))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proc_macro2::{TokenStream, TokenTree};
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::Path;

    #[test]
    fn right_to_left_languages_mirror_the_layout() {
        for language in [
            Language::Arabic,
            Language::Hebrew,
            Language::Persian,
            Language::Urdu,
            Language::Uyghur,
        ] {
            assert!(is_right_to_left(language.tag()), "{}", language.tag());
        }
        for language in [
            Language::English,
            Language::System,
            Language::Swahili,
            Language::Amharic,
        ] {
            assert!(!is_right_to_left(language.tag()), "{}", language.tag());
        }
        assert!(is_right_to_left("ks-Arab"));
        assert!(!is_right_to_left("ca-ES-valencia"));
    }

    #[test]
    fn language_search_finds_a_language_by_tag_native_name_or_english_name() {
        for query in ["ja", "JA", "japan", "Japanese", "日本"] {
            assert_eq!(search(query).first(), Some(&Language::Japanese), "{query}");
        }
        assert_eq!(search("deutsch").first(), Some(&Language::German));
        assert_eq!(search("pt-br").first(), Some(&Language::Portuguese));
        // A word inside a name counts, ahead of letters inside a word.
        assert_eq!(
            search("traditional").first(),
            Some(&Language::ChineseTraditional)
        );
        let portuguese = search("portug");
        assert!(portuguese.contains(&Language::Portuguese));
        assert!(portuguese.contains(&Language::PortuguesePortugal));
        assert!(search("klingon").is_empty());
    }

    #[test]
    fn an_empty_language_search_lists_system_then_every_language_by_english_name() {
        let all = search("  ");
        assert_eq!(all.len(), Language::ALL.len());
        assert_eq!(all[0], Language::System);
        assert!(
            all[1..]
                .windows(2)
                .all(|pair| pair[0].english_name().to_lowercase()
                    <= pair[1].english_name().to_lowercase())
        );
        let english: BTreeSet<_> = Language::ALL.iter().map(|l| l.english_name()).collect();
        assert_eq!(
            english.len(),
            Language::ALL.len(),
            "English names are unique"
        );
    }

    fn collect_calls(tokens: TokenStream, keys: &mut BTreeSet<String>) {
        let mut tokens = tokens.into_iter().peekable();
        while let Some(token) = tokens.next() {
            match token {
                TokenTree::Group(group) => collect_calls(group.stream(), keys),
                TokenTree::Ident(name) if name == "tr" || name == "trf" => {
                    if let Some(TokenTree::Group(group)) = tokens.peek()
                        && group.delimiter() == proc_macro2::Delimiter::Parenthesis
                        && let Some(TokenTree::Literal(literal)) = group.stream().into_iter().next()
                        && let Ok(literal) = syn::parse_str::<syn::LitStr>(&literal.to_string())
                    {
                        keys.insert(literal.value());
                    }
                }
                _ => {}
            }
        }
    }

    fn collect_source(dir: &Path, keys: &mut BTreeSet<String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                collect_source(&path, keys);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let source = fs::read_to_string(&path).unwrap();
                let tokens = source
                    .parse()
                    .unwrap_or_else(|err| panic!("{}: {err}", path.display()));
                collect_calls(tokens, keys);
            }
        }
    }

    fn slots(text: &str) -> Vec<usize> {
        let mut slots: Vec<_> = placeholders(text).filter_map(|(_, index)| index).collect();
        slots.sort_unstable();
        slots
    }

    #[test]
    fn catalogs_cover_the_source_and_have_matching_placeholders() {
        let mut keys = BTreeSet::new();
        collect_source(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut keys,
        );
        assert!(keys.contains("Appearance"));
        for &language in Language::ALL {
            let Some(catalog) = language.catalog() else {
                continue;
            };
            let catalog_keys = catalog.keys().cloned().collect::<BTreeSet<_>>();
            assert_eq!(
                keys,
                catalog_keys,
                "{language:?}: missing {:?}, stale {:?}",
                keys.difference(&catalog_keys).collect::<Vec<_>>(),
                catalog_keys.difference(&keys).collect::<Vec<_>>(),
            );
            for (source, localized) in catalog {
                assert!(!localized.trim().is_empty(), "{language:?}: {source}");
                assert_eq!(slots(source), slots(localized), "{language:?}: {source}");
                // mpv options in examples are typed as written: never translated.
                for option in ["interpolation=yes", "video-sync=display-resample"] {
                    assert!(
                        !source.contains(option) || localized.contains(option),
                        "{language:?}: {source} must keep {option}"
                    );
                }
            }
        }
    }

    #[test]
    fn translations_fall_back_to_the_english_source() {
        assert_eq!(translate(None, "Example"), "Example");
        assert_eq!(translate(Language::French.catalog(), "Example"), "Example");
        assert_ne!(
            translate(Language::French.catalog(), "Appearance"),
            "Appearance"
        );
    }

    #[test]
    fn replaces_reordered_and_repeated_placeholders_without_reparsing_values() {
        assert_eq!(
            interpolate("{1} → {0} ({1})", &[&"a {1}", &"b"]),
            "b → a {1} (b)"
        );
        assert_eq!(interpolate("{{label}} {12} {", &[]), "{{label}} {12} {");
    }

    #[test]
    fn uses_the_first_supported_system_language() {
        assert_eq!(select(["eo-001", "pt-BR", "fr"]), Language::Portuguese);
        assert_eq!(select(["ja-JP"]), Language::Japanese);
        assert_eq!(select(["de_DE.UTF-8@euro"]), Language::German);
        assert_eq!(select(["zh-Hans-SG"]), Language::Chinese);
        assert_eq!(select(["zh_TW"]), Language::ChineseTraditional);
        assert_eq!(select(["zh-Hant-HK"]), Language::ChineseTraditional);
        assert_eq!(select(["en-US", "ru-RU"]), Language::English);
        assert_eq!(select(["C.UTF-8"]), Language::English);
        assert_eq!(select(["sv-SE"]), Language::Swedish);
        assert_eq!(select(["pt-PT"]), Language::PortuguesePortugal);
        assert_eq!(select(["pt"]), Language::Portuguese);
        assert_eq!(select(["es-MX"]), Language::SpanishLatinAmerica);
        assert_eq!(select(["es-419"]), Language::SpanishLatinAmerica);
        assert_eq!(select(["es-ES"]), Language::Spanish);
        assert_eq!(select(["es"]), Language::Spanish);
        assert_eq!(select(["no-NO"]), Language::NorwegianBokmal);
        assert_eq!(select(["nn"]), Language::NorwegianNynorsk);
        assert_eq!(select(["fil-PH"]), Language::Filipino);
        assert_eq!(select(["ar-EG"]), Language::Arabic);
        assert_eq!(select(["sr-Cyrl-RS"]), Language::Serbian);
        assert_eq!(select(["yo-NG", "eo"]), Language::English);
    }

    #[test]
    fn matches_the_regional_languages_vlc_has() {
        assert_eq!(select(["ast"]), Language::Asturian);
        assert_eq!(select(["ast-ES"]), Language::Asturian);
        assert_eq!(select(["an_ES.UTF-8"]), Language::Aragonese);
        assert_eq!(select(["co-FR"]), Language::Corsican);
        assert_eq!(select(["fur-IT"]), Language::Friulian);
        assert_eq!(select(["wa_BE.UTF-8"]), Language::Walloon);
        assert_eq!(select(["brx-IN"]), Language::Bodo);
        assert_eq!(select(["mai"]), Language::Maithili);
        assert_eq!(select(["mai-NP"]), Language::Maithili);
        assert_eq!(select(["ks"]), Language::Kashmiri);
        assert_eq!(select(["ks-Arab"]), Language::Kashmiri);
        assert_eq!(select(["ks-IN"]), Language::Kashmiri);
        assert_eq!(select(["ks-Arab-IN"]), Language::Kashmiri);
        assert_eq!(select(["ks_IN.UTF-8"]), Language::Kashmiri);
        assert_eq!(select(["ks-Deva-IN", "hi-IN"]), Language::Hindi);
        assert_eq!(select(["ks_IN@devanagari"]), Language::English);
    }

    #[test]
    fn tells_valencian_from_catalan() {
        assert_eq!(select(["ca-ES-valencia"]), Language::Valencian);
        assert_eq!(select(["ca-valencia"]), Language::Valencian);
        assert_eq!(select(["ca-ES@valencia"]), Language::Valencian);
        assert_eq!(select(["ca_ES.UTF-8@valencia"]), Language::Valencian);
        assert_eq!(select(["ca"]), Language::Catalan);
        assert_eq!(select(["ca-ES"]), Language::Catalan);
        assert_eq!(select(["ca_ES.UTF-8"]), Language::Catalan);
        assert_eq!(select(["ca-AD"]), Language::Catalan);
    }

    #[test]
    fn disc_menus_use_a_two_letter_code() {
        assert_eq!(iso_639_1(Language::System.tag()), "en");
        assert_eq!(iso_639_1(Language::Filipino.tag()), "tl");
        assert_eq!(iso_639_1(Language::PortuguesePortugal.tag()), "pt");
        assert_eq!(iso_639_1(Language::Valencian.tag()), "ca");
        assert_eq!(iso_639_1(Language::Aragonese.tag()), "an");
        assert_eq!(iso_639_1(Language::Corsican.tag()), "co");
        assert_eq!(iso_639_1(Language::Walloon.tag()), "wa");
        assert_eq!(iso_639_1(Language::Kashmiri.tag()), "ks");
        assert_eq!(iso_639_1(Language::Asturian.tag()), "es");
        assert_eq!(iso_639_1(Language::Friulian.tag()), "it");
        assert_eq!(iso_639_1(Language::Bodo.tag()), "hi");
        assert_eq!(iso_639_1(Language::Maithili.tag()), "hi");
        for &language in Language::ALL {
            let code = iso_639_1(language.tag());
            assert!(
                code.len() == 2 && code.bytes().all(|b| b.is_ascii_lowercase()),
                "{language:?}: {code}"
            );
        }
    }
}
