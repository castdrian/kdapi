use crate::kprofiles::{Block, Post, Snapshot};
use crate::merge::{fill, group_names, idol_names, normalize, social_keys, year, years_compatible};
use crate::model::{Color, Country, Group, Idol, Socials, Tenure};
use crate::text::{parse_cm, parse_date, parse_kg};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

#[derive(Debug, Default)]
pub struct Report {
    pub matched_groups: usize,
    pub matched_idols: usize,
    pub unmatched_profiles: usize,
    pub filled: BTreeMap<&'static str, usize>,
}

impl Report {
    fn count(&mut self, field: &'static str, changed: bool) {
        if changed {
            *self.filled.entry(field).or_default() += 1;
        }
    }
}

const MAX_GROUP_MEMBERS: usize = 30;

static MBTI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([EI][NS][TF][JP])(-[AT])?\b").unwrap());
static HANDLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"@([A-Za-z0-9._]{2,30})").unwrap());

const ZODIAC: [&str; 12] = [
    "Aries",
    "Taurus",
    "Gemini",
    "Cancer",
    "Leo",
    "Virgo",
    "Libra",
    "Scorpio",
    "Sagittarius",
    "Capricorn",
    "Aquarius",
    "Pisces",
];

const NATIONALITIES: [(&str, &str, &str); 24] = [
    ("korean", "South Korea", "kr"),
    ("south korean", "South Korea", "kr"),
    ("japanese", "Japan", "jp"),
    ("chinese", "China", "cn"),
    ("taiwanese", "Taiwan", "tw"),
    ("thai", "Thailand", "th"),
    ("american", "United States", "us"),
    ("filipino", "Philippines", "ph"),
    ("filipina", "Philippines", "ph"),
    ("indonesian", "Indonesia", "id"),
    ("vietnamese", "Vietnam", "vn"),
    ("canadian", "Canada", "ca"),
    ("australian", "Australia", "au"),
    ("malaysian", "Malaysia", "my"),
    ("singaporean", "Singapore", "sg"),
    ("mongolian", "Mongolia", "mn"),
    ("kazakh", "Kazakhstan", "kz"),
    ("russian", "Russia", "ru"),
    ("brazilian", "Brazil", "br"),
    ("german", "Germany", "de"),
    ("british", "United Kingdom", "gb"),
    ("french", "France", "fr"),
    ("new zealander", "New Zealand", "nz"),
    ("hong konger", "Hong Kong", "hk"),
];

fn is_hangul(c: char) -> bool {
    matches!(c, '\u{AC00}'..='\u{D7A3}')
}

#[derive(Clone, Default)]
struct NamePair {
    latin: Option<String>,
    hangul: Option<String>,
}

fn split_name(value: &str) -> NamePair {
    let hangul = value
        .split(['(', ')', ';', ','])
        .map(str::trim)
        .find(|part| part.chars().any(is_hangul))
        .map(str::to_string);
    let latin = value
        .split('(')
        .next()
        .map(str::trim)
        .filter(|part| !part.is_empty() && !part.chars().any(is_hangul))
        .map(str::to_string);
    NamePair { latin, hangul }
}

struct Profile {
    stage: NamePair,
    birth: NamePair,
    heading: Option<String>,
    english: Option<String>,
    birthday: Option<String>,
    fields: BTreeMap<String, String>,
}

impl Profile {
    fn from(block: &Block) -> Self {
        let field = |key: &str| block.fields.get(key).map(String::as_str);
        let shared = field("stage_birth").map(split_name);
        let stage = field("stage")
            .map(split_name)
            .or_else(|| shared.clone())
            .unwrap_or_default();
        let birth = field("birth")
            .map(split_name)
            .or(shared)
            .unwrap_or_default();
        Self {
            stage,
            birth,
            heading: block
                .heading
                .as_deref()
                .map(|h| h.split(" (").next().unwrap_or(h).trim().to_string()),
            english: field("english").map(str::to_string),
            birthday: field("birthday").and_then(parse_date),
            fields: block.fields.clone(),
        }
    }

    fn names(&self) -> HashSet<String> {
        [
            self.stage.latin.as_ref(),
            self.stage.hangul.as_ref(),
            self.birth.latin.as_ref(),
            self.birth.hangul.as_ref(),
            self.heading.as_ref(),
            self.english.as_ref(),
        ]
        .into_iter()
        .flatten()
        .map(|n| normalize(n))
        .filter(|n| !n.is_empty())
        .collect()
    }
}

fn first_handle(value: &str) -> Option<String> {
    HANDLE.captures(value).map(|c| c[1].to_string())
}

fn socials(fields: &BTreeMap<String, String>) -> Socials {
    let mut socials = Socials::new();
    let templates = [
        ("instagram", "https://www.instagram.com/{}/"),
        ("x", "https://x.com/{}"),
        ("tiktok", "https://www.tiktok.com/@{}"),
    ];
    for (key, template) in templates {
        if let Some(handle) = fields.get(key).and_then(|v| first_handle(v)) {
            socials.insert(key.to_string(), template.replace("{}", &handle));
        }
    }
    socials
}

type Index = HashMap<String, Vec<usize>>;

fn index<T>(items: &[T], keys: impl Fn(&T) -> Vec<String>) -> Index {
    let mut index: Index = HashMap::new();
    for (position, item) in items.iter().enumerate() {
        for key in keys(item) {
            let slots = index.entry(key).or_default();
            if !slots.contains(&position) {
                slots.push(position);
            }
        }
    }
    index
}

fn lookup(index: &Index, keys: &[String]) -> BTreeSet<usize> {
    keys.iter()
        .flat_map(|k| index.get(k).into_iter().flatten().copied())
        .collect()
}

fn single(found: BTreeSet<usize>) -> Option<usize> {
    (found.len() == 1)
        .then(|| found.into_iter().next())
        .flatten()
}

struct Indexes {
    idol_social: Index,
    idol_birth_name: Index,
    idol_name: Index,
    idol_names: Vec<HashSet<String>>,
    idol_position: HashMap<String, usize>,
    group_social: Index,
    group_name: Index,
}

impl Indexes {
    fn new(idols: &[Idol], groups: &[Group]) -> Self {
        Self {
            idol_social: index(idols, |i| social_keys(&i.socials)),
            idol_birth_name: index(idols, |i| match &i.birth_date {
                Some(birth) if birth.len() == 10 => idol_names(i)
                    .into_iter()
                    .map(|n| format!("{birth}|{n}"))
                    .collect(),
                _ => Vec::new(),
            }),
            idol_name: index(idols, |i| idol_names(i).into_iter().collect()),
            idol_names: idols.iter().map(idol_names).collect(),
            idol_position: idols
                .iter()
                .enumerate()
                .map(|(i, idol)| (idol.id.clone(), i))
                .collect(),
            group_social: index(groups, |g| social_keys(&g.socials)),
            group_name: index(groups, |g| group_names(g).into_iter().collect()),
        }
    }
}

fn subject_names(subject: &str) -> Vec<String> {
    let base = subject.split(" (").next().unwrap_or(subject);
    [normalize(subject), normalize(base)]
        .into_iter()
        .filter(|n| !n.is_empty())
        .collect()
}

fn match_group(post: &Post, groups: &[Group], indexes: &Indexes) -> Option<usize> {
    if !post.group || post.members.len() > MAX_GROUP_MEMBERS {
        return None;
    }
    let social = lookup(&indexes.group_social, &social_keys(&socials(&post.fields)));
    if let Some(found) = single(social) {
        return Some(found);
    }
    let debut = year(post.debut.as_ref());
    let named: BTreeSet<usize> = lookup(&indexes.group_name, &subject_names(&post.subject))
        .into_iter()
        .filter(|i| years_compatible(year(groups[*i].debut_date.as_ref()), debut))
        .collect();
    single(named)
}

fn birth_conflict(idol: &Idol, profile: &Profile) -> bool {
    matches!((&idol.birth_date, &profile.birthday),
        (Some(a), Some(b)) if a.len() == 10 && b.len() == 10 && a != b)
}

struct Context<'a> {
    group: Option<&'a Group>,
    solo_subject: Option<&'a str>,
}

fn match_idol(
    profile: &Profile,
    idols: &[Idol],
    indexes: &Indexes,
    context: &Context,
) -> Option<usize> {
    let compatible = |i: &usize| !birth_conflict(&idols[*i], profile);
    let profile_socials = social_keys(&socials(&profile.fields));
    let social: BTreeSet<usize> = lookup(&indexes.idol_social, &profile_socials)
        .into_iter()
        .filter(compatible)
        .collect();
    if let Some(found) = single(social) {
        return Some(found);
    }
    let names = profile.names();
    if let Some(birth) = profile.birthday.as_ref().filter(|b| b.len() == 10) {
        let keys: Vec<String> = names.iter().map(|n| format!("{birth}|{n}")).collect();
        if let Some(found) = single(lookup(&indexes.idol_birth_name, &keys)) {
            return Some(found);
        }
    }
    let in_group: BTreeSet<usize> = context
        .group
        .into_iter()
        .flat_map(|g| g.members.iter().filter_map(|m| m.id.as_ref()))
        .filter_map(|id| indexes.idol_position.get(id).copied())
        .filter(|i| !indexes.idol_names[*i].is_disjoint(&names))
        .filter(compatible)
        .collect();
    if let Some(found) = single(in_group) {
        return Some(found);
    }
    let subject = context.solo_subject?;
    let birth = year(profile.birthday.as_ref());
    let named: BTreeSet<usize> = lookup(&indexes.idol_name, &subject_names(subject))
        .into_iter()
        .filter(|i| !indexes.idol_names[*i].is_disjoint(&names))
        .filter(|i| years_compatible(year(idols[*i].birth_date.as_ref()), birth))
        .filter(compatible)
        .collect();
    single(named)
}

fn positions(value: &str) -> Vec<String> {
    value
        .split([',', '&', '/'])
        .map(|p| {
            p.split(" (")
                .next()
                .unwrap_or(p)
                .trim()
                .trim_end_matches('.')
        })
        .filter(|p| p.len() <= 30 && p.chars().any(char::is_alphabetic))
        .map(str::to_string)
        .take(8)
        .collect()
}

fn mbti(value: &str) -> Option<String> {
    MBTI.captures(&value.trim().to_uppercase())
        .map(|c| format!("{}{}", &c[1], c.get(2).map_or("", |m| m.as_str())))
}

fn zodiac(value: &str) -> Option<String> {
    let first = value.split_whitespace().next()?;
    ZODIAC
        .iter()
        .find(|z| z.eq_ignore_ascii_case(first))
        .map(|z| z.to_string())
}

fn blood(value: &str) -> Option<String> {
    let first = value
        .split_whitespace()
        .next()?
        .trim_end_matches(['*', ','])
        .to_uppercase();
    ["A", "B", "AB", "O"]
        .contains(&first.as_str())
        .then_some(first)
}

fn country(value: &str) -> Option<Country> {
    let first = value
        .split(['-', '/', ',', '('])
        .next()?
        .trim()
        .to_lowercase();
    NATIONALITIES
        .iter()
        .find(|(word, _, _)| *word == first)
        .map(|(_, name, code)| Country {
            name: name.to_string(),
            code: Some(code.to_string()),
        })
}

fn changed<T: Clone>(target: &mut Option<T>, value: Option<T>) -> bool {
    let empty = target.is_none() && value.is_some();
    fill(target, value);
    empty
}

fn absorb_idol(idol: &mut Idol, profile: &Profile, post: &Post, solo: bool, report: &mut Report) {
    let field = |key: &str| profile.fields.get(key).map(String::as_str);
    if idol.positions.is_empty()
        && let Some(found) = field("positions").map(positions).filter(|p| !p.is_empty())
    {
        idol.positions = found;
        report.count("positions", true);
    }
    let value = field("mbti").and_then(mbti);
    report.count("mbti", changed(&mut idol.mbti, value));
    let value = field("zodiac").and_then(zodiac);
    report.count("zodiac", changed(&mut idol.zodiac, value));
    let value = field("blood").and_then(blood);
    report.count("bloodType", changed(&mut idol.blood_type, value));
    let value = field("height").and_then(parse_cm);
    report.count("heightCm", changed(&mut idol.height_cm, value));
    let value = field("weight").and_then(parse_kg);
    report.count("weightKg", changed(&mut idol.weight_kg, value));
    report.count(
        "birthDate",
        changed(&mut idol.birth_date, profile.birthday.clone()),
    );
    let value = field("nationality").and_then(country);
    report.count("country", changed(&mut idol.country, value));
    report.count(
        "korean",
        changed(&mut idol.names.korean, profile.stage.hangul.clone()),
    );
    report.count(
        "full",
        changed(&mut idol.names.full, profile.birth.latin.clone()),
    );
    report.count(
        "native",
        changed(&mut idol.names.native, profile.birth.hangul.clone()),
    );
    if idol.representative_colors.is_empty()
        && let Some(color) = field("color").filter(|c| c.len() <= 30)
    {
        idol.representative_colors.push(Color {
            name: color.to_string(),
            hex: None,
        });
        report.count("representativeColors", true);
    }
    if let Some(english) = profile.english.as_ref().filter(|e| e.len() <= 40)
        && !idol_names(idol).contains(&normalize(english))
    {
        idol.names.aliases.push(english.clone());
    }
    for (key, url) in socials(&profile.fields) {
        let added = !idol.socials.contains_key(&key);
        idol.socials.entry(key).or_insert(url);
        report.count("socials", added);
    }
    if solo {
        report.count(
            "debutDate",
            changed(&mut idol.debut_date, post.debut.clone()),
        );
        if idol.companies.is_empty()
            && let Some(agency) = &post.agency
        {
            idol.companies.push(agency_tenure(agency));
            report.count("companies", true);
        }
    }
    if solo || idol.sources.kprofiles.is_none() {
        idol.sources.kprofiles = Some(post.link.clone());
    }
}

fn absorb_group(group: &mut Group, post: &Post, report: &mut Report) {
    let fandom = post.fields.get("fandom").filter(|f| f.len() <= 40).cloned();
    report.count("fandomName", changed(&mut group.fandom.name, fandom));
    report.count(
        "debutDate",
        changed(&mut group.debut_date, post.debut.clone()),
    );
    for (key, url) in socials(&post.fields) {
        let added = !group.socials.contains_key(&key);
        group.socials.entry(key).or_insert(url);
        report.count("groupSocials", added);
    }
    if group.companies.is_empty()
        && let Some(agency) = &post.agency
    {
        group.companies.push(agency_tenure(agency));
        report.count("groupCompanies", true);
    }
    group.sources.kprofiles = Some(post.link.clone());
}

fn agency_tenure(name: &str) -> Tenure {
    Tenure {
        name: name.to_string(),
        start: None,
        end: None,
    }
}

pub fn apply(idols: &mut [Idol], groups: &mut [Group], snapshot: &Snapshot) -> Report {
    let mut report = Report::default();
    let indexes = Indexes::new(idols, groups);
    let mut matched_groups = HashSet::new();
    let mut matched_idols = HashSet::new();
    for post in &snapshot.posts {
        let group_position = match_group(post, groups, &indexes);
        if let Some(position) = group_position {
            absorb_group(&mut groups[position], post, &mut report);
            matched_groups.insert(position);
        }
        let solo = !post.group && post.members.len() == 1;
        for block in &post.members {
            let profile = Profile::from(block);
            let context = Context {
                group: group_position.map(|p| &groups[p]),
                solo_subject: solo.then_some(post.subject.as_str()),
            };
            match match_idol(&profile, idols, &indexes, &context) {
                Some(position) => {
                    absorb_idol(&mut idols[position], &profile, post, solo, &mut report);
                    matched_idols.insert(position);
                }
                None => report.unmatched_profiles += 1,
            }
        }
    }
    report.matched_groups = matched_groups.len();
    report.matched_idols = matched_idols.len();
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_profile_values() {
        assert_eq!(
            positions("Leader, Main Vocalist & Main Dancer (2021–2023)"),
            vec!["Leader", "Main Vocalist", "Main Dancer"]
        );
        assert!(positions("–").is_empty());
        assert_eq!(mbti("istp-a").as_deref(), Some("ISTP-A"));
        assert_eq!(mbti("ESFJ (previously INFP)").as_deref(), Some("ESFJ"));
        assert_eq!(mbti("unknown"), None);
        assert_eq!(zodiac("virgo").as_deref(), Some("Virgo"));
        assert_eq!(blood("AB*").as_deref(), Some("AB"));
        assert_eq!(
            country("Korean-American").unwrap().code.as_deref(),
            Some("kr")
        );
        let name = split_name("An Yu-jin (안유진)");
        assert_eq!(name.latin.as_deref(), Some("An Yu-jin"));
        assert_eq!(name.hangul.as_deref(), Some("안유진"));
        assert_eq!(
            first_handle("@_yujin_an / @other").as_deref(),
            Some("_yujin_an")
        );
    }
}
