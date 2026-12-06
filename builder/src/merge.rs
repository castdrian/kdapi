use crate::model::{
    Country, Dataset, Fandom, Gender, Group, GroupType, Idol, Member, Membership, Names, Socials,
    Sources, Tenure,
};
use crate::wikidata::{BOY_BAND, Entity, FEMALE, GIRL_GROUP, Link, MALE, Snapshot, commons_image};
use std::collections::{BTreeSet, HashMap, HashSet};

pub const KPOPPING_SNAPSHOT: &str = "2025-09-29";

#[derive(Debug, Default)]
pub struct Report {
    pub matched_groups: usize,
    pub matched_idols: usize,
    pub added_groups: usize,
    pub added_idols: usize,
    pub added_memberships: usize,
    pub ended_memberships: usize,
    pub disbanded_groups: usize,
    pub fandom: crate::enrich::Report,
    pub kprofiles: crate::supplement::Report,
    pub written_bios: usize,
}

pub(crate) fn is_dead_image(url: &str) -> bool {
    url.contains("kpopping.com/")
}

pub fn normalize(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn first_path_segment(url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(url).ok()?;
    let segment = parsed.path_segments()?.find(|s| !s.is_empty())?;
    Some(segment.trim_start_matches('@').to_lowercase())
}

fn last_path_segment(url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(url).ok()?;
    parsed
        .path_segments()?
        .rfind(|s| !s.is_empty())
        .map(str::to_string)
}

pub(crate) fn social_keys(socials: &Socials) -> Vec<String> {
    let mut keys = Vec::new();
    for (kind, url) in socials {
        let key = match kind.as_str() {
            "instagram" | "x" | "tiktok" => first_path_segment(url),
            "spotify" if url.contains("/artist/") => last_path_segment(url),
            "youtube" if url.contains("/channel/") => last_path_segment(url),
            _ => None,
        };
        if let Some(key) = key.filter(|k| !k.is_empty()) {
            keys.push(format!("{kind}:{}", key.to_lowercase()));
        }
    }
    keys
}

fn entity_social_keys(entity: &Entity) -> Vec<String> {
    ["instagram", "x", "tiktok", "spotify", "youtube"]
        .iter()
        .filter_map(|kind| {
            let value = entity
                .strings
                .get(*kind)?
                .trim_start_matches('@')
                .to_lowercase();
            (!value.is_empty()).then(|| format!("{kind}:{value}"))
        })
        .collect()
}

fn label(entity: &Entity, lang: &str) -> Option<String> {
    let found = match lang {
        "zh" => ["zh", "zh-hant", "zh-hans"]
            .iter()
            .find_map(|l| entity.labels.get(*l)),
        "en" => ["en", "mul"].iter().find_map(|l| entity.labels.get(*l)),
        other => entity.labels.get(other),
    };
    found.map(|l| strip_disambiguation(l))
}

fn entity_names(entity: &Entity) -> HashSet<String> {
    entity
        .labels
        .values()
        .chain(entity.aliases.iter())
        .chain(entity.strings.get("birthName"))
        .map(|n| normalize(n))
        .filter(|n| !n.is_empty())
        .collect()
}

pub(crate) fn idol_names(idol: &Idol) -> HashSet<String> {
    [
        Some(&idol.name),
        idol.names.korean.as_ref(),
        idol.names.full.as_ref(),
        idol.names.native.as_ref(),
    ]
    .into_iter()
    .flatten()
    .chain(idol.names.aliases.iter())
    .map(|n| normalize(n))
    .filter(|n| !n.is_empty())
    .collect()
}

pub(crate) fn group_names(group: &Group) -> HashSet<String> {
    [
        Some(&group.name),
        group.names.korean.as_ref(),
        group.names.japanese.as_ref(),
    ]
    .into_iter()
    .flatten()
    .chain(group.names.aliases.iter())
    .map(|n| normalize(n))
    .filter(|n| !n.is_empty())
    .collect()
}

pub(crate) fn year(date: Option<&String>) -> Option<i32> {
    date.and_then(|d| d.get(..4)).and_then(|y| y.parse().ok())
}

pub(crate) fn years_close(a: Option<i32>, b: Option<i32>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => (a - b).abs() <= 1,
        _ => false,
    }
}

pub(crate) fn years_compatible(a: Option<i32>, b: Option<i32>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => (a - b).abs() <= 1,
        _ => true,
    }
}

fn strip_disambiguation(text: &str) -> String {
    match text.rfind(" (") {
        Some(i) if text.ends_with(')') && i > 0 => text[..i].trim().to_string(),
        _ => text.trim().to_string(),
    }
}

fn country(entity: &Entity, key: &str, snapshot: &Snapshot) -> Option<Country> {
    let qid = entity.item(key).next()?;
    Some(Country {
        name: snapshot.item_labels.get(qid)?.clone(),
        code: snapshot.country_codes.get(qid).cloned(),
    })
}

fn socials_from(entity: &Entity) -> Socials {
    let mut socials = Socials::new();
    let templates = [
        ("instagram", "https://www.instagram.com/{}/"),
        ("x", "https://x.com/{}"),
        ("tiktok", "https://www.tiktok.com/@{}"),
        ("spotify", "https://open.spotify.com/artist/{}"),
        ("deezer", "https://www.deezer.com/artist/{}"),
        ("youtube", "https://www.youtube.com/channel/{}"),
    ];
    for (key, template) in templates {
        if let Some(value) = entity.strings.get(key) {
            socials.insert(
                key.to_string(),
                template.replace("{}", value.trim_start_matches('@')),
            );
        }
    }
    if let Some(website) = entity.strings.get("website") {
        socials.insert("website".to_string(), website.clone());
    }
    socials
}

pub(crate) fn fill<T: Clone>(target: &mut Option<T>, value: Option<T>) {
    if target.is_none() {
        *target = value;
    }
}

fn fill_names(names: &mut Names, entity: &Entity) {
    fill(&mut names.korean, label(entity, "ko"));
    fill(&mut names.japanese, label(entity, "ja"));
    fill(&mut names.chinese, label(entity, "zh"));
    let known: HashSet<String> = [
        names.korean.as_ref(),
        names.full.as_ref(),
        names.native.as_ref(),
    ]
    .into_iter()
    .flatten()
    .chain(names.aliases.iter())
    .map(|n| normalize(n))
    .collect();
    for alias in &entity.aliases {
        let alias = strip_disambiguation(alias);
        if !known.contains(&normalize(&alias)) && !names.aliases.contains(&alias) {
            names.aliases.push(alias);
        }
    }
}

fn fill_socials(socials: &mut Socials, entity: &Entity) {
    for (key, value) in socials_from(entity) {
        socials.entry(key).or_insert(value);
    }
}

fn companies_from(entity: &Entity, snapshot: &Snapshot) -> Vec<Tenure> {
    entity
        .item("label")
        .filter_map(|q| snapshot.item_labels.get(q))
        .map(|name| Tenure {
            name: name.clone(),
            start: None,
            end: None,
        })
        .collect()
}

fn build_index<'a>(keys: impl Iterator<Item = (String, &'a str)>) -> HashMap<String, Vec<&'a str>> {
    let mut index: HashMap<String, Vec<&'a str>> = HashMap::new();
    for (key, id) in keys {
        let ids = index.entry(key).or_default();
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    index
}

fn match_groups(groups: &[Group], snapshot: &Snapshot) -> HashMap<String, String> {
    let by_social = build_index(groups.iter().flat_map(|g| {
        social_keys(&g.socials)
            .into_iter()
            .map(|k| (k, g.id.as_str()))
    }));
    let by_name = build_index(
        groups
            .iter()
            .flat_map(|g| group_names(g).into_iter().map(|k| (k, g.id.as_str()))),
    );
    let by_id: HashMap<&str, &Group> = groups.iter().map(|g| (g.id.as_str(), g)).collect();

    let mut matches = HashMap::new();
    for entity in &snapshot.groups {
        let inception = year(entity.dates.get("inception"));
        let social: BTreeSet<&str> = entity_social_keys(entity)
            .iter()
            .flat_map(|k| by_social.get(k).into_iter().flatten().copied())
            .collect();
        let candidate = if social.len() == 1 {
            social.into_iter().next()
        } else {
            let named: BTreeSet<&str> = entity_names(entity)
                .iter()
                .flat_map(|n| by_name.get(n).into_iter().flatten().copied())
                .collect();
            let compatible: Vec<&str> = named
                .iter()
                .copied()
                .filter(|id| years_compatible(year(by_id[id].debut_date.as_ref()), inception))
                .collect();
            let dated: Vec<&str> = compatible
                .iter()
                .copied()
                .filter(|id| years_close(year(by_id[id].debut_date.as_ref()), inception))
                .collect();
            match (dated.len(), compatible.len()) {
                (1, _) => dated.first().copied(),
                (0, 1) => compatible.first().copied(),
                _ => None,
            }
        };
        if let Some(id) = candidate {
            matches.insert(entity.qid.clone(), id.to_string());
        }
    }
    matches
}

fn match_idols(
    idols: &[Idol],
    groups: &[Group],
    snapshot: &Snapshot,
    group_matches: &HashMap<String, String>,
) -> HashMap<String, String> {
    let by_social = build_index(idols.iter().flat_map(|i| {
        social_keys(&i.socials)
            .into_iter()
            .map(|k| (k, i.id.as_str()))
    }));
    let by_birth_name = build_index(idols.iter().flat_map(|i| {
        let birth = i.birth_date.clone().unwrap_or_default();
        idol_names(i)
            .into_iter()
            .map(move |n| (format!("{birth}|{n}"), i.id.as_str()))
    }));
    let members_of: HashMap<&str, Vec<&str>> = groups
        .iter()
        .map(|g| {
            (
                g.id.as_str(),
                g.members.iter().filter_map(|m| m.id.as_deref()).collect(),
            )
        })
        .collect();
    let idol_by_id: HashMap<&str, &Idol> = idols.iter().map(|i| (i.id.as_str(), i)).collect();
    let mut person_groups: HashMap<&str, Vec<&str>> = HashMap::new();
    for link in &snapshot.links {
        person_groups
            .entry(link.person.as_str())
            .or_default()
            .push(link.group.as_str());
    }

    let mut matches = HashMap::new();
    for entity in &snapshot.people {
        let names = entity_names(entity);
        let social: BTreeSet<&str> = entity_social_keys(entity)
            .iter()
            .flat_map(|k| by_social.get(k).into_iter().flatten().copied())
            .collect();
        let mut candidate = (social.len() == 1)
            .then(|| social.into_iter().next())
            .flatten();
        if candidate.is_none()
            && let Some(birth) = entity.dates.get("birth").filter(|b| b.len() == 10)
        {
            let found: BTreeSet<&str> = names
                .iter()
                .flat_map(|n| {
                    by_birth_name
                        .get(&format!("{birth}|{n}"))
                        .into_iter()
                        .flatten()
                        .copied()
                })
                .collect();
            if found.len() == 1 {
                candidate = found.into_iter().next();
            }
        }
        if candidate.is_none() {
            let found: BTreeSet<&str> = person_groups
                .get(entity.qid.as_str())
                .into_iter()
                .flatten()
                .filter_map(|g| group_matches.get(*g))
                .flat_map(|g| members_of.get(g.as_str()).into_iter().flatten().copied())
                .filter(|id| !idol_names(idol_by_id[id]).is_disjoint(&names))
                .collect();
            if found.len() == 1 {
                candidate = found.into_iter().next();
            }
        }
        if let Some(id) = candidate {
            matches.insert(entity.qid.clone(), id.to_string());
        }
    }
    matches
}

fn new_group(entity: &Entity, snapshot: &Snapshot) -> Option<Group> {
    let name = label(entity, "en").or_else(|| label(entity, "ko"))?;
    let mut names = Names::default();
    fill_names(&mut names, entity);
    let instances: Vec<&String> = entity.item("instance").collect();
    let r#type = if instances.iter().any(|i| *i == GIRL_GROUP) {
        Some(GroupType::Girl)
    } else if instances.iter().any(|i| *i == BOY_BAND) {
        Some(GroupType::Boy)
    } else {
        None
    };
    Some(Group {
        id: format!("group/{}", entity.qid),
        name,
        names,
        r#type,
        active: !entity.dates.contains_key("dissolved"),
        debut_date: entity.dates.get("inception").cloned(),
        disband_date: entity.dates.get("dissolved").cloned(),
        active_years: None,
        country: country(entity, "origin", snapshot),
        companies: companies_from(entity, snapshot),
        members: Vec::new(),
        parent: None,
        subunits: Vec::new(),
        fandom: Fandom::default(),
        socials: socials_from(entity),
        image_url: entity.strings.get("image").map(|f| commons_image(f)),
        description: entity.description.clone(),
        wins: None,
        rank: None,
        sources: Sources {
            kpopping: None,
            wikidata: Some(entity.qid.clone()),
            fandom: None,
            kprofiles: None,
        },
    })
}

fn new_idol(entity: &Entity, snapshot: &Snapshot) -> Option<Idol> {
    let name = label(entity, "en").or_else(|| label(entity, "ko"))?;
    let mut names = Names::default();
    fill_names(&mut names, entity);
    names.native = entity.strings.get("birthName").cloned();
    let gender = entity.item("sex").find_map(|s| match s.as_str() {
        FEMALE => Some(Gender::Female),
        MALE => Some(Gender::Male),
        _ => None,
    });
    Some(Idol {
        id: format!("idol/{}", entity.qid),
        name,
        names,
        gender,
        active: !entity.dates.contains_key("death"),
        birth_date: entity.dates.get("birth").cloned(),
        death_date: entity.dates.get("death").cloned(),
        debut_date: None,
        active_years: None,
        height_cm: entity.height_cm,
        weight_kg: None,
        blood_type: None,
        mbti: None,
        zodiac: None,
        country: country(entity, "citizenship", snapshot),
        hometown: None,
        companies: companies_from(entity, snapshot),
        groups: Vec::new(),
        positions: Vec::new(),
        languages: Vec::new(),
        education: Vec::new(),
        training_period: None,
        representative_colors: Vec::new(),
        fandom: Fandom::default(),
        socials: socials_from(entity),
        image_url: entity.strings.get("image").map(|f| commons_image(f)),
        description: entity.description.clone(),
        rank: None,
        sources: Sources {
            kpopping: None,
            wikidata: Some(entity.qid.clone()),
            fandom: None,
            kprofiles: None,
        },
    })
}

fn years_text(link: &Link) -> Option<String> {
    let start = link.start.as_deref().and_then(|s| s.get(..4));
    let end = link.end.as_deref().and_then(|s| s.get(..4));
    match (start, end) {
        (Some(s), Some(e)) => Some(format!("{s}-{e}")),
        (Some(s), None) => Some(format!("{s}-present")),
        _ => None,
    }
}

pub(crate) struct NameGuard {
    years: HashMap<String, Vec<Option<i32>>>,
}

impl NameGuard {
    pub(crate) fn new() -> Self {
        Self {
            years: HashMap::new(),
        }
    }

    pub(crate) fn add(&mut self, names: impl IntoIterator<Item = String>, year: Option<i32>) {
        for name in names {
            self.years.entry(name).or_default().push(year);
        }
    }

    pub(crate) fn collides(&self, names: &HashSet<String>, year: Option<i32>) -> bool {
        names.iter().any(|n| {
            self.years
                .get(n)
                .is_some_and(|years| years.iter().any(|y| years_compatible(*y, year)))
        })
    }
}

fn label_names(entity: &Entity) -> HashSet<String> {
    ["en", "ko"]
        .iter()
        .filter_map(|l| label(entity, l))
        .map(|n| normalize(&n))
        .filter(|n| !n.is_empty())
        .collect()
}

const FICTIONAL_GROUP_TYPES: [&str; 2] = ["Q6619719", "Q3736859"];

fn without_fictional_groups(snapshot: &Snapshot) -> Snapshot {
    let fictional: HashSet<&str> = snapshot
        .groups
        .iter()
        .filter(|g| {
            g.item("instance")
                .any(|i| FICTIONAL_GROUP_TYPES.contains(&i.as_str()))
        })
        .map(|g| g.qid.as_str())
        .collect();
    let linked_only_to_fictional: HashSet<&str> = snapshot
        .people
        .iter()
        .map(|p| p.qid.as_str())
        .filter(|qid| {
            let mut groups = snapshot
                .links
                .iter()
                .filter(|l| l.person == *qid)
                .map(|l| l.group.as_str())
                .peekable();
            groups.peek().is_some() && groups.all(|g| fictional.contains(g))
        })
        .collect();
    Snapshot {
        groups: snapshot
            .groups
            .iter()
            .filter(|g| !fictional.contains(g.qid.as_str()))
            .cloned()
            .collect(),
        people: snapshot
            .people
            .iter()
            .filter(|p| !linked_only_to_fictional.contains(p.qid.as_str()))
            .cloned()
            .collect(),
        links: snapshot
            .links
            .iter()
            .filter(|l| !fictional.contains(l.group.as_str()))
            .cloned()
            .collect(),
        ..snapshot.clone()
    }
}

pub fn merge(
    base: Dataset,
    snapshot: &Snapshot,
    fandom: &crate::fandom::Snapshot,
    kprofiles: &crate::kprofiles::Snapshot,
) -> (Dataset, Report) {
    let snapshot = &without_fictional_groups(snapshot);
    let mut report = Report::default();
    let Dataset {
        mut idols,
        mut groups,
        ..
    } = base;

    let group_matches = match_groups(&groups, snapshot);
    let idol_matches = match_idols(&idols, &groups, snapshot, &group_matches);
    report.matched_groups = group_matches.values().collect::<HashSet<_>>().len();
    report.matched_idols = idol_matches.values().collect::<HashSet<_>>().len();

    let mut group_guard = NameGuard::new();
    for group in &groups {
        group_guard.add(group_names(group), year(group.debut_date.as_ref()));
    }
    let mut idol_guard = NameGuard::new();
    for idol in &idols {
        idol_guard.add(idol_names(idol), year(idol.birth_date.as_ref()));
    }

    let linked_people: HashSet<&str> = snapshot.links.iter().map(|l| l.person.as_str()).collect();
    let mut group_ids: HashMap<String, String> = group_matches.clone();
    let mut idol_ids: HashMap<String, String> = idol_matches.clone();

    {
        let group_index: HashMap<String, usize> = groups
            .iter()
            .enumerate()
            .map(|(i, g)| (g.id.clone(), i))
            .collect();
        for entity in &snapshot.groups {
            match group_matches.get(&entity.qid) {
                Some(id) => {
                    let group = &mut groups[group_index[id]];
                    fill(&mut group.sources.wikidata, Some(entity.qid.clone()));
                    fill_names(&mut group.names, entity);
                    fill_socials(&mut group.socials, entity);
                    if let Some(file) = entity.strings.get("image") {
                        group.image_url = Some(commons_image(file));
                    }
                    fill(
                        &mut group.debut_date,
                        entity.dates.get("inception").cloned(),
                    );
                    fill(&mut group.country, country(entity, "origin", snapshot));
                    if let Some(dissolved) = entity.dates.get("dissolved")
                        && group.active
                        && dissolved.as_str() >= KPOPPING_SNAPSHOT
                    {
                        group.active = false;
                        group.disband_date = Some(dissolved.clone());
                        report.disbanded_groups += 1;
                    }
                }
                None => {
                    let names = label_names(entity);
                    let inception = year(entity.dates.get("inception"));
                    if group_guard.collides(&names, inception) {
                        continue;
                    }
                    if let Some(group) = new_group(entity, snapshot) {
                        group_guard.add(names, inception);
                        group_ids.insert(entity.qid.clone(), group.id.clone());
                        groups.push(group);
                        report.added_groups += 1;
                    }
                }
            }
        }
    }

    {
        let idol_index: HashMap<String, usize> = idols
            .iter()
            .enumerate()
            .map(|(i, p)| (p.id.clone(), i))
            .collect();
        for entity in &snapshot.people {
            match idol_matches.get(&entity.qid) {
                Some(id) => {
                    let idol = &mut idols[idol_index[id]];
                    fill(&mut idol.sources.wikidata, Some(entity.qid.clone()));
                    fill_names(&mut idol.names, entity);
                    fill_socials(&mut idol.socials, entity);
                    fill(&mut idol.birth_date, entity.dates.get("birth").cloned());
                    fill(&mut idol.height_cm, entity.height_cm);
                    fill(&mut idol.country, country(entity, "citizenship", snapshot));
                    if let Some(file) = entity.strings.get("image") {
                        idol.image_url = Some(commons_image(file));
                    }
                    if let Some(death) = entity.dates.get("death") {
                        fill(&mut idol.death_date, Some(death.clone()));
                        idol.active = false;
                    }
                }
                None => {
                    let has_group = snapshot
                        .links
                        .iter()
                        .any(|l| l.person == entity.qid && group_ids.contains_key(&l.group));
                    if !has_group
                        && !linked_people.contains(entity.qid.as_str())
                        && !entity.dates.contains_key("birth")
                    {
                        continue;
                    }
                    let names = label_names(entity);
                    let birth = year(entity.dates.get("birth"));
                    if idol_guard.collides(&names, birth) {
                        continue;
                    }
                    if let Some(idol) = new_idol(entity, snapshot) {
                        idol_guard.add(names, birth);
                        idol_ids.insert(entity.qid.clone(), idol.id.clone());
                        idols.push(idol);
                        report.added_idols += 1;
                    }
                }
            }
        }
    }

    let group_index: HashMap<String, usize> = groups
        .iter()
        .enumerate()
        .map(|(i, g)| (g.id.clone(), i))
        .collect();
    let idol_index: HashMap<String, usize> = idols
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id.clone(), i))
        .collect();
    for link in &snapshot.links {
        let (Some(group_id), Some(idol_id)) =
            (group_ids.get(&link.group), idol_ids.get(&link.person))
        else {
            continue;
        };
        let current = link.end.is_none();
        let ended_recently = link.end.as_deref().is_some_and(|e| e >= KPOPPING_SNAPSHOT);
        let (gi, ii) = (group_index[group_id], idol_index[idol_id]);
        let group_name = groups[gi].name.clone();
        let idol_name = idols[ii].name.clone();

        let group = &mut groups[gi];
        match group
            .members
            .iter_mut()
            .find(|m| m.id.as_deref() == Some(idol_id))
        {
            Some(member) if ended_recently && member.current => {
                member.current = false;
                report.ended_memberships += 1;
            }
            Some(_) => {}
            None => {
                group.members.push(Member {
                    id: Some(idol_id.clone()),
                    name: idol_name,
                    current,
                });
                report.added_memberships += 1;
            }
        }

        let idol = &mut idols[ii];
        match idol
            .groups
            .iter_mut()
            .find(|m| m.id.as_deref() == Some(group_id))
        {
            Some(membership) if ended_recently => membership.current = false,
            Some(_) => {}
            None => idol.groups.push(Membership {
                id: Some(group_id.clone()),
                name: group_name,
                current,
                years: years_text(link),
            }),
        }
    }

    report.fandom = crate::enrich::apply(&mut idols, &mut groups, fandom);
    report.kprofiles = crate::supplement::apply(&mut idols, &mut groups, kprofiles);

    let genders: HashMap<String, Option<Gender>> =
        idols.iter().map(|i| (i.id.clone(), i.gender)).collect();
    for group in groups.iter_mut().filter(|g| g.r#type.is_none()) {
        let member_genders: HashSet<Option<Gender>> = group
            .members
            .iter()
            .filter_map(|m| m.id.as_ref())
            .map(|id| genders.get(id).copied().flatten())
            .collect();
        group.r#type = match (
            member_genders.contains(&Some(Gender::Female)),
            member_genders.contains(&Some(Gender::Male)),
        ) {
            (true, true) => Some(GroupType::Coed),
            (true, false) => Some(GroupType::Girl),
            (false, true) => Some(GroupType::Boy),
            _ => None,
        };
    }

    report.written_bios = crate::bio::apply(&mut idols, &mut groups);

    for url in idols
        .iter_mut()
        .map(|i| &mut i.image_url)
        .chain(groups.iter_mut().map(|g| &mut g.image_url))
    {
        if url.as_deref().is_some_and(is_dead_image) {
            *url = None;
        }
    }

    idols.sort_by(|a, b| a.id.cmp(&b.id));
    groups.sort_by(|a, b| a.id.cmp(&b.id));
    (
        Dataset {
            schema: crate::model::SCHEMA_VERSION,
            generated_at: String::new(),
            idols,
            groups,
        },
        report,
    )
}
