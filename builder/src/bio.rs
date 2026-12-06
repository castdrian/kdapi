use crate::model::{Group, GroupType, Idol, Membership, Tenure};

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

const DEMONYMS: [(&str, &str); 23] = [
    ("kr", "South Korean"),
    ("jp", "Japanese"),
    ("cn", "Chinese"),
    ("tw", "Taiwanese"),
    ("hk", "Hong Kong"),
    ("mo", "Macanese"),
    ("th", "Thai"),
    ("ph", "Filipino"),
    ("id", "Indonesian"),
    ("vn", "Vietnamese"),
    ("my", "Malaysian"),
    ("sg", "Singaporean"),
    ("mn", "Mongolian"),
    ("kz", "Kazakh"),
    ("us", "American"),
    ("ca", "Canadian"),
    ("au", "Australian"),
    ("nz", "New Zealand"),
    ("gb", "British"),
    ("de", "German"),
    ("fr", "French"),
    ("br", "Brazilian"),
    ("ru", "Russian"),
];

const MIN_WRITTEN_BIO: usize = 80;

fn long_date(date: &str) -> Option<String> {
    let mut parts = date.split('-');
    let year = parts.next()?;
    let month: usize = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    Some(format!(
        "{} {day}, {year}",
        MONTHS.get(month.checked_sub(1)?)?
    ))
}

fn when(date: &str) -> Option<String> {
    long_date(date)
        .map(|d| format!("on {d}"))
        .or_else(|| date.get(..4).map(|y| format!("in {y}")))
}

fn demonym(code: Option<&str>) -> Option<&'static str> {
    let code = code?;
    DEMONYMS.iter().find(|(c, _)| *c == code).map(|(_, d)| *d)
}

fn list(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => one.to_string(),
        [first, second] => format!("{first} and {second}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

fn article(word: &str) -> &'static str {
    match word.chars().next().map(|c| c.to_ascii_lowercase()) {
        Some('a' | 'e' | 'i' | 'o' | 'u') => "an",
        _ => "a",
    }
}

fn current_company(companies: &[Tenure]) -> Option<&str> {
    companies
        .iter()
        .find(|c| c.end.is_none())
        .map(|c| c.name.as_str())
}

fn display_name(name: &str, korean: Option<&str>) -> String {
    match korean {
        Some(korean) if korean != name => format!("{name} ({korean})"),
        _ => name.to_string(),
    }
}

fn role(idol: &Idol) -> &'static str {
    let positions = idol.positions.join(" ").to_lowercase();
    let raps = positions.contains("rap");
    let sings = positions.contains("vocal") || positions.contains("singer");
    match (raps, sings) {
        (true, false) => "rapper",
        (true, true) => "singer and rapper",
        _ => "singer",
    }
}

fn group_names(memberships: &[Membership], current: bool) -> Vec<&str> {
    memberships
        .iter()
        .filter(|m| m.current == current)
        .map(|m| m.name.as_str())
        .take(3)
        .collect()
}

fn idol_sentences(idol: &Idol) -> Vec<String> {
    let mut opening = display_name(&idol.name, idol.names.korean.as_deref());
    let role = role(idol);
    let descriptor = match demonym(idol.country.as_ref().and_then(|c| c.code.as_deref())) {
        Some(nationality) => format!("{nationality} {role}"),
        None => role.to_string(),
    };
    opening.push_str(&format!(" is {} {descriptor}", article(&descriptor)));
    let current = group_names(&idol.groups, true);
    let former = group_names(&idol.groups, false);
    let leads = idol
        .positions
        .iter()
        .any(|p| p.eq_ignore_ascii_case("leader"));
    if !current.is_empty() {
        let relation = if leads { "the leader" } else { "a member" };
        opening.push_str(&format!(" and {relation} of {}", list(&current)));
    }
    if let Some(company) = current_company(&idol.companies) {
        opening.push_str(&format!(" under {company}"));
    }
    opening.push('.');
    let mut sentences = vec![opening];
    if !former.is_empty() {
        sentences.push(format!("Formerly of {}.", list(&former)));
    }
    if let Some(born) = idol.birth_date.as_deref().and_then(long_date) {
        sentences.push(format!("Born on {born}."));
    }
    if let Some(debut) = idol.debut_date.as_deref().and_then(|d| d.get(..4)) {
        sentences.push(format!("Debuted in {debut}."));
    }
    if !idol.active && idol.death_date.is_none() {
        sentences.push("No longer active.".to_string());
    }
    sentences
}

fn group_sentences(group: &Group) -> Vec<String> {
    let current = group.members.iter().filter(|m| m.current).count();
    let kind = match group.r#type {
        Some(GroupType::Girl) => "girl group",
        Some(GroupType::Boy) => "boy group",
        Some(GroupType::Coed) => "co-ed group",
        None => "group",
    };
    let mut descriptor = kind.to_string();
    if let Some(nationality) = demonym(group.country.as_ref().and_then(|c| c.code.as_deref())) {
        descriptor = format!("{nationality} {descriptor}");
    }
    if group.active && current > 1 {
        descriptor = format!("{current}-member {descriptor}");
    }
    let verb = if group.active { "is" } else { "was" };
    let mut opening = format!(
        "{} {verb} {} {descriptor}",
        display_name(&group.name, group.names.korean.as_deref()),
        article(&descriptor)
    );
    if let Some(company) = current_company(&group.companies) {
        opening.push_str(&format!(" under {company}"));
    }
    opening.push('.');
    let mut sentences = vec![opening];
    let debut = group.debut_date.as_deref().and_then(when);
    let disband = group.disband_date.as_deref().and_then(when);
    match (debut, disband) {
        (Some(debut), Some(disband)) => {
            sentences.push(format!("Debuted {debut} and disbanded {disband}."))
        }
        (Some(debut), None) => sentences.push(format!("Debuted {debut}.")),
        (None, Some(disband)) => sentences.push(format!("Disbanded {disband}.")),
        (None, None) => {}
    }
    if let Some(fandom) = &group.fandom.name {
        sentences.push(format!("Fandom name: {fandom}."));
    }
    sentences
}

pub fn idol_bio(idol: &Idol) -> String {
    idol_sentences(idol).join(" ")
}

pub fn group_bio(group: &Group) -> String {
    group_sentences(group).join(" ")
}

const SHORT_WIKI_BIO: usize = 120;

fn already_said(description: &str, sentence: &str) -> bool {
    let lower = description.to_lowercase();
    if let Some(groups) = sentence
        .strip_prefix("Formerly of ")
        .map(|g| g.trim_end_matches('.'))
    {
        return groups
            .split([',', '&'])
            .flat_map(|g| g.split(" and "))
            .map(|g| g.trim().to_lowercase())
            .filter(|g| !g.is_empty())
            .all(|g| lower.contains(&g));
    }
    if sentence == "No longer active." {
        return ["retired", "former", "inactive", "disbanded", "was a"]
            .iter()
            .any(|word| lower.contains(word));
    }
    false
}

fn with_full_stop(text: &str) -> String {
    let trimmed = text.trim_end();
    if trimmed.ends_with(['.', '!', '?', '"', '”', ')']) {
        trimmed.to_string()
    } else {
        format!("{trimmed}.")
    }
}

fn extended(description: &str, sentences: &[String]) -> String {
    let extra: Vec<&str> = sentences
        .iter()
        .skip(1)
        .filter(|s| !already_said(description, s))
        .map(String::as_str)
        .collect();
    if extra.is_empty() {
        return description.to_string();
    }
    format!("{} {}", with_full_stop(description), extra.join(" "))
}

fn needs_facts(description: Option<&String>, from_wiki: bool) -> bool {
    from_wiki && description.is_some_and(|d| d.len() < SHORT_WIKI_BIO)
}

fn keeps_written(description: Option<&String>, from_wiki: bool) -> bool {
    description.is_some_and(|d| from_wiki || d.len() >= MIN_WRITTEN_BIO)
}

pub fn apply(idols: &mut [Idol], groups: &mut [Group]) -> usize {
    let mut written = 0;
    for idol in idols.iter_mut() {
        let from_wiki = idol.sources.fandom.is_some();
        if needs_facts(idol.description.as_ref(), from_wiki) {
            let sentences = idol_sentences(idol);
            idol.description = idol.description.as_deref().map(|d| extended(d, &sentences));
            written += 1;
        } else if !keeps_written(idol.description.as_ref(), from_wiki) {
            idol.description = Some(idol_bio(idol));
            written += 1;
        }
    }
    for group in groups.iter_mut() {
        let from_wiki = group.sources.fandom.is_some();
        if needs_facts(group.description.as_ref(), from_wiki) {
            let sentences = group_sentences(group);
            group.description = group
                .description
                .as_deref()
                .map(|d| extended(d, &sentences));
            written += 1;
        } else if !keeps_written(group.description.as_ref(), from_wiki) {
            group.description = Some(group_bio(group));
            written += 1;
        }
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Country, Member};

    fn idol() -> Idol {
        serde_json::from_value(serde_json::json!({
            "id": "idol/Yujin3",
            "name": "Yujin",
            "names": { "korean": "안유진" },
            "active": true,
            "birthDate": "2003-09-01",
            "debutDate": "2018-10-29",
            "country": { "name": "South Korea", "code": "kr" },
            "companies": [{ "name": "Starship Entertainment" }, { "name": "Off The Record", "end": "2021" }],
            "groups": [
                { "id": "group/IVE", "name": "IVE", "current": true },
                { "id": "group/IZONE", "name": "IZ*ONE", "current": false }
            ],
            "positions": ["Leader", "Main Vocalist"]
        }))
        .unwrap()
    }

    #[test]
    fn writes_idol_bios_from_facts() {
        assert_eq!(
            idol_bio(&idol()),
            "Yujin (안유진) is a South Korean singer and the leader of IVE under Starship Entertainment. Formerly of IZ*ONE. Born on September 1, 2003. Debuted in 2018."
        );
    }

    #[test]
    fn writes_group_bios_from_facts() {
        let mut group: Group = serde_json::from_value(serde_json::json!({
            "id": "group/IVE",
            "name": "IVE",
            "names": { "korean": "아이브" },
            "type": "girl",
            "active": true,
            "debutDate": "2021-12-01",
            "companies": [{ "name": "Starship Entertainment" }],
            "fandom": { "name": "DIVE" }
        }))
        .unwrap();
        group.country = Some(Country {
            name: "South Korea".into(),
            code: Some("kr".into()),
        });
        group.members = (0..6)
            .map(|i| Member {
                id: None,
                name: format!("m{i}"),
                current: true,
            })
            .collect();
        assert_eq!(
            group_bio(&group),
            "IVE (아이브) is a 6-member South Korean girl group under Starship Entertainment. Debuted on December 1, 2021. Fandom name: DIVE."
        );
    }

    #[test]
    fn extends_short_wiki_bios_with_facts() {
        let sentences = idol_sentences(&idol());
        assert_eq!(
            extended("Yujin is a South Korean singer.", &sentences),
            "Yujin is a South Korean singer. Formerly of IZ*ONE. Born on September 1, 2003. Debuted in 2018."
        );
        assert_eq!(
            extended("Yujin was in IZ*ONE", &sentences),
            "Yujin was in IZ*ONE. Born on September 1, 2003. Debuted in 2018."
        );
        assert_eq!(
            extended("Yujin is a former member of IZ*ONE.", &sentences),
            "Yujin is a former member of IZ*ONE. Born on September 1, 2003. Debuted in 2018."
        );
    }

    #[test]
    fn keeps_wiki_and_long_bios() {
        let long = "x".repeat(MIN_WRITTEN_BIO);
        assert!(keeps_written(Some(&"short".to_string()), true));
        assert!(keeps_written(Some(&long), false));
        assert!(!keeps_written(
            Some(&"South Korean singer".to_string()),
            false
        ));
        assert!(!keeps_written(None, false));
    }
}
