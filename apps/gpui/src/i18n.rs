//! Use the desktop catalogs directly. The running app keeps the language it
//! opened with. Settings can save a different choice for the next start.
use std::{
    collections::HashMap,
    sync::{LazyLock, OnceLock},
};

type Catalog = HashMap<&'static str, String>;

// Each message in desktop/src/i18n is one JSON string pair on its own line.
// Decode the values with serde so quotes, newlines and Unicode survive.
fn catalog(source: &'static str) -> Catalog {
    source
        .lines()
        .filter_map(|line| {
            let (key, value) = line.trim().strip_prefix('"')?.split_once("\":")?;
            let words = serde_json::from_str(value.trim().trim_end_matches(',')).ok()?;
            Some((key, words))
        })
        .collect()
}

static EN: LazyLock<Catalog> =
    LazyLock::new(|| catalog(include_str!("../../desktop/src/i18n/en.ts")));
static ES: LazyLock<Catalog> =
    LazyLock::new(|| catalog(include_str!("../../desktop/src/i18n/es.ts")));
static ZH: LazyLock<Catalog> =
    LazyLock::new(|| catalog(include_str!("../../desktop/src/i18n/zh.ts")));

pub const LANGUAGES: [&str; 3] = ["en", "es", "zh"];

fn messages(code: &str) -> &'static Catalog {
    match code {
        "es" => &ES,
        "zh" => &ZH,
        _ => &EN,
    }
}

/// Same script and region rules as desktop's catalogFor.
pub fn catalog_for(locale: &str) -> &'static str {
    let locale = locale.to_ascii_lowercase();
    let mut parts = locale.split(['-', '_']);
    match parts.next() {
        Some("es") => "es",
        Some("zh") => {
            let hans = parts.clone().any(|p| p == "hans");
            if !hans && parts.any(|p| matches!(p, "hant" | "tw" | "hk" | "mo")) {
                "en"
            } else {
                "zh"
            }
        }
        _ => "en",
    }
}

static SYSTEM: LazyLock<String> = LazyLock::new(|| sys_locale::get_locale().unwrap_or_default());
static CURRENT: OnceLock<&'static str> = OnceLock::new();

pub fn system() -> &'static str {
    catalog_for(&SYSTEM)
}

pub fn init(saved: Option<&str>) {
    CURRENT.get_or_init(|| saved.map_or_else(system, catalog_for));
}

pub fn current() -> &'static str {
    CURRENT.get().copied().unwrap_or("en")
}

/// The default hour cycle of each catalog, with common regional overrides.
pub fn hour12() -> bool {
    let lang = current();
    if lang == system() {
        let region = SYSTEM.split(['-', '_']).skip(1).find(|s| s.len() == 2);
        match region {
            Some("GB" | "IE" | "ZA") => return false,
            Some("US" | "CO" | "DO" | "PR" | "VE" | "PA" | "SV" | "HN" | "NI" | "PH") => {
                return true;
            }
            _ => {}
        }
    }
    lang == "en"
}

fn lookup(code: &str, key: &str) -> Option<&'static str> {
    messages(code)
        .get(key)
        .or_else(|| EN.get(key))
        .map(String::as_str)
}

pub fn name(code: &str) -> &'static str {
    lookup(code, "language.name").expect("English catalog has language.name")
}

pub fn tr(key: &'static str) -> &'static str {
    lookup(current(), key).unwrap_or(key)
}

/// Substitute once, leaving braces inside the supplied values alone.
pub fn fill(text: &str, vars: &[(&str, &str)]) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, tail)) = rest.split_once('{') {
        let Some((name, after)) = tail.split_once('}') else {
            break;
        };
        out.push_str(before);
        if let Some((_, value)) = vars.iter().find(|(key, _)| *key == name) {
            out.push_str(value);
        } else {
            out.push_str(&rest[before.len()..rest.len() - after.len()]);
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

pub fn plural(key: &str, count: u64) -> &str {
    let form = if count == 1 && current() != "zh" {
        "one"
    } else {
        "other"
    };
    lookup(current(), &format!("{key}#{form}"))
        .or_else(|| lookup(current(), &format!("{key}#other")))
        .unwrap_or(key)
}

pub fn tn(key: &str, count: usize, vars: &[(&str, &str)]) -> String {
    let text = plural(key, count as u64);
    let count = count.to_string();
    let mut values = vec![("count", count.as_str())];
    values.extend_from_slice(vars);
    fill(text, &values)
}
