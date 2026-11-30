//! Desktop interface strings keyed by their English source text.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Display;
use std::sync::OnceLock;

type Catalog = BTreeMap<String, String>;

macro_rules! languages {
    ($( $variant:ident, $tag:literal, $autonym:literal; )+) => {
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

            fn dvd_language(self) -> &'static str {
                match self {
                    Self::System | Self::English => "en",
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
    Spanish, "es", "Español";
    French, "fr", "Français";
    German, "de", "Deutsch";
    Portuguese, "pt-BR", "Português (Brasil)";
    Italian, "it", "Italiano";
    Japanese, "ja", "日本語";
    Chinese, "zh-Hans", "简体中文";
    Korean, "ko", "한국어";
    Russian, "ru", "Русский";
    Dutch, "nl", "Nederlands";
}

static ACTIVE: OnceLock<Language> = OnceLock::new();

pub fn init(preference: Language) {
    ACTIVE.get_or_init(|| match preference {
        Language::System => select(system_languages().iter().map(String::as_str)),
        language => language,
    });
}

pub fn dvd_language() -> &'static str {
    ACTIVE.get().copied().unwrap_or_default().dvd_language()
}

/// Match regional variants of supported languages. An explicit English
/// preference wins over later translations. Traditional Chinese is separate.
fn select<'a>(preferences: impl IntoIterator<Item = &'a str>) -> Language {
    preferences
        .into_iter()
        .find_map(|tag| {
            let tag = tag.split(['.', '@']).next()?.to_ascii_lowercase();
            let mut parts = tag.split(['-', '_']);
            Some(match parts.next()? {
                "en" | "c" | "posix" => Language::English,
                "es" => Language::Spanish,
                "fr" => Language::French,
                "de" => Language::German,
                "pt" => Language::Portuguese,
                "it" => Language::Italian,
                "ja" => Language::Japanese,
                "zh" => match parts.next() {
                    Some("hans") => Language::Chinese,
                    Some("hant" | "tw" | "hk" | "mo") => return None,
                    _ => Language::Chinese,
                },
                "ko" => Language::Korean,
                "ru" => Language::Russian,
                "nl" => Language::Dutch,
                _ => return None,
            })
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
        assert_eq!(select(["sv-SE", "pt-BR", "fr"]), Language::Portuguese);
        assert_eq!(select(["ja-JP"]), Language::Japanese);
        assert_eq!(select(["de_DE.UTF-8@euro"]), Language::German);
        assert_eq!(select(["zh-Hans-SG"]), Language::Chinese);
        assert_eq!(select(["zh_TW", "ko-KR"]), Language::Korean);
        assert_eq!(select(["en-US", "ru-RU"]), Language::English);
        assert_eq!(select(["C.UTF-8"]), Language::English);
        assert_eq!(select(["sv-SE"]), Language::English);
    }
}
