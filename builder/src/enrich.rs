use crate::fandom::{self, Snapshot};
use crate::merge::{
    NameGuard, fill, group_names, idol_names, normalize, social_keys, year, years_close,
    years_compatible,
};
use crate::model::{Group, Idol, Member, Membership, Names};
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Debug, Default)]
pub struct Report {
    pub matched_groups: usize,
    pub matched_idols: usize,
    pub added_groups: usize,
    pub added_idols: usize,
    pub skipped_duplicates: usize,
    pub skipped_non_performers: usize,
    pub added_memberships: usize,
    pub updated_memberships: usize,
    pub status_changes: usize,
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

fn distinctive_names(names: &Names) -> Vec<String> {
    [names.full.as_ref(), names.korean.as_ref()]
        .into_iter()
        .flatten()
        .map(|n| normalize(n))
        .filter(|n| n.chars().count() >= 3)
        .collect()
}

fn match_group(
    fresh: &Group,
    existing: &[Group],
    by_social: &Index,
    by_name: &Index,
) -> Option<usize> {
    if let Some(found) = single(lookup(by_social, &social_keys(&fresh.socials))) {
        return Some(found);
    }
    let debut = year(fresh.debut_date.as_ref());
    let names: Vec<String> = group_names(fresh).into_iter().collect();
    let compatible: BTreeSet<usize> = lookup(by_name, &names)
        .into_iter()
        .filter(|i| years_compatible(year(existing[*i].debut_date.as_ref()), debut))
        .collect();
    let close: BTreeSet<usize> = compatible
        .iter()
        .copied()
        .filter(|i| years_close(year(existing[*i].debut_date.as_ref()), debut))
        .collect();
    single(close).or_else(|| single(compatible))
}

struct IdolIndexes {
    by_social: Index,
    by_birth_name: Index,
    by_distinctive: Index,
}

impl IdolIndexes {
    fn new(idols: &[Idol]) -> Self {
        Self {
            by_social: index(idols, |i| social_keys(&i.socials)),
            by_birth_name: index(idols, |i| match &i.birth_date {
                Some(birth) if birth.len() == 10 => idol_names(i)
                    .into_iter()
                    .map(|n| format!("{birth}|{n}"))
                    .collect(),
                _ => Vec::new(),
            }),
            by_distinctive: index(idols, |i| distinctive_names(&i.names)),
        }
    }
}

fn match_idol(
    fresh: &Idol,
    existing: &[Idol],
    indexes: &IdolIndexes,
    group_candidates: &BTreeSet<usize>,
) -> Option<usize> {
    let birth_conflict = |i: &usize| {
        matches!((&existing[*i].birth_date, &fresh.birth_date),
            (Some(a), Some(b)) if a.len() == 10 && b.len() == 10 && a != b)
    };
    let social: BTreeSet<usize> = lookup(&indexes.by_social, &social_keys(&fresh.socials))
        .into_iter()
        .filter(|i| !birth_conflict(i))
        .collect();
    if let Some(found) = single(social) {
        return Some(found);
    }
    let names: Vec<String> = idol_names(fresh).into_iter().collect();
    if let Some(birth) = fresh.birth_date.as_ref().filter(|b| b.len() == 10) {
        let keys: Vec<String> = names.iter().map(|n| format!("{birth}|{n}")).collect();
        if let Some(found) = single(lookup(&indexes.by_birth_name, &keys)) {
            return Some(found);
        }
    }
    let name_set: HashSet<String> = names.into_iter().collect();
    let via_group: BTreeSet<usize> = group_candidates
        .iter()
        .copied()
        .filter(|i| !idol_names(&existing[*i]).is_disjoint(&name_set) && !birth_conflict(i))
        .collect();
    if let Some(found) = single(via_group) {
        return Some(found);
    }
    let birth = year(fresh.birth_date.as_ref());
    let distinctive: BTreeSet<usize> =
        lookup(&indexes.by_distinctive, &distinctive_names(&fresh.names))
            .into_iter()
            .filter(|i| years_compatible(year(existing[*i].birth_date.as_ref()), birth))
            .filter(|i| !birth_conflict(i))
            .collect();
    single(distinctive)
}

fn add_aliases(names: &mut Names, known: HashSet<String>, aliases: &[String]) {
    let mut known = known;
    for alias in aliases {
        if known.insert(normalize(alias)) {
            names.aliases.push(alias.clone());
        }
    }
}

fn absorb_idol(idol: &mut Idol, fresh: Idol) {
    let known = idol_names(idol);
    add_aliases(&mut idol.names, known, &fresh.names.aliases);
    fill(&mut idol.names.korean, fresh.names.korean);
    fill(&mut idol.names.full, fresh.names.full);
    fill(&mut idol.birth_date, fresh.birth_date);
    fill(&mut idol.debut_date, fresh.debut_date);
    fill(&mut idol.height_cm, fresh.height_cm);
    fill(&mut idol.weight_kg, fresh.weight_kg);
    fill(&mut idol.blood_type, fresh.blood_type);
    fill(&mut idol.country, fresh.country);
    fill(&mut idol.hometown, fresh.hometown);
    if fresh.death_date.is_some() {
        fill(&mut idol.death_date, fresh.death_date);
        idol.active = false;
    }
    if fresh.active_years.is_some() {
        idol.active_years = fresh.active_years;
    }
    if !fresh.companies.is_empty() {
        idol.companies = fresh.companies;
    }
    if idol.representative_colors.is_empty() {
        idol.representative_colors = fresh.representative_colors;
    }
    for (key, url) in fresh.socials {
        idol.socials.entry(key).or_insert(url);
    }
    if fresh.image_url.is_some() {
        idol.image_url = fresh.image_url;
    }
    if fresh.description.is_some() {
        idol.description = fresh.description;
    }
    idol.sources.fandom = fresh.sources.fandom;
}

fn absorb_group(group: &mut Group, fresh: Group) -> bool {
    let known = group_names(group);
    add_aliases(&mut group.names, known, &fresh.names.aliases);
    fill(&mut group.names.korean, fresh.names.korean);
    fill(&mut group.names.japanese, fresh.names.japanese);
    fill(&mut group.debut_date, fresh.debut_date);
    fill(&mut group.country, fresh.country);
    fill(&mut group.fandom.name, fresh.fandom.name);
    if group.fandom.colors.is_empty() {
        group.fandom.colors = fresh.fandom.colors;
    }
    let status_changed = group.active != fresh.active;
    group.active = fresh.active;
    group.disband_date = if fresh.active {
        None
    } else {
        fresh.disband_date.or(group.disband_date.take())
    };
    if fresh.active_years.is_some() {
        group.active_years = fresh.active_years;
    }
    if !fresh.companies.is_empty() {
        group.companies = fresh.companies;
    }
    for (key, url) in fresh.socials {
        group.socials.entry(key).or_insert(url);
    }
    if fresh.image_url.is_some() {
        group.image_url = fresh.image_url;
    }
    if fresh.description.is_some() {
        group.description = fresh.description;
    }
    group.sources.fandom = fresh.sources.fandom;
    status_changed
}

fn resolve_groups(
    groups: &mut Vec<Group>,
    fresh: Vec<Group>,
    report: &mut Report,
) -> HashMap<String, (String, Vec<Member>)> {
    let by_social = index(groups, |g| social_keys(&g.socials));
    let by_name = index(groups, |g| group_names(g).into_iter().collect());
    let mut guard = NameGuard::new();
    for group in groups.iter() {
        guard.add(group_names(group), year(group.debut_date.as_ref()));
    }
    let mut used = HashSet::new();
    let mut resolved = HashMap::new();
    let mut additions = Vec::new();
    for mut group in fresh {
        let fresh_id = group.id.clone();
        let members = std::mem::take(&mut group.members);
        match match_group(&group, groups, &by_social, &by_name).filter(|i| used.insert(*i)) {
            Some(position) => {
                let target = &mut groups[position];
                if absorb_group(target, group) {
                    report.status_changes += 1;
                }
                report.matched_groups += 1;
                resolved.insert(fresh_id, (target.id.clone(), members));
            }
            None => {
                let names = group_names(&group);
                let debut = year(group.debut_date.as_ref());
                if guard.collides(&names, debut) {
                    report.skipped_duplicates += 1;
                    continue;
                }
                guard.add(names, debut);
                report.added_groups += 1;
                resolved.insert(fresh_id.clone(), (fresh_id, members));
                additions.push(group);
            }
        }
    }
    groups.extend(additions);
    resolved
}

fn resolve_idols(
    idols: &mut Vec<Idol>,
    groups: &[Group],
    fresh: Vec<(Idol, bool)>,
    fresh_groups_of: &HashMap<String, Vec<String>>,
    report: &mut Report,
) -> HashMap<String, String> {
    let indexes = IdolIndexes::new(idols);
    let position_of: HashMap<String, usize> = idols
        .iter()
        .enumerate()
        .map(|(i, idol)| (idol.id.clone(), i))
        .collect();
    let group_members: HashMap<&str, Vec<usize>> = groups
        .iter()
        .map(|g| {
            (
                g.id.as_str(),
                g.members
                    .iter()
                    .filter_map(|m| m.id.as_ref().and_then(|id| position_of.get(id)).copied())
                    .collect(),
            )
        })
        .collect();
    let mut guard = NameGuard::new();
    for idol in idols.iter() {
        guard.add(idol_names(idol), year(idol.birth_date.as_ref()));
    }
    let mut used = HashSet::new();
    let mut resolved = HashMap::new();
    let mut additions = Vec::new();
    for (idol, performer) in fresh {
        let fresh_id = idol.id.clone();
        let candidates: BTreeSet<usize> = fresh_groups_of
            .get(&fresh_id)
            .into_iter()
            .flatten()
            .flat_map(|g| group_members.get(g.as_str()).into_iter().flatten().copied())
            .collect();
        match match_idol(&idol, idols, &indexes, &candidates).filter(|i| used.insert(*i)) {
            Some(position) => {
                let target = &mut idols[position];
                absorb_idol(target, idol);
                report.matched_idols += 1;
                resolved.insert(fresh_id, target.id.clone());
            }
            None => {
                if !performer && !fresh_groups_of.contains_key(&fresh_id) {
                    report.skipped_non_performers += 1;
                    continue;
                }
                let names = idol_names(&idol);
                let birth = year(idol.birth_date.as_ref());
                if guard.collides(&names, birth) {
                    report.skipped_duplicates += 1;
                    continue;
                }
                guard.add(names, birth);
                report.added_idols += 1;
                resolved.insert(fresh_id.clone(), fresh_id);
                additions.push(idol);
            }
        }
    }
    idols.extend(additions);
    resolved
}

fn link_members(
    idols: &mut [Idol],
    groups: &mut [Group],
    resolved_groups: HashMap<String, (String, Vec<Member>)>,
    resolved_idols: &HashMap<String, String>,
    report: &mut Report,
) {
    let group_position: HashMap<String, usize> = groups
        .iter()
        .enumerate()
        .map(|(i, g)| (g.id.clone(), i))
        .collect();
    let idol_position: HashMap<String, usize> = idols
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id.clone(), i))
        .collect();
    for (group_id, members) in resolved_groups.into_values() {
        let gi = group_position[&group_id];
        for member in members {
            let idol_id = member.id.as_ref().and_then(|id| resolved_idols.get(id));
            let group = &mut groups[gi];
            let wanted = normalize(&member.name);
            let existing = group.members.iter_mut().find(|m| match (idol_id, &m.id) {
                (Some(id), Some(mid)) => id == mid,
                _ => m.id.is_none() && normalize(&m.name) == wanted,
            });
            match existing {
                Some(found) => {
                    if found.id.is_none() {
                        found.id = idol_id.cloned();
                    }
                    if found.current != member.current {
                        found.current = member.current;
                        report.updated_memberships += 1;
                    }
                }
                None => {
                    group.members.push(Member {
                        id: idol_id.cloned(),
                        name: member.name.clone(),
                        current: member.current,
                    });
                    report.added_memberships += 1;
                }
            }
            let group_name = group.name.clone();
            let Some(ii) = idol_id.and_then(|id| idol_position.get(id)) else {
                continue;
            };
            let idol = &mut idols[*ii];
            match idol
                .groups
                .iter_mut()
                .find(|m| m.id.as_deref() == Some(group_id.as_str()))
            {
                Some(found) => found.current = member.current,
                None => idol.groups.push(Membership {
                    id: Some(group_id.clone()),
                    name: group_name,
                    current: member.current,
                    years: None,
                }),
            }
        }
    }
}

pub fn apply(idols: &mut Vec<Idol>, groups: &mut Vec<Group>, snapshot: &Snapshot) -> Report {
    let mut report = Report::default();
    let (idol_pages, group_pages): (Vec<_>, Vec<_>) =
        snapshot.pages.iter().partition(|p| fandom::is_idol(p));
    let fresh_groups: Vec<Group> = group_pages.into_iter().map(fandom::to_group).collect();
    let fresh_idols: Vec<(Idol, bool)> = idol_pages
        .into_iter()
        .map(|p| (fandom::to_idol(p), p.performer))
        .collect();

    let resolved_groups = resolve_groups(groups, fresh_groups, &mut report);
    let mut fresh_groups_of: HashMap<String, Vec<String>> = HashMap::new();
    for (group_id, members) in resolved_groups.values() {
        for idol_id in members.iter().filter_map(|m| m.id.as_ref()) {
            fresh_groups_of
                .entry(idol_id.clone())
                .or_default()
                .push(group_id.clone());
        }
    }
    let resolved_idols = resolve_idols(idols, groups, fresh_idols, &fresh_groups_of, &mut report);
    link_members(idols, groups, resolved_groups, &resolved_idols, &mut report);
    report
}
