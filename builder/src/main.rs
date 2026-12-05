mod kpopping;
mod merge;
mod model;
mod text;
mod validate;
mod wikidata;

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use model::{Dataset, Gender, GroupType, SCHEMA_VERSION};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::Instant;

const MIN_WIKIDATA_GROUPS: usize = 500;
const MIN_WIKIDATA_PEOPLE: usize = 1500;

#[derive(Parser)]
#[command(name = "kdapi", about = "Builds the kdapi idol and group dataset")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Base {
        #[arg(long, default_value = "cache")]
        cache: PathBuf,
        #[arg(long, default_value = "data/base.json")]
        out: PathBuf,
    },
    Wikidata {
        #[arg(long, default_value = "wikidata.json")]
        out: PathBuf,
    },
    Build {
        #[arg(long, default_value = "data/base.json")]
        base: PathBuf,
        #[arg(long)]
        snapshot: Option<PathBuf>,
        #[arg(long, default_value = "data/dataset.json")]
        out: PathBuf,
        #[arg(long, default_value = "data/metadata.json")]
        metadata: PathBuf,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Metadata {
    schema: u32,
    generated_at: String,
    wikidata_fetched_at: String,
    kpopping_snapshot: &'static str,
    idols: IdolCounts,
    groups: GroupCounts,
}

#[derive(Serialize)]
struct IdolCounts {
    total: usize,
    female: usize,
    male: usize,
    active: usize,
    kpopping: usize,
    wikidata: usize,
}

#[derive(Serialize)]
struct GroupCounts {
    total: usize,
    girl: usize,
    boy: usize,
    coed: usize,
    active: usize,
    kpopping: usize,
    wikidata: usize,
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    std::fs::write(path, bytes)?;
    Ok(())
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn metadata(dataset: &Dataset, snapshot: &wikidata::Snapshot) -> Metadata {
    let idols = &dataset.idols;
    let groups = &dataset.groups;
    Metadata {
        schema: SCHEMA_VERSION,
        generated_at: dataset.generated_at.clone(),
        wikidata_fetched_at: snapshot.fetched_at.clone(),
        kpopping_snapshot: merge::KPOPPING_SNAPSHOT,
        idols: IdolCounts {
            total: idols.len(),
            female: idols
                .iter()
                .filter(|i| i.gender == Some(Gender::Female))
                .count(),
            male: idols
                .iter()
                .filter(|i| i.gender == Some(Gender::Male))
                .count(),
            active: idols.iter().filter(|i| i.active).count(),
            kpopping: idols
                .iter()
                .filter(|i| i.sources.kpopping.is_some())
                .count(),
            wikidata: idols
                .iter()
                .filter(|i| i.sources.wikidata.is_some())
                .count(),
        },
        groups: GroupCounts {
            total: groups.len(),
            girl: groups
                .iter()
                .filter(|g| g.r#type == Some(GroupType::Girl))
                .count(),
            boy: groups
                .iter()
                .filter(|g| g.r#type == Some(GroupType::Boy))
                .count(),
            coed: groups
                .iter()
                .filter(|g| g.r#type == Some(GroupType::Coed))
                .count(),
            active: groups.iter().filter(|g| g.active).count(),
            kpopping: groups
                .iter()
                .filter(|g| g.sources.kpopping.is_some())
                .count(),
            wikidata: groups
                .iter()
                .filter(|g| g.sources.wikidata.is_some())
                .count(),
        },
    }
}

fn same_content(path: &Path, dataset: &Dataset) -> bool {
    read_json::<Dataset>(path).is_ok_and(|existing| {
        serde_json::to_value(&existing.idols).ok() == serde_json::to_value(&dataset.idols).ok()
            && serde_json::to_value(&existing.groups).ok()
                == serde_json::to_value(&dataset.groups).ok()
    })
}

fn build(
    base: &Path,
    snapshot_path: Option<&Path>,
    out: &Path,
    metadata_path: &Path,
) -> Result<()> {
    let started = Instant::now();
    let base: Dataset = read_json(base)?;
    let snapshot = match snapshot_path {
        Some(path) if path.exists() => read_json(path)?,
        _ => {
            let fetched = wikidata::fetch()?;
            if let Some(path) = snapshot_path {
                write_json(path, &fetched)?;
            }
            fetched
        }
    };
    ensure!(
        snapshot.groups.len() >= MIN_WIKIDATA_GROUPS
            && snapshot.people.len() >= MIN_WIKIDATA_PEOPLE,
        "wikidata returned too little data ({} groups, {} people)",
        snapshot.groups.len(),
        snapshot.people.len()
    );

    let limits = validate::Limits {
        min_idols: base.idols.len(),
        min_groups: base.groups.len(),
    };
    let (mut dataset, report) = merge::merge(base, &snapshot);
    let repaired = validate::validate(&mut dataset, &limits)?;
    eprintln!("{report:#?}");
    eprintln!(
        "repaired {repaired} references, {} idols, {} groups",
        dataset.idols.len(),
        dataset.groups.len()
    );

    if same_content(out, &dataset) {
        eprintln!("dataset unchanged in {:.1?}", started.elapsed());
        return Ok(());
    }
    dataset.generated_at = now();
    write_json(out, &dataset)?;
    write_json(metadata_path, &metadata(&dataset, &snapshot))?;
    eprintln!("wrote {} in {:.1?}", out.display(), started.elapsed());
    Ok(())
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Base { cache, out } => {
            let started = Instant::now();
            let base = kpopping::parse_cache(&cache)?;
            eprintln!(
                "parsed {} idols and {} groups ({} skipped) in {:.1?}",
                base.idols.len(),
                base.groups.len(),
                base.skipped,
                started.elapsed()
            );
            write_json(
                &out,
                &Dataset {
                    schema: SCHEMA_VERSION,
                    generated_at: now(),
                    idols: base.idols,
                    groups: base.groups,
                },
            )?;
        }
        Command::Wikidata { out } => {
            let started = Instant::now();
            let snapshot = wikidata::fetch()?;
            eprintln!("fetched wikidata in {:.1?}", started.elapsed());
            write_json(&out, &snapshot)?;
        }
        Command::Build {
            base,
            snapshot,
            out,
            metadata,
        } => build(&base, snapshot.as_deref(), &out, &metadata)?,
    }
    Ok(())
}
