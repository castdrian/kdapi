mod bio;
mod deezer;
mod enrich;
mod fandom;
mod kpopping;
mod kprofiles;
mod merge;
mod model;
mod quality;
mod supplement;
mod text;
mod validate;
mod wikidata;
mod wikitext;

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use model::{Dataset, Gender, GroupType, SCHEMA_VERSION};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::Instant;

const MIN_WIKIDATA_GROUPS: usize = 500;
const MIN_WIKIDATA_PEOPLE: usize = 1500;
const MIN_FANDOM_PAGES: usize = 6000;
const MIN_KPROFILES_POSTS: usize = 5000;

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
    Fandom {
        #[arg(long, default_value = "fandom.json")]
        out: PathBuf,
    },
    Kprofiles {
        #[arg(long, default_value = "kprofiles.json")]
        out: PathBuf,
    },
    Build {
        #[arg(long, default_value = "data/base.json")]
        base: PathBuf,
        #[arg(long)]
        snapshot: Option<PathBuf>,
        #[arg(long)]
        fandom: Option<PathBuf>,
        #[arg(long)]
        kprofiles: Option<PathBuf>,
        #[arg(long)]
        deezer: Option<PathBuf>,
        #[arg(long, default_value = "data/dataset.json")]
        out: PathBuf,
        #[arg(long, default_value = "data/metadata.json")]
        metadata: PathBuf,
        #[arg(long, default_value = "quality.json")]
        quality: PathBuf,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Metadata {
    schema: u32,
    generated_at: String,
    wikidata_fetched_at: String,
    fandom_fetched_at: String,
    kprofiles_fetched_at: String,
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
    fandom: usize,
    kprofiles: usize,
    images: usize,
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
    fandom: usize,
    kprofiles: usize,
    images: usize,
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

fn metadata(
    dataset: &Dataset,
    snapshot: &wikidata::Snapshot,
    fandom: &fandom::Snapshot,
    kprofiles: &kprofiles::Snapshot,
) -> Metadata {
    let idols = &dataset.idols;
    let groups = &dataset.groups;
    Metadata {
        schema: SCHEMA_VERSION,
        generated_at: dataset.generated_at.clone(),
        wikidata_fetched_at: snapshot.fetched_at.clone(),
        fandom_fetched_at: fandom.fetched_at.clone(),
        kprofiles_fetched_at: kprofiles.fetched_at.clone(),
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
            fandom: idols.iter().filter(|i| i.sources.fandom.is_some()).count(),
            kprofiles: idols
                .iter()
                .filter(|i| i.sources.kprofiles.is_some())
                .count(),
            images: idols.iter().filter(|i| i.image_url.is_some()).count(),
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
            fandom: groups.iter().filter(|g| g.sources.fandom.is_some()).count(),
            kprofiles: groups
                .iter()
                .filter(|g| g.sources.kprofiles.is_some())
                .count(),
            images: groups.iter().filter(|g| g.image_url.is_some()).count(),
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

fn cached<T: Serialize + serde::de::DeserializeOwned>(
    path: Option<&Path>,
    fetch: impl FnOnce() -> Result<T>,
) -> Result<T> {
    match path {
        Some(path) if path.exists() => read_json(path),
        _ => {
            let fetched = fetch()?;
            if let Some(path) = path {
                write_json(path, &fetched)?;
            }
            Ok(fetched)
        }
    }
}

fn deezer_snapshot(
    path: Option<&Path>,
    dataset: &Dataset,
    released: &Path,
) -> Result<Option<deezer::Snapshot>> {
    if let Some(path) = path.filter(|p| p.exists()) {
        return read_json(path).map(Some);
    }
    let previous = read_json::<Dataset>(released)
        .map(|d| deezer::from_dataset(&d))
        .unwrap_or_default();
    match deezer::fetch(&deezer::wanted(dataset), &previous) {
        Ok(snapshot) => {
            if let Some(path) = path {
                write_json(path, &snapshot)?;
            }
            Ok(Some(snapshot))
        }
        Err(e) => {
            eprintln!("deezer: keeping the last release's photos, {e:#}");
            Ok(Some(previous))
        }
    }
}

struct Inputs<'a> {
    base: &'a Path,
    snapshot: Option<&'a Path>,
    fandom: Option<&'a Path>,
    kprofiles: Option<&'a Path>,
    deezer: Option<&'a Path>,
    out: &'a Path,
    metadata: &'a Path,
    quality: &'a Path,
}

fn build(inputs: Inputs) -> Result<()> {
    let started = Instant::now();
    let base: Dataset = read_json(inputs.base)?;
    let snapshot: wikidata::Snapshot = cached(inputs.snapshot, wikidata::fetch)?;
    let fandom: fandom::Snapshot = cached(inputs.fandom, fandom::fetch)?;
    let kprofiles: kprofiles::Snapshot = cached(inputs.kprofiles, kprofiles::fetch)?;
    ensure!(
        kprofiles.posts.len() >= MIN_KPROFILES_POSTS,
        "kprofiles returned too little data ({} posts)",
        kprofiles.posts.len()
    );
    ensure!(
        fandom.pages.len() >= MIN_FANDOM_PAGES,
        "fandom returned too little data ({} pages)",
        fandom.pages.len()
    );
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
    let (mut dataset, report) = merge::merge(base, &snapshot, &fandom, &kprofiles);
    let repaired = validate::validate(&mut dataset, &limits)?;
    let repeated_members = quality::tidy_members(&mut dataset);
    eprintln!("{report:#?}");
    eprintln!("removed {repeated_members} repeated members");
    eprintln!(
        "repaired {repaired} references, {} idols, {} groups",
        dataset.idols.len(),
        dataset.groups.len()
    );

    if let Some(snapshot) = deezer_snapshot(inputs.deezer, &dataset, inputs.out)? {
        eprintln!(
            "deezer filled {} photos",
            deezer::apply(&mut dataset, &snapshot)
        );
    }

    let (out, metadata_path) = (inputs.out, inputs.metadata);
    let quality = quality::report(&dataset, &snapshot, &fandom);
    eprintln!("quality: {:?}", quality.summary);
    write_json(inputs.quality, &quality)?;
    if same_content(out, &dataset) {
        eprintln!("dataset unchanged in {:.1?}", started.elapsed());
        return Ok(());
    }
    dataset.generated_at = now();
    write_json(out, &dataset)?;
    write_json(
        metadata_path,
        &metadata(&dataset, &snapshot, &fandom, &kprofiles),
    )?;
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
        Command::Fandom { out } => {
            let started = Instant::now();
            let snapshot = fandom::fetch()?;
            eprintln!(
                "fetched {} fandom pages in {:.1?}",
                snapshot.pages.len(),
                started.elapsed()
            );
            write_json(&out, &snapshot)?;
        }
        Command::Kprofiles { out } => {
            let started = Instant::now();
            let snapshot = kprofiles::fetch()?;
            eprintln!(
                "fetched {} kprofiles posts in {:.1?}",
                snapshot.posts.len(),
                started.elapsed()
            );
            write_json(&out, &snapshot)?;
        }
        Command::Build {
            base,
            snapshot,
            fandom,
            kprofiles,
            deezer,
            out,
            metadata,
            quality,
        } => build(Inputs {
            base: &base,
            snapshot: snapshot.as_deref(),
            fandom: fandom.as_deref(),
            kprofiles: kprofiles.as_deref(),
            deezer: deezer.as_deref(),
            out: &out,
            metadata: &metadata,
            quality: &quality,
        })?,
    }
    Ok(())
}
