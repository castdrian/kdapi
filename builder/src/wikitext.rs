use regex::Regex;
use std::collections::BTreeMap;
use std::sync::LazyLock;

fn matching_close(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut i = start;
    while i + 1 < bytes.len() {
        match (bytes[i], bytes[i + 1]) {
            (b'{', b'{') => {
                depth += 1;
                i += 2;
            }
            (b'}', b'}') => {
                depth -= 1;
                i += 2;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => i += 1,
        }
    }
    None
}

fn split_top_level(inner: &str) -> Vec<&str> {
    let bytes = inner.as_bytes();
    let mut parts = Vec::new();
    let mut braces = 0i32;
    let mut brackets = 0i32;
    let mut last = 0;
    let mut i = 0;
    while i < bytes.len() {
        let pair = (bytes[i], bytes.get(i + 1).copied().unwrap_or(0));
        match pair {
            (b'{', b'{') => {
                braces += 1;
                i += 2;
                continue;
            }
            (b'}', b'}') => {
                braces -= 1;
                i += 2;
                continue;
            }
            (b'[', b'[') => {
                brackets += 1;
                i += 2;
                continue;
            }
            (b']', b']') => {
                brackets -= 1;
                i += 2;
                continue;
            }
            (b'|', _) if braces == 0 && brackets == 0 => {
                parts.push(&inner[last..i]);
                last = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    parts.push(&inner[last..]);
    parts
}

static INFOBOX_START: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\{\{\s*infobox[ _]").unwrap());

pub struct Infobox {
    pub template: String,
    pub fields: BTreeMap<String, String>,
    pub end: usize,
}

pub fn infobox(text: &str) -> Option<Infobox> {
    let start = INFOBOX_START.find(text)?.start();
    let end = matching_close(text, start)?;
    let inner = &text[start + 2..end - 2];
    let mut parts = split_top_level(inner).into_iter();
    let template = parts.next()?.trim().replace('_', " ").to_lowercase();
    let fields = parts
        .filter_map(|part| {
            let (key, value) = part.split_once('=')?;
            let value = value.trim();
            (!value.is_empty()).then(|| (key.trim().to_lowercase(), value.to_string()))
        })
        .collect();
    Some(Infobox {
        template,
        fields,
        end,
    })
}

pub fn intro(text: &str, after: usize) -> Option<String> {
    text[after..]
        .split("\n\n")
        .flat_map(|block| block.lines())
        .map(str::trim)
        .find(|line| {
            line.starts_with("'''")
                || (!line.is_empty()
                    && !line.starts_with(['{', '<', '[', '|', '=', '!', '*', '#', ':', '}']))
        })
        .map(str::to_string)
}

static COMMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").unwrap());
static REF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<ref[^>/]*/>|<ref[^>]*>.*?</ref>").unwrap());
static INNER_TEMPLATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{\{([^{}]*)\}\}").unwrap());
static LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[\[(?:[^|\]]*\|)?([^\]]*)\]\]").unwrap());
static LINK_TARGET: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[\[([^|\]]+)(?:\|([^\]]*))?\]\]").unwrap());
static EXTERNAL_LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[https?://\S+\s+([^\]]+)\]").unwrap());
static BARE_EXTERNAL_LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[https?://[^\]\s]+\]").unwrap());
static BREAK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>").unwrap());
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
static EMPHASIS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"'{2,}").unwrap());

fn template_text(inner: &str) -> String {
    let parts: Vec<&str> = inner.split('|').map(str::trim).collect();
    let name = parts[0].to_lowercase().replace('_', " ");
    let arg = |i: usize| parts.get(i).copied().unwrap_or("");
    match name.as_str() {
        "small" | "nowrap" | "nobr" | "smaller" | "big" | "lang-ko" => arg(1).to_string(),
        "lang" => arg(2).to_string(),
        "wp" | "w" => parts.last().copied().unwrap_or("").to_string(),
        "cvt" | "convert" => format!("{} {}", arg(1), arg(2)),
        "birth date and age" | "birth date" | "death date and age" | "death date"
        | "start date" | "end date" | "dts" => {
            let numbers: Vec<&str> = parts[1..]
                .iter()
                .copied()
                .filter(|p| !p.contains('=') && p.chars().all(|c| c.is_ascii_digit()))
                .take(3)
                .collect();
            numbers.join("-")
        }
        _ => String::new(),
    }
}

pub fn strip_markup(value: &str) -> String {
    let mut text = COMMENT.replace_all(value, "").into_owned();
    text = REF.replace_all(&text, "").into_owned();
    while INNER_TEMPLATE.is_match(&text) {
        text = INNER_TEMPLATE
            .replace_all(&text, |c: &regex::Captures| template_text(&c[1]))
            .into_owned();
    }
    text = LINK.replace_all(&text, "$1").into_owned();
    text = EXTERNAL_LINK.replace_all(&text, "$1").into_owned();
    text = BARE_EXTERNAL_LINK.replace_all(&text, "").into_owned();
    text = BREAK.replace_all(&text, "\n").into_owned();
    text = TAG.replace_all(&text, "").into_owned();
    text = EMPHASIS.replace_all(&text, "").into_owned();
    text.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&#39;", "'")
        .replace("&quot;", "\"")
}

pub fn plain(value: &str) -> String {
    lines(value).join(", ")
}

fn without_leftovers(line: &str) -> String {
    let line = line.find("[http").map_or(line, |i| &line[..i]);
    line.replace(['{', '}', '[', ']'], "")
}

pub fn lines(value: &str) -> Vec<String> {
    strip_markup(value)
        .lines()
        .map(|line| without_leftovers(line.trim_start_matches(['*', '#', ':', ' '])))
        .map(|line| crate::text::clean(&line))
        .filter(|line| !line.is_empty())
        .collect()
}

pub fn raw_lines(value: &str) -> Vec<String> {
    let without_comments = COMMENT.replace_all(value, "");
    let without_refs = REF.replace_all(&without_comments, "");
    BREAK
        .replace_all(&without_refs, "\n")
        .lines()
        .map(|line| {
            line.trim()
                .trim_start_matches(['*', '#', ':', ' '])
                .trim()
                .to_string()
        })
        .filter(|line| !line.is_empty())
        .collect()
}

pub struct Linked {
    pub target: Option<String>,
    pub text: String,
}

pub fn linked(line: &str) -> Linked {
    let target = LINK_TARGET
        .captures(line)
        .map(|c| c[1].trim().replace('_', " "))
        .filter(|t| !t.contains(':'));
    Linked {
        target,
        text: plain(line),
    }
}

pub struct TemplateCall {
    pub name: String,
    pub args: Vec<String>,
}

pub fn templates(value: &str) -> Vec<TemplateCall> {
    let mut calls = Vec::new();
    let mut rest = value;
    while let Some(start) = rest.find("{{") {
        let Some(end) = matching_close(rest, start) else {
            break;
        };
        let mut parts = split_top_level(&rest[start + 2..end - 2]).into_iter();
        if let Some(name) = parts.next() {
            calls.push(TemplateCall {
                name: name.trim().to_lowercase().replace('_', " "),
                args: parts.map(|a| a.trim().to_string()).collect(),
            });
        }
        rest = &rest[end..];
    }
    calls
}

#[cfg(test)]
mod tests {
    use super::*;

    const PERSON: &str = "{{For|other people}}\n{{Infobox_person\n| image = A.png\n| birth_date  = {{Birth date and age|2003|09|01}}\n| height = {{cvt|173|cm|ftin}}\n| agency = [[Starship Entertainment]] {{small|(2016–present)}}<br>[[Off The Record Entertainment]] {{small|(2018–2021)}}\n| weight = <!--{{cvt||kg|lb}}-->\n}}\n'''An Yujin''' (안유진) is a singer under [[Starship Entertainment]].<ref>x</ref>";

    #[test]
    fn parses_infobox_fields() {
        let found = infobox(PERSON).unwrap();
        assert_eq!(found.template, "infobox person");
        assert_eq!(plain(&found.fields["birth_date"]), "2003-09-01");
        assert_eq!(plain(&found.fields["height"]), "173 cm");
        assert_eq!(plain(&found.fields["weight"]), "");
        assert_eq!(
            lines(&found.fields["agency"]),
            vec![
                "Starship Entertainment (2016–present)",
                "Off The Record Entertainment (2018–2021)"
            ]
        );
        assert_eq!(
            plain(&intro(PERSON, found.end).unwrap()),
            "An Yujin (안유진) is a singer under Starship Entertainment."
        );
    }

    #[test]
    fn reads_link_targets_and_templates() {
        let member = linked("[[Gaeul (IVE)|Gaeul]] {{small|(2021–present)}}");
        assert_eq!(member.target.as_deref(), Some("Gaeul (IVE)"));
        assert_eq!(member.text, "Gaeul (2021–present)");
        let calls = templates("{{Instagram|_yujin_an}}{{Twitter|IVEstarship}}<sup>(Off.)</sup>");
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].name, "instagram");
        assert_eq!(calls[1].args, vec!["IVEstarship"]);
    }
}
