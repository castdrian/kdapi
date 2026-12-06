use crate::merge::normalize;
use crate::model::{Dataset, Tenure};
use anyhow::{Result, bail};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Mutex;
use std::thread::sleep;
use std::time::{Duration, Instant};

const API: &str = "https://api.deezer.com";
const INTERVAL: Duration = Duration::from_millis(110);
const WORKERS: usize = 8;
const ASIAN_MUSIC: u64 = 16;
const QUOTA_WAIT: Duration = Duration::from_secs(6);
const ATTEMPTS: u32 = 6;
const ALBUMS_CHECKED: usize = 3;
const MIN_NAME_LENGTH: usize = 3;
const KOREAN_GENRES: [&str; 3] = ["k-pop", "kpop", "asian"];
const KOREAN_LABELS: [&str; 14] = [
    "kakao",
    "genie",
    "dreamus",
    "stonemusic",
    "loen",
    "cjenm",
    "mnet",
    "warnermusickorea",
    "sonymusickorea",
    "universalmusickorea",
    "hybe",
    "smentertainment",
    "jypentertainment",
    "ygentertainment",
];
const COMPANY_SUFFIXES: [&str; 10] = [
    "entertainment",
    "ent",
    "music",
    "inc",
    "co",
    "corp",
    "corporation",
    "company",
    "label",
    "labels",
];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub fetched_at: String,
    pub images: BTreeMap<String, String>,
    pub links: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Lookup {
    Known(String),
    Search {
        names: BTreeSet<String>,
        query: String,
        companies: BTreeSet<String>,
    },
}

pub fn artist_url(id: &str) -> String {
    format!("https://www.deezer.com/artist/{id}")
}

pub fn artist_id(url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(url).ok()?;
    if !parsed.host_str()?.ends_with("deezer.com") {
        return None;
    }
    let mut segments = parsed.path_segments()?.skip_while(|s| *s != "artist");
    segments.next()?;
    let id = segments.next()?;
    (!id.is_empty() && id.chars().all(|c| c.is_ascii_digit())).then(|| id.to_string())
}

fn company_key(name: &str) -> String {
    let normalized = normalize(name);
    COMPANY_SUFFIXES
        .iter()
        .find_map(|suffix| normalized.strip_suffix(suffix))
        .filter(|stripped| stripped.chars().count() >= 2)
        .map_or(normalized.clone(), str::to_string)
}

fn company_keys(companies: &[Tenure]) -> BTreeSet<String> {
    companies.iter().map(|c| company_key(&c.name)).collect()
}

fn searchable_names(name: &str, korean: Option<&String>) -> BTreeSet<String> {
    [Some(name), korean.map(String::as_str)]
        .into_iter()
        .flatten()
        .map(normalize)
        .filter(|n| n.chars().count() >= MIN_NAME_LENGTH)
        .collect()
}

struct Candidate<'a> {
    id: &'a str,
    name: &'a str,
    korean: Option<&'a String>,
    companies: &'a [Tenure],
    socials: &'a BTreeMap<String, String>,
    searchable: bool,
}

pub fn wanted(dataset: &Dataset) -> BTreeMap<String, Lookup> {
    let groups = dataset
        .groups
        .iter()
        .filter(|g| g.image_url.is_none())
        .map(|g| Candidate {
            id: &g.id,
            name: &g.name,
            korean: g.names.korean.as_ref(),
            companies: &g.companies,
            socials: &g.socials,
            searchable: true,
        });
    let idols = dataset
        .idols
        .iter()
        .filter(|i| i.image_url.is_none())
        .map(|i| Candidate {
            id: &i.id,
            name: &i.name,
            korean: i.names.korean.as_ref(),
            companies: &i.companies,
            socials: &i.socials,
            searchable: i.groups.is_empty(),
        });
    let mut name_counts: HashMap<String, usize> = HashMap::new();
    for name in dataset
        .groups
        .iter()
        .map(|g| &g.name)
        .chain(dataset.idols.iter().map(|i| &i.name))
    {
        *name_counts.entry(normalize(name)).or_default() += 1;
    }
    groups
        .chain(idols)
        .filter_map(|c| {
            if let Some(id) = c.socials.get("deezer").and_then(|u| artist_id(u)) {
                return Some((c.id.to_string(), Lookup::Known(id)));
            }
            let unique = name_counts.get(&normalize(c.name)) == Some(&1);
            let names = searchable_names(c.name, c.korean);
            (c.searchable && unique && !names.is_empty()).then(|| {
                (
                    c.id.to_string(),
                    Lookup::Search {
                        names,
                        query: c.name.to_string(),
                        companies: company_keys(c.companies),
                    },
                )
            })
        })
        .collect()
}

fn picture(artist: &Value) -> Option<String> {
    artist["picture_xl"]
        .as_str()
        .filter(|url| !url.contains("/artist//"))
        .map(str::to_string)
}

fn same_name<'a>(names: &BTreeSet<String>, artists: &'a [Value]) -> Option<&'a Value> {
    let mut fitting = artists.iter().filter(|a| {
        a["name"]
            .as_str()
            .is_some_and(|name| names.contains(&normalize(name)))
    });
    let first = fitting.next()?;
    fitting.next().is_none().then_some(first)
}

struct Release {
    label: String,
    genres: Vec<String>,
}

fn release(album: &Value) -> Release {
    Release {
        label: album["label"].as_str().map(normalize).unwrap_or_default(),
        genres: album["genres"]["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|g| g["name"].as_str())
            .map(str::to_lowercase)
            .collect(),
    }
}

fn is_korean_release(release: &Release, companies: &BTreeSet<String>) -> bool {
    let label = &release.label;
    let label_matches_company = !label.is_empty()
        && companies
            .iter()
            .any(|c| label.contains(c.as_str()) || c.contains(label.as_str()));
    let korean_label = KOREAN_LABELS.iter().any(|k| label.contains(k));
    let korean_genre = release
        .genres
        .iter()
        .any(|g| KOREAN_GENRES.iter().any(|k| g.contains(k)));
    label_matches_company || korean_label || korean_genre
}

struct Client {
    http: reqwest::blocking::Client,
    next_turn: Mutex<Instant>,
}

impl Client {
    fn new() -> Result<Self> {
        Ok(Self {
            http: reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(60))
                .user_agent("kdapi-builder (https://github.com/castdrian/kdapi)")
                .build()?,
            next_turn: Mutex::new(Instant::now()),
        })
    }

    fn wait_turn(&self) {
        let now = Instant::now();
        let at = {
            let mut next = self.next_turn.lock().unwrap_or_else(|e| e.into_inner());
            let at = (*next).max(now);
            *next = at + INTERVAL;
            at
        };
        sleep(at.saturating_duration_since(now));
    }

    fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        let mut delay = Duration::from_secs(2);
        for attempt in 1..=ATTEMPTS {
            self.wait_turn();
            let response = self.http.get(format!("{API}{path}")).query(query).send();
            match response.and_then(|r| r.error_for_status()) {
                Ok(r) => {
                    let json: Value = r.json()?;
                    match json["error"]["code"].as_u64() {
                        None => return Ok(json),
                        Some(4) => {
                            eprintln!("deezer quota reached (attempt {attempt})");
                            sleep(QUOTA_WAIT);
                        }
                        Some(800) => return Ok(Value::Null),
                        Some(code) => bail!("deezer returned error {code} for {path}"),
                    }
                }
                Err(e) => {
                    eprintln!("deezer request failed (attempt {attempt}): {e}");
                    sleep(delay);
                    delay *= 2;
                }
            }
        }
        bail!("deezer kept failing for {path}")
    }

    fn artist(&self, id: &str) -> Result<Value> {
        self.get(&format!("/artist/{id}"), &[])
    }

    fn search(&self, query: &str) -> Result<Vec<Value>> {
        let json = self.get("/search/artist", &[("q", query), ("limit", "10")])?;
        Ok(json["data"].as_array().cloned().unwrap_or_default())
    }

    fn releases(&self, artist: &str) -> Result<Vec<Release>> {
        let albums = self.get(&format!("/artist/{artist}/albums"), &[("limit", "25")])?;
        let listed = albums["data"].as_array().cloned().unwrap_or_default();
        if listed
            .iter()
            .any(|a| a["genre_id"].as_u64() == Some(ASIAN_MUSIC))
        {
            return Ok(vec![Release {
                label: String::new(),
                genres: vec!["asian".into()],
            }]);
        }
        listed
            .iter()
            .filter_map(|a| a["id"].as_u64())
            .take(ALBUMS_CHECKED)
            .map(|id| self.get(&format!("/album/{id}"), &[]).map(|a| release(&a)))
            .collect()
    }

    fn found(&self, lookup: &Lookup) -> Result<Option<(String, String)>> {
        match lookup {
            Lookup::Known(id) => {
                let artist = self.artist(id)?;
                Ok(picture(&artist).map(|p| (id.clone(), p)))
            }
            Lookup::Search {
                names,
                query,
                companies,
            } => {
                let artists = self.search(query)?;
                let Some(artist) = same_name(names, &artists) else {
                    return Ok(None);
                };
                let (Some(id), Some(photo)) = (artist["id"].as_u64(), picture(artist)) else {
                    return Ok(None);
                };
                let id = id.to_string();
                let korean = self
                    .releases(&id)?
                    .iter()
                    .any(|r| is_korean_release(r, companies));
                Ok(korean.then_some((id, photo)))
            }
        }
    }
}

pub fn from_dataset(dataset: &Dataset) -> Snapshot {
    let mut snapshot = Snapshot::default();
    let entries = dataset
        .idols
        .iter()
        .map(|i| (&i.id, &i.image_url, &i.socials))
        .chain(
            dataset
                .groups
                .iter()
                .map(|g| (&g.id, &g.image_url, &g.socials)),
        );
    for (id, image, socials) in entries {
        let photo = image.as_ref().filter(|url| url.contains(".dzcdn.net/"));
        let artist = socials.get("deezer").and_then(|url| artist_id(url));
        if let (Some(photo), Some(artist)) = (photo, artist) {
            snapshot.images.insert(id.clone(), photo.clone());
            snapshot.links.insert(id.clone(), artist);
        }
    }
    snapshot
}

fn remembered(previous: &Snapshot, entry: &str) -> Option<(String, String)> {
    Some((
        previous.links.get(entry)?.clone(),
        previous.images.get(entry)?.clone(),
    ))
}

pub fn fetch(wanted: &BTreeMap<String, Lookup>, previous: &Snapshot) -> Result<Snapshot> {
    let client = Client::new()?;
    let mut snapshot = Snapshot {
        fetched_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        ..Default::default()
    };
    let found = rayon::ThreadPoolBuilder::new()
        .num_threads(WORKERS)
        .build()?
        .install(|| {
            wanted
                .par_iter()
                .map(|(entry, lookup)| {
                    let found = client.found(lookup).unwrap_or_else(|e| {
                        eprintln!("deezer: keeping the last photo for {entry}, {e:#}");
                        remembered(previous, entry)
                    });
                    found.map(|f| (entry.clone(), f))
                })
                .collect::<Vec<_>>()
        });
    for (entry, (artist, photo)) in found.into_iter().flatten() {
        snapshot.images.insert(entry.clone(), photo);
        snapshot.links.insert(entry, artist);
    }
    eprintln!(
        "deezer: {} photos for {} entries without one",
        snapshot.images.len(),
        wanted.len()
    );
    Ok(snapshot)
}

pub fn apply(dataset: &mut Dataset, snapshot: &Snapshot) -> usize {
    let mut filled = 0;
    let entries = dataset
        .idols
        .iter_mut()
        .map(|i| (&i.id, &mut i.image_url, &mut i.socials))
        .chain(
            dataset
                .groups
                .iter_mut()
                .map(|g| (&g.id, &mut g.image_url, &mut g.socials)),
        );
    for (id, image, socials) in entries {
        if image.is_some() {
            continue;
        }
        if let Some(photo) = snapshot.images.get(id) {
            *image = Some(photo.clone());
            filled += 1;
        }
        if let Some(artist) = snapshot.links.get(id) {
            socials
                .entry("deezer".to_string())
                .or_insert_with(|| artist_url(artist));
        }
    }
    filled
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Group;
    use serde_json::json;

    fn group(id: &str, name: &str) -> Group {
        Group {
            id: id.into(),
            name: name.into(),
            ..Default::default()
        }
    }

    #[test]
    fn reads_artist_ids() {
        assert_eq!(
            artist_id("https://www.deezer.com/en/artist/150971252").as_deref(),
            Some("150971252")
        );
        assert_eq!(artist_id("https://www.deezer.com/album/971923601"), None);
        assert_eq!(artist_id("https://example.com/artist/1"), None);
    }

    #[test]
    fn plans_known_links_and_unique_name_searches() {
        let mut known = group("group/a", "Ace");
        known.socials.insert("deezer".into(), artist_url("42"));
        let dataset = Dataset {
            groups: vec![
                known,
                group("group/b", "ACE"),
                group("group/c", "Billlie"),
                group("group/d", "B"),
            ],
            ..Default::default()
        };
        let plan = wanted(&dataset);
        assert_eq!(plan.get("group/a"), Some(&Lookup::Known("42".into())));
        assert!(!plan.contains_key("group/b"));
        assert!(matches!(plan.get("group/c"), Some(Lookup::Search { .. })));
        assert!(!plan.contains_key("group/d"));
    }

    #[test]
    fn needs_exactly_one_artist_with_the_name() {
        let names = searchable_names("Billlie", None);
        let billlie = json!({ "id": 1, "name": "Billlie" });
        let billie = json!({ "id": 2, "name": "Billie" });
        assert_eq!(
            same_name(&names, &[billie.clone(), billlie.clone()]).map(|a| a["id"].clone()),
            Some(json!(1))
        );
        assert!(same_name(&names, &[billlie.clone(), billlie]).is_none());
        assert!(same_name(&names, &[billie]).is_none());
    }

    #[test]
    fn recognises_korean_releases() {
        let companies = company_keys(&[Tenure {
            name: "Mystic Story".into(),
            start: None,
            end: None,
        }]);
        let label = |label: &str, genre: &str| {
            release(&json!({ "label": label, "genres": { "data": [{ "name": genre }] } }))
        };
        assert!(is_korean_release(
            &label("MYSTIC STORY", "Dance"),
            &companies
        ));
        assert!(is_korean_release(
            &label("Kakao Entertainment", "Pop"),
            &companies
        ));
        assert!(is_korean_release(&label("Some Label", "K-Pop"), &companies));
        assert!(!is_korean_release(
            &label("Atlantic Records", "Pop"),
            &companies
        ));
    }

    #[test]
    fn rejects_placeholder_pictures() {
        assert_eq!(
            picture(
                &json!({ "picture_xl": "https://cdn-images.dzcdn.net/images/artist//1000x1000-000000-80-0-0.jpg" })
            ),
            None
        );
    }

    #[test]
    fn remembers_photos_from_the_last_release() {
        let mut billlie = group("group/c", "Billlie");
        billlie.image_url = Some(
            "https://cdn-images.dzcdn.net/images/artist/abc/1000x1000-000000-80-0-0.jpg".into(),
        );
        billlie
            .socials
            .insert("deezer".into(), artist_url("150971252"));
        let mut wiki = group("group/d", "IVE");
        wiki.image_url = Some("https://static.wikia.nocookie.net/kpop/x.png".into());
        let previous = from_dataset(&Dataset {
            groups: vec![billlie, wiki],
            ..Default::default()
        });
        assert_eq!(previous.links.len(), 1);
        assert_eq!(
            remembered(&previous, "group/c")
                .map(|(artist, _)| artist)
                .as_deref(),
            Some("150971252")
        );
    }

    #[test]
    fn fills_photos_and_links() {
        let mut dataset = Dataset {
            groups: vec![group("group/c", "Billlie")],
            ..Default::default()
        };
        let snapshot = Snapshot {
            images: [("group/c".to_string(), "photo".to_string())].into(),
            links: [("group/c".to_string(), "150971252".to_string())].into(),
            ..Default::default()
        };
        assert_eq!(apply(&mut dataset, &snapshot), 1);
        assert_eq!(dataset.groups[0].image_url.as_deref(), Some("photo"));
        assert_eq!(
            dataset.groups[0].socials["deezer"],
            "https://www.deezer.com/artist/150971252"
        );
    }
}
