use crate::model::Dataset;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::thread::sleep;
use std::time::Duration;

const TOKEN_URL: &str = "https://accounts.spotify.com/api/token";
const ARTISTS_URL: &str = "https://api.spotify.com/v1/artists";
const SEARCH_URL: &str = "https://api.spotify.com/v1/search";
const SEARCH_PAUSE: Duration = Duration::from_millis(150);
const KOREAN_GENRES: [&str; 6] = ["k-", "korean", "trot", "kpop", "korea", "k pop"];
const BATCH: usize = 50;
const ATTEMPTS: u32 = 6;
const MAX_DELAY: Duration = Duration::from_secs(60);
const CLIENT_ID: &str = "SPOTIFY_CLIENT_ID";
const CLIENT_SECRET: &str = "SPOTIFY_CLIENT_SECRET";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub fetched_at: String,
    pub images: BTreeMap<String, String>,
    #[serde(default)]
    pub matches: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Wanted {
    pub id: String,
    pub names: BTreeSet<String>,
    pub query: String,
}

fn artist_url(id: &str) -> String {
    format!("https://open.spotify.com/artist/{id}")
}

pub fn artist_id(url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(url).ok()?;
    if !parsed.host_str()?.ends_with("spotify.com") {
        return None;
    }
    let mut segments = parsed.path_segments()?.skip_while(|s| *s != "artist");
    segments.next()?;
    let id = segments.next()?;
    (id.len() == 22 && id.chars().all(|c| c.is_ascii_alphanumeric())).then(|| id.to_string())
}

pub fn wanted_artists(dataset: &Dataset) -> BTreeSet<String> {
    let idols = dataset
        .idols
        .iter()
        .filter(|i| i.image_url.is_none())
        .filter_map(|i| i.socials.get("spotify"));
    let groups = dataset
        .groups
        .iter()
        .filter(|g| g.image_url.is_none())
        .filter_map(|g| g.socials.get("spotify"));
    idols
        .chain(groups)
        .filter_map(|url| artist_id(url))
        .collect()
}

fn searchable_names(name: &str, korean: Option<&String>) -> BTreeSet<String> {
    [Some(name), korean.map(String::as_str)]
        .into_iter()
        .flatten()
        .map(normalize)
        .filter(|n| n.chars().count() >= 2)
        .collect()
}

pub fn wanted_searches(dataset: &Dataset) -> Vec<Wanted> {
    let groups = dataset.groups.iter().map(|g| {
        let eligible = g.image_url.is_none() && !g.socials.contains_key("spotify");
        (eligible, &g.id, &g.name, g.names.korean.as_ref())
    });
    let idols = dataset.idols.iter().map(|i| {
        let eligible =
            i.image_url.is_none() && !i.socials.contains_key("spotify") && i.groups.is_empty();
        (eligible, &i.id, &i.name, i.names.korean.as_ref())
    });
    let everyone: Vec<_> = groups.chain(idols).collect();
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for (_, _, name, _) in &everyone {
        *seen.entry(normalize(name)).or_default() += 1;
    }
    everyone
        .into_iter()
        .filter(|(eligible, _, name, _)| *eligible && seen.get(&normalize(name)) == Some(&1))
        .map(|(_, id, name, korean)| Wanted {
            id: id.clone(),
            names: searchable_names(name, korean),
            query: name.clone(),
        })
        .filter(|w| !w.names.is_empty())
        .collect()
}

fn is_korean_act(artist: &Value) -> bool {
    artist["genres"].as_array().is_some_and(|genres| {
        genres
            .iter()
            .filter_map(Value::as_str)
            .any(|g| KOREAN_GENRES.iter().any(|k| g.to_lowercase().contains(k)))
    })
}

fn chosen_artist<'a>(wanted: &Wanted, artists: &'a [Value]) -> Option<&'a Value> {
    let mut fitting = artists.iter().filter(|a| {
        let name = a["name"].as_str().map(normalize).unwrap_or_default();
        wanted.names.contains(&name) && is_korean_act(a)
    });
    let first = fitting.next()?;
    fitting.next().is_none().then_some(first)
}

fn normalize(text: &str) -> String {
    crate::merge::normalize(text)
}

fn env_value(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.trim().is_empty())
}

struct Client {
    http: reqwest::blocking::Client,
    token: String,
}

impl Client {
    fn from_env() -> Result<Option<Self>> {
        let (Some(id), Some(secret)) = (env_value(CLIENT_ID), env_value(CLIENT_SECRET)) else {
            return Ok(None);
        };
        let http = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()?;
        let response: Value = http
            .post(TOKEN_URL)
            .basic_auth(id, Some(secret))
            .form(&[("grant_type", "client_credentials")])
            .send()?
            .error_for_status()
            .context("spotify rejected the client credentials")?
            .json()?;
        let token = response["access_token"]
            .as_str()
            .context("spotify token response had no access_token")?
            .to_string();
        Ok(Some(Self { http, token }))
    }

    fn artists(&self, ids: &[String]) -> Result<Vec<Value>> {
        let joined = ids.join(",");
        let mut delay = Duration::from_secs(2);
        for attempt in 1..=ATTEMPTS {
            let response = self
                .http
                .get(ARTISTS_URL)
                .bearer_auth(&self.token)
                .query(&[("ids", joined.as_str())])
                .send();
            match response {
                Ok(r) if r.status().is_success() => {
                    let json: Value = r.json()?;
                    return Ok(json["artists"].as_array().cloned().unwrap_or_default());
                }
                Ok(r) if r.status() == 429 || r.status().is_server_error() => {
                    let wait = r
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.parse::<u64>().ok())
                        .map(Duration::from_secs)
                        .unwrap_or(delay);
                    eprintln!("spotify returned {} (attempt {attempt})", r.status());
                    sleep(wait.min(MAX_DELAY));
                }
                Ok(r) => bail!(
                    "spotify returned {}: {}",
                    r.status(),
                    r.text().unwrap_or_default()
                ),
                Err(e) => {
                    eprintln!("spotify request failed (attempt {attempt}): {e}");
                    sleep(delay);
                }
            }
            delay = (delay * 2).min(MAX_DELAY);
        }
        bail!("spotify kept failing")
    }

    fn search(&self, query: &str) -> Result<Vec<Value>> {
        let mut delay = Duration::from_secs(2);
        for attempt in 1..=ATTEMPTS {
            let response = self
                .http
                .get(SEARCH_URL)
                .bearer_auth(&self.token)
                .query(&[("q", query), ("type", "artist"), ("limit", "10")])
                .send();
            match response {
                Ok(r) if r.status().is_success() => {
                    let json: Value = r.json()?;
                    return Ok(json["artists"]["items"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default());
                }
                Ok(r) if r.status() == 429 || r.status().is_server_error() => {
                    let wait = r
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.parse::<u64>().ok())
                        .map(Duration::from_secs)
                        .unwrap_or(delay);
                    eprintln!("spotify search returned {} (attempt {attempt})", r.status());
                    sleep(wait.min(MAX_DELAY));
                }
                Ok(r) => bail!(
                    "spotify search returned {}: {}",
                    r.status(),
                    r.text().unwrap_or_default()
                ),
                Err(e) => {
                    eprintln!("spotify search failed (attempt {attempt}): {e}");
                    sleep(delay);
                }
            }
            delay = (delay * 2).min(MAX_DELAY);
        }
        bail!("spotify search kept failing")
    }
}

fn largest_image(artist: &Value) -> Option<(String, String)> {
    let id = artist["id"].as_str()?.to_string();
    let image = artist["images"]
        .as_array()?
        .iter()
        .max_by_key(|i| i["width"].as_u64().unwrap_or(0))?["url"]
        .as_str()?
        .to_string();
    Some((id, image))
}

pub fn fetch(ids: &BTreeSet<String>, searches: &[Wanted]) -> Result<Option<Snapshot>> {
    let Some(client) = Client::from_env()? else {
        eprintln!("spotify: no {CLIENT_ID}/{CLIENT_SECRET}, skipping artist photos");
        return Ok(None);
    };
    let ids: Vec<String> = ids.iter().cloned().collect();
    let mut images = BTreeMap::new();
    for chunk in ids.chunks(BATCH) {
        images.extend(client.artists(chunk)?.iter().filter_map(largest_image));
    }
    eprintln!("spotify: {} photos for {} artists", images.len(), ids.len());
    let mut matches = BTreeMap::new();
    for wanted in searches {
        let artists = client.search(&wanted.query)?;
        if let Some((id, image)) = chosen_artist(wanted, &artists).and_then(largest_image) {
            images.insert(id.clone(), image);
            matches.insert(wanted.id.clone(), id);
        }
        sleep(SEARCH_PAUSE);
    }
    eprintln!(
        "spotify: matched {} of {} searched names",
        matches.len(),
        searches.len()
    );
    Ok(Some(Snapshot {
        fetched_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        images,
        matches,
    }))
}

fn link_matches(dataset: &mut Dataset, snapshot: &Snapshot) {
    let socials = dataset
        .idols
        .iter_mut()
        .map(|i| (&i.id, &mut i.socials))
        .chain(dataset.groups.iter_mut().map(|g| (&g.id, &mut g.socials)));
    for (id, socials) in socials {
        if let Some(artist) = snapshot.matches.get(id) {
            socials
                .entry("spotify".to_string())
                .or_insert_with(|| artist_url(artist));
        }
    }
}

pub fn apply(dataset: &mut Dataset, snapshot: &Snapshot) -> usize {
    link_matches(dataset, snapshot);
    let mut filled = 0;
    let slots = dataset
        .idols
        .iter_mut()
        .map(|i| (&mut i.image_url, i.socials.get("spotify")))
        .chain(
            dataset
                .groups
                .iter_mut()
                .map(|g| (&mut g.image_url, g.socials.get("spotify"))),
        );
    for (image, spotify) in slots {
        if image.is_some() {
            continue;
        }
        if let Some(url) = spotify
            .and_then(|s| artist_id(s))
            .and_then(|id| snapshot.images.get(&id))
        {
            *image = Some(url.clone());
            filled += 1;
        }
    }
    filled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_artist_ids() {
        assert_eq!(
            artist_id("https://open.spotify.com/artist/6RHTUrRF63xao58xh9FXYJ?si=abc").as_deref(),
            Some("6RHTUrRF63xao58xh9FXYJ")
        );
        assert_eq!(
            artist_id("https://open.spotify.com/intl-de/artist/6RHTUrRF63xao58xh9FXYJ").as_deref(),
            Some("6RHTUrRF63xao58xh9FXYJ")
        );
        assert_eq!(
            artist_id("https://open.spotify.com/album/6RHTUrRF63xao58xh9FXYJ"),
            None
        );
        assert_eq!(
            artist_id("https://example.com/artist/6RHTUrRF63xao58xh9FXYJ"),
            None
        );
    }

    #[test]
    fn accepts_only_one_korean_artist_with_the_same_name() {
        let wanted = Wanted {
            id: "group/x".into(),
            names: searchable_names("Billlie", None),
            query: "Billlie".into(),
        };
        let korean =
            serde_json::json!({ "id": "a", "name": "Billlie", "genres": ["k-pop girl group"] });
        let other = serde_json::json!({ "id": "b", "name": "Billlie", "genres": ["indie folk"] });
        let unknown = serde_json::json!({ "id": "c", "name": "Billie", "genres": ["k-pop"] });
        assert_eq!(
            chosen_artist(&wanted, &[other.clone(), korean.clone(), unknown])
                .and_then(|a| a["id"].as_str()),
            Some("a")
        );
        assert!(chosen_artist(&wanted, &[korean.clone(), korean]).is_none());
        assert!(chosen_artist(&wanted, &[other]).is_none());
    }

    #[test]
    fn links_matched_artists_and_fills_photos() {
        let mut dataset = Dataset {
            groups: vec![crate::model::Group {
                id: "group/x".into(),
                name: "X".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let snapshot = Snapshot {
            images: [("6RHTUrRF63xao58xh9FXYJ".to_string(), "photo".to_string())].into(),
            matches: [("group/x".to_string(), "6RHTUrRF63xao58xh9FXYJ".to_string())].into(),
            ..Default::default()
        };
        assert_eq!(apply(&mut dataset, &snapshot), 1);
        assert_eq!(dataset.groups[0].image_url.as_deref(), Some("photo"));
        assert_eq!(
            dataset.groups[0].socials["spotify"],
            "https://open.spotify.com/artist/6RHTUrRF63xao58xh9FXYJ"
        );
    }

    #[test]
    fn skips_names_shared_by_several_entries() {
        let group = |id: &str, name: &str| crate::model::Group {
            id: id.into(),
            name: name.into(),
            ..Default::default()
        };
        let dataset = Dataset {
            groups: vec![
                group("group/a", "Ace"),
                group("group/b", "ACE"),
                group("group/c", "Billlie"),
            ],
            ..Default::default()
        };
        let ids: Vec<String> = wanted_searches(&dataset)
            .into_iter()
            .map(|w| w.id)
            .collect();
        assert_eq!(ids, vec!["group/c"]);
    }

    #[test]
    fn picks_the_largest_image() {
        let artist = serde_json::json!({
            "id": "a",
            "images": [
                { "url": "small", "width": 160 },
                { "url": "large", "width": 640 }
            ]
        });
        assert_eq!(largest_image(&artist), Some(("a".into(), "large".into())));
    }
}
