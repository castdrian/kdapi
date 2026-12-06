use regex::Regex;
use std::sync::LazyLock;

pub fn clean(text: &str) -> String {
    text.replace(['\u{200B}', '\u{200C}', '\u{200D}', '\u{FEFF}'], "")
        .replace('\u{00A0}', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn non_empty(text: &str) -> Option<String> {
    let cleaned = clean(text);
    match cleaned.as_str() {
        "" | "-" | "?" | "N/A" | "n/a" | "Unknown" | "unknown" => None,
        _ => Some(cleaned),
    }
}

pub fn strip_label(text: &str) -> String {
    clean(text).trim_end_matches([':', '：']).trim().to_string()
}

fn month_number(name: &str) -> Option<u32> {
    let lower = name.to_ascii_lowercase();
    let prefix = lower.get(..3)?;
    let months = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    months
        .iter()
        .position(|m| *m == prefix)
        .map(|i| i as u32 + 1)
}

static MONTH_DAY_YEAR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"([A-Za-z]{3,9})\.?\s+(\d{1,2})(?:st|nd|rd|th)?,?\s*(\d{4})").unwrap()
});
static MONTH_YEAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([A-Za-z]{3,9})\.?\s+(\d{4})").unwrap());
static ISO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d{4})[-./](\d{1,2})[-./](\d{1,2})").unwrap());
static YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(1[89]\d{2}|20\d{2})\b").unwrap());

fn valid(year: u32, month: u32, day: u32) -> Option<String> {
    chrono::NaiveDate::from_ymd_opt(year as i32, month, day)
        .map(|d| d.format("%Y-%m-%d").to_string())
}

pub fn parse_date(text: &str) -> Option<String> {
    if let Some(c) = MONTH_DAY_YEAR.captures(text)
        && let Some(month) = month_number(&c[1])
    {
        return valid(c[3].parse().ok()?, month, c[2].parse().ok()?);
    }
    if let Some(c) = ISO.captures(text) {
        return valid(c[1].parse().ok()?, c[2].parse().ok()?, c[3].parse().ok()?);
    }
    if let Some(c) = MONTH_YEAR.captures(text)
        && let Some(month) = month_number(&c[1])
    {
        return Some(format!("{}-{:02}", &c[2], month));
    }
    YEAR.captures(text).map(|c| c[1].to_string())
}

pub fn parse_period(text: &str) -> (Option<String>, Option<String>) {
    const SEPARATORS: [char; 3] = ['-', '~', '–'];
    let (start, end) = match text.find(SEPARATORS) {
        Some(i) => (&text[..i], Some(text[i..].trim_start_matches(SEPARATORS))),
        None => (text, None),
    };
    let end = end
        .filter(|e| !e.to_ascii_lowercase().contains("present"))
        .and_then(parse_date);
    (parse_date(start), end)
}

static CM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+(?:\.\d+)?)\s*cm").unwrap());
static KG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+(?:\.\d+)?)\s*kg").unwrap());
static ORDINAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+)(?:st|nd|rd|th)").unwrap());

pub fn parse_cm(text: &str) -> Option<f64> {
    CM.captures(&clean(text))
        .and_then(|c| c[1].parse().ok())
        .filter(|v| *v > 50.0 && *v < 250.0)
}

pub fn parse_kg(text: &str) -> Option<f64> {
    KG.captures(&clean(text))
        .and_then(|c| c[1].parse().ok())
        .filter(|v| *v > 20.0 && *v < 250.0)
}

pub fn parse_rank(text: &str) -> Option<u32> {
    ORDINAL.captures(text).and_then(|c| c[1].parse().ok())
}

pub fn parse_compact_number(text: &str) -> Option<u32> {
    let cleaned = clean(text).replace(',', "").to_ascii_lowercase();
    let (number, multiplier) = match cleaned.chars().last()? {
        'k' => (&cleaned[..cleaned.len() - 1], 1_000.0),
        'm' => (&cleaned[..cleaned.len() - 1], 1_000_000.0),
        _ => (cleaned.as_str(), 1.0),
    };
    number
        .parse::<f64>()
        .ok()
        .map(|n| (n * multiplier).round() as u32)
}

pub fn split_list(text: &str) -> Vec<String> {
    text.split([',', '•', '·', ';', '/'])
        .filter_map(non_empty)
        .collect()
}

pub fn slug_from_url(url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next()?;
    let slug = path.trim_end_matches('/').rsplit('/').next()?;
    (!slug.is_empty()).then(|| slug.to_string())
}

pub fn social_key(url: &str) -> Option<(&'static str, String)> {
    let parsed = reqwest::Url::parse(url).ok()?;
    let host = parsed
        .host_str()?
        .trim_start_matches("www.")
        .trim_start_matches("m.");
    let key = match host {
        h if h.ends_with("instagram.com") => "instagram",
        h if h == "twitter.com" || h == "x.com" => "x",
        h if h.ends_with("youtube.com") || h == "youtu.be" => "youtube",
        h if h.ends_with("tiktok.com") => "tiktok",
        h if h.ends_with("spotify.com") => "spotify",
        h if h.ends_with("deezer.com") => "deezer",
        h if h.ends_with("facebook.com") => "facebook",
        h if h.starts_with("weibo.") => "weibo",
        h if h.ends_with("cafe.daum.net") => "fancafe",
        h if h.ends_with("weverse.io") => "weverse",
        h if h.ends_with("soundcloud.com") => "soundcloud",
        h if h.ends_with("naver.com") => "naver",
        h if h.ends_with("vlive.tv") => "vlive",
        h if h.ends_with("kpopping.com")
            || h.ends_with("discord.gg")
            || h.ends_with("google.com") =>
        {
            return None;
        }
        _ => "website",
    };
    let mut clean_url = parsed.clone();
    if key != "youtube" && key != "naver" {
        clean_url.set_query(None);
    }
    clean_url.set_fragment(None);
    Some((key, clean_url.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dates() {
        assert_eq!(parse_date("Apr 11, 2000").as_deref(), Some("2000-04-11"));
        assert_eq!(parse_date("Nov 17, 2020").as_deref(), Some("2020-11-17"));
        assert_eq!(parse_date("2019").as_deref(), Some("2019"));
        assert_eq!(parse_date("2021.03.04").as_deref(), Some("2021-03-04"));
        assert_eq!(parse_date("Feb 30, 2020"), None);
    }

    #[test]
    fn parses_periods() {
        assert_eq!(
            parse_period("Jan 1, 2016-present"),
            (Some("2016-01-01".into()), None)
        );
        assert_eq!(
            parse_period("Mar 2, 2015-Jun 1, 2019"),
            (Some("2015-03-02".into()), Some("2019-06-01".into()))
        );
    }

    #[test]
    fn parses_measurements() {
        assert_eq!(parse_cm("5'6\" (168\u{a0}cm)"), Some(168.0));
        assert_eq!(parse_kg("99.2 lbs (45 kg)"), Some(45.0));
        assert_eq!(parse_rank("24th"), Some(24));
        assert_eq!(parse_compact_number("9.1K"), Some(9100));
    }

    #[test]
    fn classifies_socials() {
        assert_eq!(
            social_key("https://www.instagram.com/aespa_official/?hl=en"),
            Some((
                "instagram",
                "https://www.instagram.com/aespa_official/".into()
            ))
        );
        assert_eq!(social_key("https://kpopping.com/x"), None);
    }
}
