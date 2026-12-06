use crate::fandom;
use crate::merge::{group_names, idol_names, normalize};
use crate::model::{Dataset, Group, Idol};
use crate::wikidata;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};

fn without_repeats<T>(
    entries: &mut Vec<T>,
    linked_names: impl Fn(&T) -> Option<HashSet<String>>,
    name: impl Fn(&T) -> String,
) -> usize {
    let mut known: HashSet<String> = entries.iter().filter_map(&linked_names).flatten().collect();
    let before = entries.len();
    entries.retain(|entry| {
        if linked_names(entry).is_some() {
            return true;
        }
        let key = normalize(&name(entry));
        key.is_empty() || known.insert(key)
    });
    before - entries.len()
}

pub fn tidy_members(dataset: &mut Dataset) -> usize {
    let idol_name_sets: HashMap<String, HashSet<String>> = dataset
        .idols
        .iter()
        .map(|i| (i.id.clone(), idol_names(i)))
        .collect();
    let group_name_sets: HashMap<String, HashSet<String>> = dataset
        .groups
        .iter()
        .map(|g| (g.id.clone(), group_names(g)))
        .collect();
    let members: usize = dataset
        .groups
        .iter_mut()
        .map(|group| {
            without_repeats(
                &mut group.members,
                |m| m.id.as_ref().and_then(|id| idol_name_sets.get(id)).cloned(),
                |m| m.name.clone(),
            )
        })
        .sum();
    let memberships: usize = dataset
        .idols
        .iter_mut()
        .map(|idol| {
            without_repeats(
                &mut idol.groups,
                |m| {
                    m.id.as_ref()
                        .and_then(|id| group_name_sets.get(id))
                        .cloned()
                },
                |m| m.name.clone(),
            )
        })
        .sum();
    members + memberships
}

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Membership {
    pub group: Entry,
    pub idol: Entry,
    pub listed_by: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct BirthConflict {
    pub idol: Entry,
    pub dates: BTreeMap<&'static str, String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub duplicate_idols: usize,
    pub duplicate_groups: usize,
    pub one_sided_memberships: usize,
    pub birth_conflicts: usize,
    pub idols_without_photo: usize,
    pub groups_without_photo: usize,
    pub groups_without_members: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub generated_at: String,
    pub summary: Summary,
    pub duplicate_idols: Vec<Vec<Entry>>,
    pub duplicate_groups: Vec<Vec<Entry>>,
    pub one_sided_memberships: Vec<Membership>,
    pub birth_conflicts: Vec<BirthConflict>,
}

fn idol_entry(idol: &Idol) -> Entry {
    Entry {
        id: idol.id.clone(),
        name: idol.name.clone(),
    }
}

fn group_entry(group: &Group) -> Entry {
    Entry {
        id: group.id.clone(),
        name: group.name.clone(),
    }
}

fn clusters<T>(
    items: &[T],
    key: impl Fn(&T) -> Option<String>,
    entry: impl Fn(&T) -> Entry,
) -> Vec<Vec<Entry>> {
    let mut by_key: BTreeMap<String, Vec<Entry>> = BTreeMap::new();
    for item in items {
        if let Some(key) = key(item) {
            by_key.entry(key).or_default().push(entry(item));
        }
    }
    by_key.into_values().filter(|e| e.len() > 1).collect()
}

fn duplicate_idols(idols: &[Idol]) -> Vec<Vec<Entry>> {
    clusters(
        idols,
        |i| {
            let birth = i.birth_date.as_ref().filter(|b| b.len() == 10)?;
            Some(format!("{birth}|{}", normalize(&i.name)))
        },
        idol_entry,
    )
}

fn duplicate_groups(groups: &[Group]) -> Vec<Vec<Entry>> {
    clusters(
        groups,
        |g| {
            let debut = g.debut_date.as_ref()?.get(..4)?;
            Some(format!("{debut}|{}", normalize(&g.name)))
        },
        group_entry,
    )
}

fn one_sided_memberships(dataset: &Dataset) -> Vec<Membership> {
    let idols: HashMap<&str, &Idol> = dataset.idols.iter().map(|i| (i.id.as_str(), i)).collect();
    let groups: HashMap<&str, &Group> = dataset.groups.iter().map(|g| (g.id.as_str(), g)).collect();
    let listed_by_groups: HashSet<(&str, &str)> = dataset
        .groups
        .iter()
        .flat_map(|g| {
            g.members
                .iter()
                .filter_map(move |m| Some((g.id.as_str(), m.id.as_deref()?)))
        })
        .collect();
    let listed_by_idols: HashSet<(&str, &str)> = dataset
        .idols
        .iter()
        .flat_map(|i| {
            i.groups
                .iter()
                .filter_map(move |m| Some((m.id.as_deref()?, i.id.as_str())))
        })
        .collect();
    let mut found = Vec::new();
    for (pairs, others, listed_by) in [
        (&listed_by_groups, &listed_by_idols, "group"),
        (&listed_by_idols, &listed_by_groups, "idol"),
    ] {
        let mut missing: Vec<_> = pairs.difference(others).collect();
        missing.sort();
        found.extend(missing.into_iter().filter_map(|(group, idol)| {
            Some(Membership {
                group: group_entry(groups.get(group)?),
                idol: idol_entry(idols.get(idol)?),
                listed_by,
            })
        }));
    }
    found
}

fn birth_conflicts(
    idols: &[Idol],
    wikidata: &wikidata::Snapshot,
    fandom: &fandom::Snapshot,
) -> Vec<BirthConflict> {
    let wikidata_births: HashMap<&str, &String> = wikidata
        .people
        .iter()
        .filter_map(|p| Some((p.qid.as_str(), p.dates.get("birth")?)))
        .collect();
    let fandom_births: HashMap<String, String> = fandom
        .pages
        .iter()
        .filter_map(|p| Some((fandom::page_url(&p.title), fandom::birth_date(p)?)))
        .collect();
    idols
        .iter()
        .filter_map(|idol| {
            let mut dates = BTreeMap::new();
            if let Some(birth) = &idol.birth_date {
                dates.insert("dataset", birth.clone());
            }
            if let Some(birth) = idol
                .sources
                .wikidata
                .as_deref()
                .and_then(|q| wikidata_births.get(q))
            {
                dates.insert("wikidata", (*birth).clone());
            }
            if let Some(birth) = idol
                .sources
                .fandom
                .as_ref()
                .and_then(|u| fandom_births.get(u))
            {
                dates.insert("kpopWiki", birth.clone());
            }
            let full: HashSet<&String> = dates.values().filter(|d| d.len() == 10).collect();
            (full.len() > 1).then(|| BirthConflict {
                idol: idol_entry(idol),
                dates,
            })
        })
        .collect()
}

pub fn report(
    dataset: &Dataset,
    wikidata: &wikidata::Snapshot,
    fandom: &fandom::Snapshot,
) -> Report {
    let duplicate_idols = duplicate_idols(&dataset.idols);
    let duplicate_groups = duplicate_groups(&dataset.groups);
    let one_sided_memberships = one_sided_memberships(dataset);
    let birth_conflicts = birth_conflicts(&dataset.idols, wikidata, fandom);
    Report {
        generated_at: dataset.generated_at.clone(),
        summary: Summary {
            duplicate_idols: duplicate_idols.len(),
            duplicate_groups: duplicate_groups.len(),
            one_sided_memberships: one_sided_memberships.len(),
            birth_conflicts: birth_conflicts.len(),
            idols_without_photo: dataset
                .idols
                .iter()
                .filter(|i| i.image_url.is_none())
                .count(),
            groups_without_photo: dataset
                .groups
                .iter()
                .filter(|g| g.image_url.is_none())
                .count(),
            groups_without_members: dataset
                .groups
                .iter()
                .filter(|g| g.members.is_empty())
                .count(),
        },
        duplicate_idols,
        duplicate_groups,
        one_sided_memberships,
        birth_conflicts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Member, Membership as IdolMembership};

    fn idol(id: &str, name: &str) -> Idol {
        Idol {
            id: id.into(),
            name: name.into(),
            ..Default::default()
        }
    }

    fn member(id: Option<&str>, name: &str) -> Member {
        Member {
            id: id.map(str::to_string),
            name: name.into(),
            current: true,
        }
    }

    #[test]
    fn drops_unlinked_members_that_repeat_linked_ones() {
        let mut lee = idol("idol/Q1", "이장우");
        lee.names.full = Some("Lee Jang-woo".into());
        let mut dataset = Dataset {
            idols: vec![idol("idol/a", "Jang Ho-Il"), lee],
            groups: vec![Group {
                id: "group/x".into(),
                name: "X".into(),
                members: vec![
                    member(Some("idol/a"), "Jang Ho-Il"),
                    member(Some("idol/Q1"), "이장우"),
                    member(None, "Jang Ho Il"),
                    member(None, "Lee Jang Woo"),
                    member(None, "Cho Hyung Gon"),
                    member(None, "Cho Hyung-gon"),
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        dataset.idols[0].groups = vec![
            IdolMembership {
                id: Some("group/x".into()),
                name: "X".into(),
                current: true,
                years: None,
            },
            IdolMembership {
                id: None,
                name: "x".into(),
                current: true,
                years: None,
            },
        ];
        assert_eq!(tidy_members(&mut dataset), 4);
        let names: Vec<&str> = dataset.groups[0]
            .members
            .iter()
            .map(|m| m.name.as_str())
            .collect();
        assert_eq!(names, vec!["Jang Ho-Il", "이장우", "Cho Hyung Gon"]);
        assert_eq!(dataset.idols[0].groups.len(), 1);
    }

    #[test]
    fn finds_duplicates_and_one_sided_memberships() {
        let mut a = idol("idol/a", "Yujin");
        a.birth_date = Some("2003-09-01".into());
        let mut b = idol("idol/b", "YUJIN");
        b.birth_date = Some("2003-09-01".into());
        let dataset = Dataset {
            idols: vec![a, b],
            groups: vec![Group {
                id: "group/ive".into(),
                name: "IVE".into(),
                members: vec![member(Some("idol/a"), "Yujin")],
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(duplicate_idols(&dataset.idols).len(), 1);
        let one_sided = one_sided_memberships(&dataset);
        assert_eq!(one_sided.len(), 1);
        assert_eq!(one_sided[0].listed_by, "group");
    }
}
