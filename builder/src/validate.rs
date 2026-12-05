use crate::model::Dataset;
use anyhow::{Result, bail, ensure};
use regex::Regex;
use std::collections::HashSet;
use std::sync::LazyLock;

static DATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{4}(-\d{2}(-\d{2})?)?$").unwrap());

pub struct Limits {
    pub min_idols: usize,
    pub min_groups: usize,
}

fn clean_date(date: &mut Option<String>) -> bool {
    if date.as_deref().is_some_and(|d| !DATE.is_match(d)) {
        *date = None;
        return true;
    }
    false
}

pub fn validate(dataset: &mut Dataset, limits: &Limits) -> Result<usize> {
    ensure!(
        dataset.idols.len() >= limits.min_idols,
        "only {} idols, expected at least {}",
        dataset.idols.len(),
        limits.min_idols
    );
    ensure!(
        dataset.groups.len() >= limits.min_groups,
        "only {} groups, expected at least {}",
        dataset.groups.len(),
        limits.min_groups
    );

    let mut ids = HashSet::new();
    for id in dataset
        .idols
        .iter()
        .map(|i| &i.id)
        .chain(dataset.groups.iter().map(|g| &g.id))
    {
        if !ids.insert(id.clone()) {
            bail!("duplicate id {id}");
        }
    }
    for idol in &dataset.idols {
        ensure!(!idol.name.trim().is_empty(), "idol {} has no name", idol.id);
    }
    for group in &dataset.groups {
        ensure!(
            !group.name.trim().is_empty(),
            "group {} has no name",
            group.id
        );
    }

    let mut repaired = 0;
    let mut unlink = |id: &mut Option<String>| {
        if id.as_ref().is_some_and(|i| !ids.contains(i)) {
            *id = None;
            repaired += 1;
        }
    };
    for idol in &mut dataset.idols {
        for membership in &mut idol.groups {
            unlink(&mut membership.id);
        }
    }
    for group in &mut dataset.groups {
        for member in &mut group.members {
            unlink(&mut member.id);
        }
        for reference in group.parent.iter_mut().chain(group.subunits.iter_mut()) {
            unlink(&mut reference.id);
        }
    }
    for idol in &mut dataset.idols {
        for date in [
            &mut idol.birth_date,
            &mut idol.death_date,
            &mut idol.debut_date,
        ] {
            repaired += usize::from(clean_date(date));
        }
    }
    for group in &mut dataset.groups {
        for date in [&mut group.debut_date, &mut group.disband_date] {
            repaired += usize::from(clean_date(date));
        }
    }
    Ok(repaired)
}
