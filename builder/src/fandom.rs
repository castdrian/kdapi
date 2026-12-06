use crate::model::{
    Color, Country, Fandom, Gender, Group, GroupType, Idol, Member, Names, Socials, Sources, Tenure,
};
use crate::text::{clean, parse_cm, parse_date, parse_kg, parse_period};
use crate::wikitext::{TemplateCall, infobox, intro, lines, linked, plain, raw_lines, templates};
use anyhow::{Result, bail};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::thread::sleep;
use std::time::Duration;

const API: &str = "https://kpop.fandom.com/api.php";
const WIKI: &str = "https://kpop.fandom.com/wiki/";
const USER_AGENT: &str = "kdapi/1.0 (https://github.com/castdrian/kdapi)";
const ATTEMPTS: u32 = 8;
const MAX_DELAY: Duration = Duration::from_secs(60);
const THUMBNAIL_WIDTH: &str = "500";
const EXCLUDED_CATEGORIES: [&str; 4] = [
    "Category:Fictional groups",
    "Category:Fictional characters",
    "Category:Trainee groups",
    "Category:Pre-debut groups",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Female,
    Male,
    Person,
    GirlGroup,
    BoyGroup,
    CoedGroup,
    Group,
}

const TEMPLATES: [&str; 2] = ["Infobox person", "Infobox musical artist"];
const PERFORMER_ROLES: [&str; 5] = ["singers", "rappers", "soloists", "musicians", "idols"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Page {
    pub title: String,
    pub kind: Kind,
    pub template: String,
    pub image: Option<String>,
    pub fields: BTreeMap<String, String>,
    pub intro: Option<String>,
    #[serde(default = "performer_default")]
    pub performer: bool,
}

fn performer_default() -> bool {
    true
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub fetched_at: String,
    pub pages: Vec<Page>,
}

struct RawPage {
    title: String,
    text: Option<String>,
    image: Option<String>,
    categories: Vec<String>,
}

fn request(http: &reqwest::blocking::Client, params: &[(String, String)]) -> Result<Value> {
    let mut delay = Duration::from_secs(2);
    for attempt in 1..=ATTEMPTS {
        match http.get(API).query(params).send() {
            Ok(r) if r.status().is_success() => {
                let json: Value = r.json()?;
                if let Some(error) = json.get("error") {
                    bail!("fandom api error: {error}");
                }
                return Ok(json);
            }
            Ok(r) => eprintln!("fandom api returned {} (attempt {attempt})", r.status()),
            Err(e) => eprintln!("fandom api request failed (attempt {attempt}): {e}"),
        }
        sleep(delay);
        delay = (delay * 2).min(MAX_DELAY);
    }
    bail!("fandom api kept failing")
}

fn absorb(pages: &mut BTreeMap<u64, RawPage>, json: &Value) {
    for page in json["query"]["pages"].as_array().into_iter().flatten() {
        let Some(id) = page["pageid"].as_u64() else {
            continue;
        };
        let entry = pages.entry(id).or_insert_with(|| RawPage {
            title: page["title"].as_str().unwrap_or_default().to_string(),
            text: None,
            image: None,
            categories: Vec::new(),
        });
        if let Some(text) = page["revisions"][0]["slots"]["main"]["content"].as_str() {
            entry.text = Some(text.to_string());
        }
        if let Some(image) = page["thumbnail"]["source"].as_str() {
            entry.image = Some(image.to_string());
        }
        for category in page["categories"].as_array().into_iter().flatten() {
            if let Some(title) = category["title"].as_str() {
                entry.categories.push(title.to_string());
            }
        }
    }
}

fn template_pages(http: &reqwest::blocking::Client, template: &str) -> Result<Vec<RawPage>> {
    let base: Vec<(String, String)> = [
        ("action", "query"),
        ("generator", "embeddedin"),
        ("geinamespace", "0"),
        ("geilimit", "50"),
        ("prop", "revisions|pageimages|categories"),
        ("rvprop", "content"),
        ("rvslots", "main"),
        ("rvsection", "0"),
        ("pithumbsize", THUMBNAIL_WIDTH),
        ("cllimit", "max"),
        ("format", "json"),
        ("formatversion", "2"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .chain([("geititle".to_string(), format!("Template:{template}"))])
    .collect();

    let mut pages = BTreeMap::new();
    let mut continuation: Vec<(String, String)> = Vec::new();
    loop {
        let params: Vec<(String, String)> = base.iter().cloned().chain(continuation).collect();
        let json = request(http, &params)?;
        absorb(&mut pages, &json);
        continuation = match json["continue"].as_object() {
            Some(next) => next
                .iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                .collect(),
            None => break,
        };
    }
    Ok(pages.into_values().collect())
}

fn has_category(categories: &[String], prefix: &str, suffixes: &[&str]) -> bool {
    categories.iter().any(|c| {
        c.strip_prefix("Category:")
            .and_then(|name| name.strip_prefix(prefix))
            .is_some_and(|rest| suffixes.contains(&rest))
    })
}

fn is_birth_category(category: &str) -> bool {
    category
        .strip_prefix("Category:")
        .and_then(|name| name.strip_suffix(" births"))
        .is_some_and(|year| year.len() == 4 && year.chars().all(|c| c.is_ascii_digit()))
}

const GROUP_FORMS: [&str; 4] = ["groups", "duos", "subunits", "bands"];

pub fn classify(template: &str, categories: &[String]) -> Kind {
    let person = template.contains("person") || categories.iter().any(|c| is_birth_category(c));
    if person {
        let gendered = |prefix: &str| {
            categories.iter().any(|c| {
                c.strip_prefix("Category:")
                    .is_some_and(|name| name.starts_with(prefix))
            })
        };
        return match (gendered("Female "), gendered("Male ")) {
            (true, false) => Kind::Female,
            (false, true) => Kind::Male,
            _ => Kind::Person,
        };
    }
    if has_category(categories, "Co-ed ", &GROUP_FORMS) {
        Kind::CoedGroup
    } else if has_category(categories, "Female ", &GROUP_FORMS) {
        Kind::GirlGroup
    } else if has_category(categories, "Male ", &GROUP_FORMS) {
        Kind::BoyGroup
    } else {
        Kind::Group
    }
}

fn is_performer(kind: Kind, categories: &[String]) -> bool {
    if !matches!(kind, Kind::Female | Kind::Male | Kind::Person) {
        return true;
    }
    categories.iter().any(|c| {
        c.rsplit(' ')
            .next()
            .is_some_and(|role| PERFORMER_ROLES.contains(&role))
    })
}

fn to_page(raw: RawPage) -> Option<Page> {
    if raw
        .categories
        .iter()
        .any(|c| EXCLUDED_CATEGORIES.contains(&c.as_str()))
        || raw.title.to_lowercase().contains("upcoming")
    {
        return None;
    }
    let text = raw.text?;
    let found = infobox(&text)?;
    if !(found.template.contains("person") || found.template.contains("musical artist")) {
        return None;
    }
    let kind = classify(&found.template, &raw.categories);
    Some(Page {
        title: raw.title,
        kind,
        template: found.template,
        image: raw.image,
        intro: intro(&text, found.end),
        fields: found.fields,
        performer: is_performer(kind, &raw.categories),
    })
}

pub fn fetch() -> Result<Snapshot> {
    let http = reqwest::blocking::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(90))
        .build()?;
    let fetched: Vec<Vec<Page>> = TEMPLATES
        .par_iter()
        .map(|template| {
            let pages = template_pages(&http, template)?;
            eprintln!("fandom: {} pages use {template}", pages.len());
            Ok(pages.into_iter().filter_map(to_page).collect())
        })
        .collect::<Result<_>>()?;
    let mut seen = HashSet::new();
    let mut pages: Vec<Page> = fetched
        .into_iter()
        .flatten()
        .filter(|p| seen.insert(p.title.clone()))
        .collect();
    pages.sort_by(|a, b| a.title.cmp(&b.title));
    Ok(Snapshot {
        fetched_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        pages,
    })
}

pub fn page_url(title: &str) -> String {
    let mut url = reqwest::Url::parse(WIKI).expect("valid wiki url");
    url.path_segments_mut()
        .expect("wiki url has path")
        .pop_if_empty()
        .push(&title.replace(' ', "_"));
    url.to_string()
}

pub fn page_id(prefix: &str, title: &str) -> String {
    format!("{prefix}/wiki-{}", title.replace(' ', "_"))
}

pub fn strip_disambiguation(text: &str) -> String {
    match text.rfind(" (") {
        Some(i) if text.ends_with(')') && i > 0 => text[..i].trim().to_string(),
        _ => text.trim().to_string(),
    }
}

fn is_hangul(c: char) -> bool {
    matches!(c, '\u{AC00}'..='\u{D7A3}' | '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}')
}

fn is_kana_or_kanji(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30FF}' | '\u{4E00}'..='\u{9FFF}')
}

fn parenthetical(text: &str) -> Option<&str> {
    let start = text.find('(')?;
    let end = text[start..].find(')')? + start;
    Some(&text[start + 1..end])
}

fn without_parenthetical(text: &str) -> String {
    match text.find(" (") {
        Some(i) => text[..i].trim().to_string(),
        None => text.trim().to_string(),
    }
}

fn script_segment(text: &str, matches_script: fn(char) -> bool) -> Option<String> {
    text.split([';', ',', '/'])
        .map(str::trim)
        .find(|segment| !segment.is_empty() && segment.chars().any(matches_script))
        .map(str::to_string)
}

fn field<'a>(page: &'a Page, keys: &[&str]) -> Option<&'a String> {
    keys.iter().find_map(|k| page.fields.get(*k))
}

pub fn birth_date(page: &Page) -> Option<String> {
    text_field(page, &["birth_date"]).and_then(|d| parse_date(&d))
}

fn text_field(page: &Page, keys: &[&str]) -> Option<String> {
    field(page, keys)
        .map(|v| plain(v))
        .filter(|v| !v.is_empty())
}

fn first_line(page: &Page, keys: &[&str]) -> Option<String> {
    field(page, keys).and_then(|v| lines(v).into_iter().next())
}

const COUNTRIES: [(&str, &str); 26] = [
    ("South Korea", "kr"),
    ("Korea", "kr"),
    ("Japan", "jp"),
    ("China", "cn"),
    ("Taiwan", "tw"),
    ("Hong Kong", "hk"),
    ("Macau", "mo"),
    ("Thailand", "th"),
    ("Philippines", "ph"),
    ("Indonesia", "id"),
    ("Vietnam", "vn"),
    ("Malaysia", "my"),
    ("Singapore", "sg"),
    ("Mongolia", "mn"),
    ("Kazakhstan", "kz"),
    ("United States", "us"),
    ("USA", "us"),
    ("Canada", "ca"),
    ("Australia", "au"),
    ("New Zealand", "nz"),
    ("United Kingdom", "gb"),
    ("England", "gb"),
    ("Germany", "de"),
    ("France", "fr"),
    ("Brazil", "br"),
    ("Russia", "ru"),
];

fn country_from_place(place: &str) -> Option<Country> {
    let last = place.rsplit(',').next()?.trim();
    let last = without_parenthetical(last);
    let (name, code) = COUNTRIES
        .iter()
        .find(|(name, _)| last.eq_ignore_ascii_case(name))?;
    let name = if *code == "kr" { "South Korea" } else { name };
    let name = if *code == "us" { "United States" } else { name };
    Some(Country {
        name: name.to_string(),
        code: Some(code.to_string()),
    })
}

fn split_outside_groups(line: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut last = 0;
    for (i, c) in line.char_indices() {
        match c {
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&line[last..i]);
                last = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&line[last..]);
    parts
        .into_iter()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect()
}

fn tenures(value: &str) -> Vec<Tenure> {
    raw_lines(value)
        .iter()
        .flat_map(|line| split_outside_groups(line))
        .filter_map(|line| {
            let text = plain(line);
            let text = text
                .split_once(':')
                .filter(|(prefix, _)| prefix.len() <= 14)
                .map_or(text.as_str(), |(_, rest)| rest)
                .trim()
                .to_string();
            let name = without_parenthetical(&text);
            if !is_clean_name(&name) || name.ends_with(':') {
                return None;
            }
            let (start, end) = parenthetical(&text)
                .filter(|p| p.chars().any(|c| c.is_ascii_digit()))
                .map(parse_period)
                .unwrap_or((None, None));
            let open_ended = parenthetical(&text).is_some_and(|p| p.contains("present"));
            Some(Tenure {
                name,
                start,
                end: if open_ended { None } else { end },
            })
        })
        .collect()
}

static HEX: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"^#[0-9a-f]{6}$").unwrap());

fn colors(value: &str) -> Vec<Color> {
    raw_lines(value)
        .iter()
        .filter_map(|line| {
            let hex = templates(line).into_iter().find_map(|call| {
                (call.name == "color box" || call.name == "colorbox")
                    .then(|| call.args.first().cloned())
                    .flatten()
            });
            let hex = hex
                .map(|h| h.trim().to_lowercase())
                .filter(|h| HEX.is_match(h));
            let name = without_parenthetical(&plain(line));
            match (name.is_empty(), hex) {
                (true, None) => None,
                (true, Some(hex)) => Some(Color {
                    name: hex.clone(),
                    hex: Some(hex),
                }),
                (false, hex) => Some(Color { name, hex }),
            }
        })
        .collect()
}

fn social_url(call: &TemplateCall) -> Option<(&'static str, String)> {
    let handle = call.args.first()?.trim().trim_start_matches('@');
    if handle.is_empty() || handle.contains(['=', ' ']) {
        return None;
    }
    let entry = match call.name.as_str() {
        "instagram" => ("instagram", format!("https://www.instagram.com/{handle}/")),
        "twitter" | "x" => ("x", format!("https://x.com/{handle}")),
        "youtube" if handle.starts_with("UC") && handle.len() == 24 => (
            "youtube",
            format!("https://www.youtube.com/channel/{handle}"),
        ),
        "youtube" | "youtube@" => ("youtube", format!("https://www.youtube.com/@{handle}")),
        "tiktok" => ("tiktok", format!("https://www.tiktok.com/@{handle}")),
        "facebook" => ("facebook", format!("https://www.facebook.com/{handle}")),
        "weibo" => ("weibo", format!("https://weibo.com/{handle}")),
        "spotify" => (
            "spotify",
            format!("https://open.spotify.com/artist/{handle}"),
        ),
        "weverse" => ("weverse", format!("https://weverse.io/{handle}")),
        "daum cafe" | "fancafe" => ("fancafe", format!("https://cafe.daum.net/{handle}")),
        "soundcloud" => ("soundcloud", format!("https://soundcloud.com/{handle}")),
        "website" if handle.starts_with("http") => ("website", handle.to_string()),
        _ => return None,
    };
    Some(entry)
}

fn socials(page: &Page) -> Socials {
    let mut socials = Socials::new();
    for key in ["sns", "website"] {
        for call in page
            .fields
            .get(key)
            .map(|v| templates(v))
            .into_iter()
            .flatten()
        {
            if let Some((kind, url)) = social_url(&call) {
                socials.entry(kind.to_string()).or_insert(url);
            }
        }
    }
    socials
}

const MAX_DESCRIPTION: usize = 450;
const MIN_DESCRIPTION: usize = 220;

fn shorten(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let cut = text.floor_char_boundary(max);
    let end = text[..cut].rfind(' ').unwrap_or(cut);
    format!("{}…", text[..end].trim_end_matches([',', ';', ' ']))
}

fn description(page: &Page) -> Option<String> {
    let text = clean(&plain(page.intro.as_deref()?));
    let mut end = 0;
    for (i, _) in text.match_indices(". ") {
        if i + 1 > MAX_DESCRIPTION {
            break;
        }
        end = i + 1;
        if end >= MIN_DESCRIPTION {
            break;
        }
    }
    let whole_fits = text.len() <= MAX_DESCRIPTION;
    let paragraph = if whole_fits || end == 0 {
        shorten(&text, MAX_DESCRIPTION)
    } else {
        text[..end].trim().to_string()
    };
    (paragraph.len() > 10).then_some(paragraph)
}

fn stage_name(page: &Page) -> String {
    let title = strip_disambiguation(&page.title);
    text_field(page, &["name"])
        .map(|n| without_parenthetical(&n))
        .filter(|n| !n.is_empty() && n.len() <= title.len() * 3)
        .unwrap_or(title)
}

fn aliases(page: &Page, name: &str) -> Vec<String> {
    let mut seen: HashSet<String> = [name.to_lowercase()].into_iter().collect();
    ["other", "nickname", "legal_name"]
        .iter()
        .filter_map(|k| page.fields.get(*k))
        .flat_map(|v| lines(v))
        .flat_map(|line| {
            line.split(", ")
                .map(without_parenthetical)
                .collect::<Vec<_>>()
        })
        .map(|alias| without_region_prefix(&alias))
        .filter(|alias| is_clean_name(alias))
        .filter(|alias| seen.insert(alias.to_lowercase()))
        .collect()
}

fn without_region_prefix(text: &str) -> String {
    match text.split_once(": ") {
        Some((prefix, rest))
            if prefix.len() <= 4 && prefix.chars().all(|c| c.is_ascii_uppercase()) =>
        {
            rest.trim().to_string()
        }
        _ => text.to_string(),
    }
}

fn is_clean_name(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 60
        && !text.contains(['|', '=', '{', '}', '[', ']'])
        && !text.starts_with("Category:")
}

fn active_from_years(years: Option<&str>) -> Option<bool> {
    years.map(|y| y.to_lowercase().contains("present"))
}

fn earliest(dates: impl IntoIterator<Item = Option<String>>) -> Option<String> {
    dates.into_iter().flatten().min()
}

fn sources(title: &str) -> Sources {
    Sources {
        kpopping: None,
        wikidata: None,
        fandom: Some(page_url(title)),
        kprofiles: None,
    }
}

pub fn to_idol(page: &Page) -> Idol {
    let name = stage_name(page);
    let birth_name = first_line(page, &["birth_name", "legal_name"]);
    let names = Names {
        korean: birth_name
            .as_deref()
            .and_then(parenthetical)
            .and_then(|p| script_segment(p, is_hangul)),
        full: birth_name.as_deref().map(without_parenthetical),
        aliases: aliases(page, &name),
        ..Names::default()
    };
    let birth_place = text_field(page, &["birth_place"]);
    let years = text_field(page, &["years", "years_active"]);
    let death_date = text_field(page, &["death_date"]).and_then(|d| parse_date(&d));
    let colors = page
        .fields
        .get("colors")
        .map(|v| colors(v))
        .unwrap_or_default();
    Idol {
        id: page_id("idol", &page.title),
        name,
        names,
        gender: match page.kind {
            Kind::Female => Some(Gender::Female),
            Kind::Male => Some(Gender::Male),
            _ => None,
        },
        active: death_date.is_none() && active_from_years(years.as_deref()).unwrap_or(true),
        birth_date: birth_date(page),
        death_date,
        debut_date: earliest(
            ["group_debut", "solo_debut", "debut"]
                .iter()
                .map(|k| first_line(page, &[k]).and_then(|d| parse_date(&d))),
        ),
        active_years: years,
        height_cm: text_field(page, &["height"]).and_then(|h| parse_cm(&h)),
        weight_kg: text_field(page, &["weight"]).and_then(|w| parse_kg(&w)),
        blood_type: text_field(page, &["blood", "blood_type"])
            .map(|b| b.trim().to_uppercase())
            .filter(|b| ["A", "B", "AB", "O"].contains(&b.as_str())),
        mbti: None,
        zodiac: None,
        country: birth_place.as_deref().and_then(country_from_place),
        hometown: text_field(page, &["hometown"]).or(birth_place),
        companies: field(page, &["agency", "label"])
            .map(|v| tenures(v))
            .unwrap_or_default(),
        groups: Vec::new(),
        positions: Vec::new(),
        languages: Vec::new(),
        education: Vec::new(),
        training_period: None,
        representative_colors: colors.into_iter().take(1).collect(),
        fandom: Fandom {
            name: text_field(page, &["fandom"]).map(|f| without_parenthetical(&f)),
            colors: Vec::new(),
        },
        socials: socials(page),
        image_url: page.image.clone(),
        description: description(page),
        rank: None,
        sources: sources(&page.title),
    }
}

pub struct FandomMember {
    pub title: Option<String>,
    pub name: String,
    pub current: bool,
}

pub fn members(page: &Page) -> Vec<FandomMember> {
    [
        ("current", true),
        ("members", true),
        ("former", false),
        ("past_members", false),
    ]
    .iter()
    .flat_map(|(key, current)| {
        page.fields
            .get(*key)
            .map(|v| raw_lines(v))
            .unwrap_or_default()
            .into_iter()
            .map(move |line| (line, *current))
    })
    .filter_map(|(line, current)| {
        let link = linked(&line);
        let name = without_parenthetical(&link.text);
        is_clean_name(&name).then_some(FandomMember {
            name,
            title: link.target,
            current,
        })
    })
    .collect()
}

pub fn to_group(page: &Page) -> Group {
    let name = stage_name(page);
    let names = Names {
        korean: text_field(page, &["hangul", "korean"]).and_then(|k| script_segment(&k, is_hangul)),
        japanese: text_field(page, &["katakana", "kanji", "japanese"])
            .and_then(|k| script_segment(&k, is_kana_or_kanji)),
        chinese: text_field(page, &["chinese", "hanzi"]),
        aliases: aliases(page, &name),
        ..Names::default()
    };
    let years = text_field(page, &["years", "years_active"]);
    let disband_date = first_line(page, &["disbanded"]).and_then(|d| parse_date(&d));
    let active = active_from_years(years.as_deref()).unwrap_or(disband_date.is_none());
    let member_list = members(page)
        .into_iter()
        .map(|m| Member {
            id: m.title.as_deref().map(|t| page_id("idol", t)),
            name: m.name,
            current: m.current,
        })
        .collect();
    Group {
        id: page_id("group", &page.title),
        name,
        names,
        r#type: match page.kind {
            Kind::GirlGroup => Some(GroupType::Girl),
            Kind::BoyGroup => Some(GroupType::Boy),
            Kind::CoedGroup => Some(GroupType::Coed),
            _ => None,
        },
        active,
        debut_date: first_line(page, &["debut", "formed"]).and_then(|d| parse_date(&d)),
        disband_date: if active { None } else { disband_date },
        active_years: years,
        country: text_field(page, &["origin"]).and_then(|o| country_from_place(&o)),
        companies: field(page, &["label", "agency"])
            .map(|v| tenures(v))
            .unwrap_or_default(),
        members: member_list,
        parent: None,
        subunits: Vec::new(),
        fandom: Fandom {
            name: text_field(page, &["fandom"]).map(|f| without_parenthetical(&f)),
            colors: page
                .fields
                .get("colors")
                .map(|v| colors(v))
                .unwrap_or_default(),
        },
        socials: socials(page),
        image_url: page.image.clone(),
        description: description(page),
        wins: None,
        rank: None,
        sources: sources(&page.title),
    }
}

pub fn is_idol(page: &Page) -> bool {
    matches!(page.kind, Kind::Female | Kind::Male | Kind::Person)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(kind: Kind, title: &str, text: &str) -> Page {
        let found = crate::wikitext::infobox(text).unwrap();
        Page {
            title: title.to_string(),
            kind,
            template: found.template,
            image: Some("https://static.wikia.nocookie.net/kpop/images/a.png".to_string()),
            intro: crate::wikitext::intro(text, found.end),
            fields: found.fields,
            performer: true,
        }
    }

    const YUJIN: &str = "{{Infobox person\n| name = An Yujin\n| birth_name  = An Yu-jin (안유진)\n| other = Yujin<br>Eugene An {{small|(English)}}\n| birth_date  = {{Birth date and age|2003|09|01}}\n| birth_place = Dunsan-dong, Seo-gu, Daejeon, South Korea<ref name=\"Y\">[https://x.y z]</ref>\n| height = {{cvt|173|cm|ftin}}\n| blood = A\n| group_debut = October 29, 2018 {{small|(IZ*ONE)}}<br>December 1, 2021 {{small|(IVE)}}\n| years = 2018–present\n| agency = [[Starship Entertainment]] {{small|(2016–present)}}<br>[[Off The Record Entertainment]] {{small|(2018–2021)}}\n| colors = {{color box|#ff399a}} Magenta {{small|(IVE)}}<br>{{Color box|#567ACE}} Blue {{small|(IZ*ONE)}}\n| sns = {{Instagram|_yujin_an}}\n}}\n'''An Yujin''' (안유진; or simply '''Yujin''') is a South Korean singer under [[Starship Entertainment]]. She is the leader of [[IVE]].";

    const IVE: &str = "{{Infobox musical artist\n| name = IVE\n| hangul = 아이브\n| katakana = アイヴ\n| origin = Seoul, South Korea\n| debut = December 1, 2021 {{small|(South Korea)}}<br>October 19, 2022 {{small|(Japan)}}\n| years = 2021–present\n| label = '''KR:''' <br>[[Starship Entertainment]]<br> '''International:''' <br>{{WP|en|Columbia Records}}\n| current = \n* [[Gaeul (IVE)|Gaeul]]\n* [[An Yujin]]\n| former = \n| fandom = DIVE (다이브)\n| sns = '''KR:''' {{Instagram|IVEstarship}}{{Twitter|IVEstarship}}<sup>(Off.)</sup>{{YouTube|UC-Fnix71vRP64WXeo0ikd0Q}}\n}}";

    #[test]
    fn converts_idol_pages() {
        let idol = to_idol(&page(Kind::Female, "An Yujin", YUJIN));
        assert_eq!(idol.id, "idol/wiki-An_Yujin");
        assert_eq!(idol.name, "An Yujin");
        assert_eq!(idol.names.korean.as_deref(), Some("안유진"));
        assert_eq!(idol.names.full.as_deref(), Some("An Yu-jin"));
        assert_eq!(idol.names.aliases, vec!["Yujin", "Eugene An"]);
        assert_eq!(idol.birth_date.as_deref(), Some("2003-09-01"));
        assert_eq!(idol.debut_date.as_deref(), Some("2018-10-29"));
        assert_eq!(idol.height_cm, Some(173.0));
        assert_eq!(idol.blood_type.as_deref(), Some("A"));
        assert_eq!(idol.country.as_ref().unwrap().code.as_deref(), Some("kr"));
        assert_eq!(idol.companies[0].name, "Starship Entertainment");
        assert_eq!(idol.companies[0].start.as_deref(), Some("2016"));
        assert_eq!(idol.companies[0].end, None);
        assert_eq!(idol.companies[1].end.as_deref(), Some("2021"));
        assert_eq!(
            idol.representative_colors[0].hex.as_deref(),
            Some("#ff399a")
        );
        assert_eq!(idol.representative_colors[0].name, "Magenta");
        assert_eq!(
            idol.socials["instagram"],
            "https://www.instagram.com/_yujin_an/"
        );
        assert!(idol.active);
        assert_eq!(
            idol.description.as_deref(),
            Some(
                "An Yujin (안유진; or simply Yujin) is a South Korean singer under Starship Entertainment. She is the leader of IVE."
            )
        );
    }

    #[test]
    fn converts_group_pages() {
        let group = to_group(&page(Kind::GirlGroup, "IVE", IVE));
        assert_eq!(group.names.korean.as_deref(), Some("아이브"));
        assert_eq!(group.names.japanese.as_deref(), Some("アイヴ"));
        assert_eq!(group.debut_date.as_deref(), Some("2021-12-01"));
        assert!(group.active);
        assert_eq!(group.fandom.name.as_deref(), Some("DIVE"));
        let names: Vec<&str> = group.companies.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["Starship Entertainment", "Columbia Records"]);
        assert_eq!(group.members.len(), 2);
        assert_eq!(
            group.members[0].id.as_deref(),
            Some("idol/wiki-Gaeul_(IVE)")
        );
        assert_eq!(group.members[0].name, "Gaeul");
        assert_eq!(group.members[1].name, "An Yujin");
        assert_eq!(group.socials["x"], "https://x.com/IVEstarship");
        assert_eq!(
            group.socials["youtube"],
            "https://www.youtube.com/channel/UC-Fnix71vRP64WXeo0ikd0Q"
        );
        assert_eq!(group.country.as_ref().unwrap().name, "South Korea");
    }

    #[test]
    fn keeps_tenure_notes_together() {
        let found =
            tenures("[[The Black Label]] {{small|(2024–present, South Korea)}}<br>[[A]], [[B]]");
        let names: Vec<&str> = found.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["The Black Label", "A", "B"]);
        assert_eq!(found[0].start.as_deref(), Some("2024"));
        assert_eq!(found[0].end, None);
    }

    #[test]
    fn rejects_markup_aliases() {
        assert!(!is_clean_name("Category:Chae Hyung-won"));
        assert!(!is_clean_name("황현진|현진"));
        assert_eq!(without_region_prefix("JP: グイン・マヤ"), "グイン・マヤ");
        assert_eq!(without_region_prefix("Ha:tfelt"), "Ha:tfelt");
    }

    fn categories(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| format!("Category:{n}")).collect()
    }

    #[test]
    fn classifies_pages_by_categories() {
        let musician = categories(&["1994 births", "Male musicians", "The Rose"]);
        assert_eq!(classify("infobox person", &musician), Kind::Male);
        assert!(is_performer(Kind::Male, &musician));
        let trainee = categories(&["2009 births", "Male trainees", "Boys II Planet"]);
        assert!(!is_performer(Kind::Male, &trainee));
        let nonbinary = categories(&["2005 births", "Non-binary rappers", "XG"]);
        assert_eq!(classify("infobox person", &nonbinary), Kind::Person);
        assert!(is_performer(Kind::Person, &nonbinary));
        let soloist = categories(&["1990 births", "Female soloists"]);
        assert_eq!(classify("infobox musical artist", &soloist), Kind::Female);
        let duo = categories(&["Co-ed duos", "2019 debuts"]);
        assert_eq!(classify("infobox musical artist", &duo), Kind::CoedGroup);
        let band = categories(&["2016 debuts", "Bands"]);
        assert_eq!(classify("infobox musical artist", &band), Kind::Group);
    }

    #[test]
    fn builds_wiki_urls() {
        assert_eq!(
            page_url("Karina (aespa)"),
            "https://kpop.fandom.com/wiki/Karina_(aespa)"
        );
    }
}
