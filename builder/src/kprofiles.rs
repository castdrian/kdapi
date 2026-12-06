use crate::text::{clean, parse_date};
use anyhow::{Result, bail};
use regex::Regex;
use scraper::Html;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::LazyLock;
use std::thread::sleep;
use std::time::Duration;

const API: &str = "https://kprofiles.com/wp-json/wp/v2/posts";
const USER_AGENT: &str = "kdapi/1.0 (https://github.com/castdrian/kdapi)";
const PROFILE_CATEGORIES: &str = "28,12,741,244,249,442,3386,6660,16738,14331,175364,16739";
const PAGE_SIZE: usize = 100;
const PAUSE: Duration = Duration::from_secs(1);
const ATTEMPTS: u32 = 8;
const MAX_DELAY: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Block {
    pub heading: Option<String>,
    pub fields: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Post {
    pub link: String,
    pub title: String,
    pub subject: String,
    pub group: bool,
    pub debut: Option<String>,
    #[serde(default)]
    pub agency: Option<String>,
    pub fields: BTreeMap<String, String>,
    pub members: Vec<Block>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub fetched_at: String,
    pub posts: Vec<Post>,
}

static BREAKS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>|</(p|h\d|div|li|tr)>").unwrap());
static SCRIPTS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<(script|style)[^>]*>.*?</(script|style)>").unwrap());
static LABEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([A-Z][^:：]{0,45})[:：]\s*(.*)$").unwrap());
static DEBUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)debuted\s+(?:on|in)\s+([A-Z][a-z]+\.?\s+\d{1,2},?\s+\d{4}|[A-Z][a-z]+\s+\d{4}|\d{4})",
    )
    .unwrap()
});
static AGENCY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bunder\s+((?:[A-Z0-9][\w&.'’+-]*\s?){1,5})").unwrap());
static TITLE_SUFFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\s*(members?\s+)?profiles?(\s*(and|&)\s*facts)?\s*:?\s*$").unwrap()
});

fn plain_lines(html: &str) -> Vec<String> {
    let without_scripts = SCRIPTS.replace_all(html, "");
    let marked = BREAKS.replace_all(&without_scripts, "\n$0");
    let text: String = Html::parse_fragment(&marked)
        .root_element()
        .text()
        .collect();
    text.lines()
        .map(clean)
        .filter(|line| !line.is_empty())
        .collect()
}

fn is_end_marker(line: &str) -> bool {
    let lower = line.to_lowercase();
    lower.starts_with("made by")
        || lower.starts_with("profile made by")
        || (lower.starts_with("note") && lower.contains("copy"))
}

fn canonical_label(label: &str) -> Option<&'static str> {
    let lower = label.trim().to_lowercase();
    let key = match lower.as_str() {
        "stage name" => "stage",
        "birth name" | "real name" => "birth",
        "stage / birth name" | "stage name / birth name" | "stage/birth name" => "stage_birth",
        "english name" => "english",
        "korean name" => "korean",
        "japanese name" => "japanese",
        "chinese name" => "chinese",
        "position" | "position(s)" | "positions" => "positions",
        "birthday" | "birthdate" | "date of birth" | "birth date" => "birthday",
        "zodiac sign" => "zodiac",
        "height" => "height",
        "weight" => "weight",
        "blood type" => "blood",
        "mbti" | "mbti type" => "mbti",
        "nationality" => "nationality",
        "representative color" | "representative colour" => "color",
        "instagram" => "instagram",
        "x" | "twitter" | "x (twitter)" | "x(twitter)" => "x",
        "tiktok" => "tiktok",
        "youtube" => "youtube",
        "weibo" => "weibo",
        "spotify" => "spotify",
        "soundcloud" => "soundcloud",
        "facebook" => "facebook",
        "fancafe" => "fancafe",
        _ if lower.ends_with("fandom name") => "fandom",
        _ => return None,
    };
    Some(key)
}

fn starts_profile(key: &str) -> bool {
    matches!(key, "stage" | "birth" | "stage_birth")
}

fn usable(value: &str) -> Option<String> {
    let value = clean(value.trim_end_matches('*').trim());
    let lower = value.to_lowercase();
    if value.is_empty() || matches!(lower.as_str(), "n/a" | "na" | "-" | "unknown" | "tba" | "?") {
        return None;
    }
    Some(value)
}

pub fn subject(title: &str) -> String {
    clean(&TITLE_SUFFIX.replace(title, ""))
}

pub fn parse(link: &str, title: &str, html: &str) -> Option<Post> {
    let lines = plain_lines(html);
    let mut fields = BTreeMap::new();
    let mut members: Vec<Block> = Vec::new();
    let mut debut = None;
    let mut agency = None;
    let mut previous: Option<String> = None;
    let mut seen: Vec<&str> = Vec::new();
    for line in &lines {
        if is_end_marker(line) {
            break;
        }
        if line.starts_with(['–', '-', '•']) {
            previous = None;
            continue;
        }
        if debut.is_none()
            && let Some(found) = DEBUT.captures(line)
        {
            debut = parse_date(&found[1]);
        }
        if agency.is_none()
            && members.is_empty()
            && line.contains(" is ")
            && let Some(found) = AGENCY.captures(line)
        {
            agency = Some(found[1].trim().trim_end_matches(['.', ',']).to_string());
        }
        let Some(captures) = LABEL.captures(line) else {
            previous = Some(line.clone());
            continue;
        };
        let Some(key) = canonical_label(&captures[1]) else {
            previous = None;
            continue;
        };
        let value = usable(&captures[2]);
        let opens_block = starts_profile(key)
            && (members.is_empty()
                || previous.is_some()
                || seen.contains(&key)
                || (key != "birth" && seen.iter().any(|k| starts_profile(k))));
        if opens_block {
            seen.clear();
            members.push(Block {
                heading: previous
                    .take()
                    .filter(|h| h.len() <= 60 && !h.ends_with(':')),
                fields: BTreeMap::new(),
            });
        }
        if !members.is_empty() {
            seen.push(key);
        }
        previous = None;
        let Some(value) = value else {
            continue;
        };
        let target = match members.last_mut() {
            Some(member) if !matches!(key, "fandom") => &mut member.fields,
            _ => &mut fields,
        };
        target.entry(key.to_string()).or_insert(value);
    }
    if members.is_empty() {
        return None;
    }
    let lower_title = title.to_lowercase();
    Some(Post {
        link: link.to_string(),
        title: title.to_string(),
        subject: subject(title),
        group: lower_title.contains("members") || members.len() > 1,
        debut,
        agency,
        fields,
        members,
    })
}

fn request(http: &reqwest::blocking::Client, page: usize) -> Result<Option<Vec<Value>>> {
    let page_text = page.to_string();
    let size = PAGE_SIZE.to_string();
    let params = [
        ("categories", PROFILE_CATEGORIES),
        ("per_page", size.as_str()),
        ("page", page_text.as_str()),
        ("orderby", "id"),
        ("order", "asc"),
        ("_fields", "link,title,content"),
    ];
    let mut delay = Duration::from_secs(2);
    for attempt in 1..=ATTEMPTS {
        match http.get(API).query(&params).send() {
            Ok(r) if r.status().is_success() => {
                let body = r.text()?;
                let start = body.find(['[', '{']).unwrap_or(0);
                match serde_json::from_str(&body[start..]) {
                    Ok(posts) => return Ok(Some(posts)),
                    Err(e) => eprintln!("kprofiles sent unreadable json (attempt {attempt}): {e}"),
                }
            }
            Ok(r) if r.status() == 400 => return Ok(None),
            Ok(r) => eprintln!("kprofiles returned {} (attempt {attempt})", r.status()),
            Err(e) => eprintln!("kprofiles request failed (attempt {attempt}): {e}"),
        }
        sleep(delay);
        delay = (delay * 2).min(MAX_DELAY);
    }
    bail!("kprofiles kept failing")
}

fn decode_title(raw: &str) -> String {
    clean(
        &Html::parse_fragment(raw)
            .root_element()
            .text()
            .collect::<String>(),
    )
}

pub fn fetch() -> Result<Snapshot> {
    let http = reqwest::blocking::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(120))
        .build()?;
    let mut posts = Vec::new();
    for page in 1.. {
        let Some(batch) = request(&http, page)? else {
            break;
        };
        if batch.is_empty() {
            break;
        }
        let count = batch.len();
        posts.extend(batch.iter().filter_map(|raw| {
            parse(
                raw["link"].as_str()?,
                &decode_title(raw["title"]["rendered"].as_str()?),
                raw["content"]["rendered"].as_str()?,
            )
        }));
        if count < PAGE_SIZE {
            break;
        }
        if page % 10 == 0 {
            eprintln!("kprofiles: {} profiles after {page} pages", posts.len());
        }
        sleep(PAUSE);
    }
    posts.sort_by(|a, b| a.link.cmp(&b.link));
    Ok(Snapshot {
        fetched_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        posts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const IVE: &str = "<p>IVE Members Profile and Facts:<br>IVE (아이브) is a 6-member South Korean girl group under STARSHIP Entertainment, consisting of An Yujin. They debuted on December 1, 2021, with ELEVEN.</p><p>IVE Official Fandom Name: DIVE<br>IVE Official Color: N/A</p><p>Official SNS:<br>Instagram: @IVEstarship / @minivestarship</p><p><strong>IVE Member Profiles:</strong><br><strong>An Yujin</strong></p><p>Stage / Birth Name: An Yu-jin (안유진)<br>English Name: Eugene An<br>Position(s): Leader, Main Vocalist<br>Birthday: September 1, 2003<br>Height: 173 cm (5&#8217;8&#8243;)<br>MBTI Type: ISTP<br>Representative Color: Purple*<br>Instagram: @_yujin_an</p><p>Yujin Facts:<br>– She was born in Daejeon.<br>– Stage Name: not a field</p><p><strong>Gaeul</strong></p><p>Stage Name: Gaeul (가을)<br>Birth Name: Kim Ga-eul (김가을)<br>Birthday: September 24, 2002<br>MBTI Type: N/A</p><p>Note: Please don&#8217;t copy-paste the content of this page.</p><p>Stage Name: After the note</p>";

    #[test]
    fn parses_group_posts() {
        let post = parse(
            "https://kprofiles.com/ive-members-profile/",
            "IVE Members Profile",
            IVE,
        )
        .unwrap();
        assert!(post.group);
        assert_eq!(post.subject, "IVE");
        assert_eq!(post.debut.as_deref(), Some("2021-12-01"));
        assert_eq!(post.agency.as_deref(), Some("STARSHIP Entertainment"));
        assert_eq!(post.fields["fandom"], "DIVE");
        assert_eq!(post.members.len(), 2);
        let yujin = &post.members[0];
        assert_eq!(yujin.heading.as_deref(), Some("An Yujin"));
        assert_eq!(yujin.fields["stage_birth"], "An Yu-jin (안유진)");
        assert_eq!(yujin.fields["positions"], "Leader, Main Vocalist");
        assert_eq!(yujin.fields["mbti"], "ISTP");
        assert_eq!(yujin.fields["color"], "Purple");
        assert_eq!(yujin.fields["height"], "173 cm (5’8″)");
        let gaeul = &post.members[1];
        assert_eq!(gaeul.heading.as_deref(), Some("Gaeul"));
        assert_eq!(gaeul.fields["birth"], "Kim Ga-eul (김가을)");
        assert!(!gaeul.fields.contains_key("mbti"));
    }

    #[test]
    fn strips_title_suffixes() {
        assert_eq!(
            subject("Seungi (Girls Frontier, Pink Punk) Profile and Facts"),
            "Seungi (Girls Frontier, Pink Punk)"
        );
        assert_eq!(subject("MIMI Profile & Facts"), "MIMI");
        assert_eq!(subject("BABYMONSTER Members Profile"), "BABYMONSTER");
    }
}
