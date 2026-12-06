use anyhow::{Context, Result, bail};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::thread::sleep;
use std::time::Duration;

const ENDPOINT: &str = "https://query.wikidata.org/sparql";
const USER_AGENT: &str = "kdapi/1.0 (https://github.com/castdrian/kdapi)";
const ENTITY_BATCH: usize = 50;
const API: &str = "https://www.wikidata.org/w/api.php";
const PARALLEL_QUERIES: usize = 2;
const ATTEMPTS: u32 = 10;
const MAX_DELAY: Duration = Duration::from_secs(60);

pub const GIRL_GROUP: &str = "Q641066";
pub const BOY_BAND: &str = "Q216337";
pub const FEMALE: &str = "Q6581072";
pub const MALE: &str = "Q6581097";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Entity {
    pub qid: String,
    pub labels: BTreeMap<String, String>,
    pub aliases: BTreeSet<String>,
    pub description: Option<String>,
    pub dates: BTreeMap<String, String>,
    pub height_cm: Option<f64>,
    pub strings: BTreeMap<String, String>,
    pub items: BTreeMap<String, BTreeSet<String>>,
}

impl Entity {
    pub fn item(&self, key: &str) -> impl Iterator<Item = &String> {
        self.items.get(key).into_iter().flatten()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct Link {
    pub person: String,
    pub group: String,
    pub start: Option<String>,
    pub end: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Snapshot {
    pub fetched_at: String,
    pub groups: Vec<Entity>,
    pub people: Vec<Entity>,
    pub links: Vec<Link>,
    pub item_labels: BTreeMap<String, String>,
    pub country_codes: BTreeMap<String, String>,
}

type Row = HashMap<String, String>;

struct Client {
    http: reqwest::blocking::Client,
}

impl Client {
    fn new() -> Result<Self> {
        let http = reqwest::blocking::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(90))
            .build()?;
        Ok(Self { http })
    }

    fn query(&self, sparql: &str) -> Result<Vec<Row>> {
        let mut delay = Duration::from_secs(2);
        for attempt in 1..=ATTEMPTS {
            let response = self
                .http
                .post(ENDPOINT)
                .header("Accept", "application/sparql-results+json")
                .form(&[("query", sparql)])
                .send();
            match response {
                Ok(r) if r.status().is_success() => return parse_rows(r.json()?),
                Ok(r) if r.status() == 429 || r.status().is_server_error() => {
                    let retry_after = r
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.parse::<u64>().ok())
                        .map(Duration::from_secs);
                    eprintln!("wikidata returned {} (attempt {attempt})", r.status());
                    sleep(retry_after.unwrap_or(delay));
                }
                Ok(r) => bail!(
                    "wikidata returned {}: {}",
                    r.status(),
                    r.text().unwrap_or_default()
                ),
                Err(e) => {
                    eprintln!("wikidata request failed (attempt {attempt}): {e}");
                    sleep(delay);
                }
            }
            delay = (delay * 2).min(MAX_DELAY);
        }
        bail!("wikidata query kept failing")
    }

    fn entities(&self, ids: &[String]) -> Result<Vec<Value>> {
        let joined = ids.join("|");
        let params = [
            ("action", "wbgetentities"),
            ("ids", joined.as_str()),
            ("props", "labels|aliases|descriptions|claims"),
            ("languages", "en|mul|ko|ja|zh|zh-hans|zh-hant"),
            ("languagefallback", "0"),
            ("format", "json"),
            ("formatversion", "2"),
        ];
        let mut delay = Duration::from_secs(2);
        for attempt in 1..=ATTEMPTS {
            match self.http.get(API).query(&params).send() {
                Ok(r) if r.status().is_success() => {
                    let json: Value = r.json()?;
                    if json["error"]["code"] == "maxlag" {
                        eprintln!("wikidata api lagging (attempt {attempt})");
                        sleep(delay);
                        delay = (delay * 2).min(MAX_DELAY);
                        continue;
                    }
                    if let Some(error) = json.get("error") {
                        bail!("wikidata api error: {error}");
                    }
                    let entities = json["entities"].as_object().context("missing entities")?;
                    return Ok(entities
                        .values()
                        .filter(|e| e.get("missing").is_none())
                        .cloned()
                        .collect());
                }
                Ok(r) => eprintln!("wikidata api returned {} (attempt {attempt})", r.status()),
                Err(e) => eprintln!("wikidata api request failed (attempt {attempt}): {e}"),
            }
            sleep(delay);
            delay = (delay * 2).min(MAX_DELAY);
        }
        bail!("wikidata api kept failing")
    }
}

fn parse_rows(json: Value) -> Result<Vec<Row>> {
    let bindings = json["results"]["bindings"]
        .as_array()
        .context("missing bindings")?;
    Ok(bindings
        .iter()
        .map(|b| {
            b.as_object()
                .into_iter()
                .flatten()
                .filter_map(|(k, v)| Some((k.clone(), v["value"].as_str()?.to_string())))
                .collect()
        })
        .collect())
}

fn qid(uri: &str) -> String {
    uri.rsplit('/').next().unwrap_or(uri).to_string()
}

fn format_time(time: &str, precision: &str) -> Option<String> {
    let trimmed = time.trim_start_matches('+');
    if trimmed.starts_with('-') {
        return None;
    }
    let date = trimmed.get(..10)?;
    match precision {
        "11" => Some(date.to_string()),
        "10" => Some(date[..7].to_string()),
        "9" => Some(date[..4].to_string()),
        _ => None,
    }
}

const GROUP_PATTERN: &str = "{ ?g wdt:P136/wdt:P279* wd:Q213665 ; wdt:P31/wdt:P279* wd:Q215380 . }
    UNION { VALUES ?t { wd:Q641066 wd:Q216337 wd:Q5741069 } ?g wdt:P31 ?t ; wdt:P495 wd:Q884 . }";

fn ids(client: &Client, variable: &str, sparql: &str) -> Result<Vec<String>> {
    let rows = client.query(sparql)?;
    Ok(rows
        .iter()
        .filter_map(|r| r.get(variable))
        .map(|u| qid(u))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect())
}

fn group_ids(client: &Client) -> Result<Vec<String>> {
    ids(
        client,
        "g",
        &format!("SELECT DISTINCT ?g WHERE {{ {GROUP_PATTERN} }}"),
    )
}

fn person_ids(client: &Client) -> Result<Vec<String>> {
    let members = ids(
        client,
        "p",
        &format!(
            "SELECT DISTINCT ?p WHERE {{ {GROUP_PATTERN} {{ ?p wdt:P463 ?g }} UNION {{ ?g wdt:P527 ?p }} ?p wdt:P31 wd:Q5 . }}"
        ),
    )?;
    let soloists = ids(
        client,
        "p",
        "SELECT DISTINCT ?p WHERE { ?p wdt:P31 wd:Q5 ; wdt:P136/wdt:P279* wd:Q213665 . }",
    )?;
    Ok(members
        .into_iter()
        .chain(soloists)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect())
}

fn entity_batches(client: &Client, ids: &[String]) -> Result<Vec<Value>> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(PARALLEL_QUERIES)
        .build()?;
    let pages: Vec<Vec<Value>> = pool.install(|| {
        ids.par_chunks(ENTITY_BATCH)
            .map(|chunk| client.entities(chunk))
            .collect::<Result<_>>()
    })?;
    Ok(pages.into_iter().flatten().collect())
}

fn usable_statements<'a>(claims: &'a Value, property: &str) -> Vec<&'a Value> {
    let statements: Vec<&Value> = claims[property]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s["rank"] != "deprecated" && s["mainsnak"]["snaktype"] == "value")
        .collect();
    let preferred: Vec<&Value> = statements
        .iter()
        .copied()
        .filter(|s| s["rank"] == "preferred")
        .collect();
    if preferred.is_empty() {
        statements
    } else {
        preferred
    }
}

fn snak_time(snak: &Value) -> Option<String> {
    let value = &snak["datavalue"]["value"];
    format_time(
        value["time"].as_str()?,
        &value["precision"].as_u64()?.to_string(),
    )
}

fn snak_item(snak: &Value) -> Option<String> {
    snak["datavalue"]["value"]["id"]
        .as_str()
        .map(str::to_string)
}

fn snak_text(snak: &Value) -> Option<String> {
    let value = &snak["datavalue"]["value"];
    value
        .as_str()
        .or_else(|| value["text"].as_str())
        .map(str::to_string)
}

fn qualifier_time(statement: &Value, property: &str) -> Option<String> {
    statement["qualifiers"][property]
        .as_array()?
        .iter()
        .find_map(snak_time)
}

fn height_cm(snak: &Value) -> Option<f64> {
    let value = &snak["datavalue"]["value"];
    let amount: f64 = value["amount"]
        .as_str()?
        .trim_start_matches('+')
        .parse()
        .ok()?;
    let unit = value["unit"].as_str()?.rsplit('/').next()?;
    let cm = match unit {
        "Q11573" => amount * 100.0,
        "Q174728" => amount,
        _ => return None,
    };
    (100.0..230.0)
        .contains(&cm)
        .then_some((cm * 10.0).round() / 10.0)
}

const DATE_PROPERTIES: [(&str, &str); 4] = [
    ("P569", "birth"),
    ("P570", "death"),
    ("P571", "inception"),
    ("P576", "dissolved"),
];
const STRING_PROPERTIES: [(&str, &str); 9] = [
    ("P2003", "instagram"),
    ("P2002", "x"),
    ("P2397", "youtube"),
    ("P1902", "spotify"),
    ("P2722", "deezer"),
    ("P7085", "tiktok"),
    ("P856", "website"),
    ("P18", "image"),
    ("P1477", "birthName"),
];
const ITEM_PROPERTIES: [(&str, &str); 5] = [
    ("P21", "sex"),
    ("P27", "citizenship"),
    ("P495", "origin"),
    ("P264", "label"),
    ("P31", "instance"),
];

fn to_entity(raw: &Value) -> Option<Entity> {
    let qid = raw["id"].as_str()?.to_string();
    let mut entity = Entity {
        qid,
        ..Default::default()
    };
    for (lang, label) in raw["labels"].as_object().into_iter().flatten() {
        if let Some(text) = label["value"].as_str() {
            entity.labels.insert(lang.clone(), text.to_string());
        }
    }
    for lang in ["en", "ko"] {
        for alias in raw["aliases"][lang].as_array().into_iter().flatten() {
            if let Some(text) = alias["value"].as_str() {
                entity.aliases.insert(text.to_string());
            }
        }
    }
    entity.description = raw["descriptions"]["en"]["value"]
        .as_str()
        .map(str::to_string);
    let claims = &raw["claims"];
    for (property, key) in DATE_PROPERTIES {
        let best = usable_statements(claims, property)
            .into_iter()
            .filter_map(|s| snak_time(&s["mainsnak"]))
            .max_by_key(String::len);
        if let Some(date) = best {
            entity.dates.insert(key.to_string(), date);
        }
    }
    entity.height_cm = usable_statements(claims, "P2048")
        .into_iter()
        .find_map(|s| height_cm(&s["mainsnak"]));
    for (property, key) in STRING_PROPERTIES {
        if let Some(text) = usable_statements(claims, property)
            .into_iter()
            .find_map(|s| snak_text(&s["mainsnak"]))
        {
            entity.strings.insert(key.to_string(), text);
        }
    }
    for (property, key) in ITEM_PROPERTIES {
        let items: BTreeSet<String> = usable_statements(claims, property)
            .into_iter()
            .filter_map(|s| snak_item(&s["mainsnak"]))
            .collect();
        if !items.is_empty() {
            entity.items.insert(key.to_string(), items);
        }
    }
    Some(entity)
}

fn collect_links(
    raw_people: &[Value],
    raw_groups: &[Value],
    groups: &BTreeSet<String>,
    people: &BTreeSet<String>,
) -> Vec<Link> {
    let mut merged: BTreeMap<(String, String), Link> = BTreeMap::new();
    let mut add = |link: Link| {
        let entry = merged
            .entry((link.person.clone(), link.group.clone()))
            .or_insert_with(|| link.clone());
        if entry.start.is_none() {
            entry.start = link.start;
        }
        if entry.end.is_none() {
            entry.end = link.end;
        }
    };
    for raw in raw_people {
        let Some(person) = raw["id"].as_str() else {
            continue;
        };
        for statement in usable_statements(&raw["claims"], "P463") {
            let Some(group) = snak_item(&statement["mainsnak"]).filter(|g| groups.contains(g))
            else {
                continue;
            };
            add(Link {
                person: person.to_string(),
                group,
                start: qualifier_time(statement, "P580"),
                end: qualifier_time(statement, "P582"),
            });
        }
    }
    for raw in raw_groups {
        let Some(group) = raw["id"].as_str() else {
            continue;
        };
        for statement in usable_statements(&raw["claims"], "P527") {
            let Some(person) = snak_item(&statement["mainsnak"]).filter(|p| people.contains(p))
            else {
                continue;
            };
            add(Link {
                person,
                group: group.to_string(),
                start: qualifier_time(statement, "P580"),
                end: qualifier_time(statement, "P582"),
            });
        }
    }
    merged.into_values().collect()
}

fn value_labels(
    client: &Client,
    entities: &[&Entity],
) -> Result<(BTreeMap<String, String>, BTreeMap<String, String>)> {
    let ids: Vec<String> = entities
        .iter()
        .flat_map(|e| {
            ["citizenship", "origin", "label"]
                .into_iter()
                .flat_map(|k| e.item(k).cloned())
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut labels = BTreeMap::new();
    let mut codes = BTreeMap::new();
    for raw in entity_batches(client, &ids)? {
        let Some(id) = raw["id"].as_str() else {
            continue;
        };
        if let Some(label) = raw["labels"]["en"]["value"]
            .as_str()
            .or_else(|| raw["labels"]["mul"]["value"].as_str())
        {
            labels.insert(id.to_string(), label.to_string());
        }
        if let Some(code) = usable_statements(&raw["claims"], "P297")
            .into_iter()
            .find_map(|s| snak_text(&s["mainsnak"]))
        {
            codes.insert(id.to_string(), code.to_lowercase());
        }
    }
    Ok((labels, codes))
}

pub fn fetch() -> Result<Snapshot> {
    let client = Client::new()?;
    let group_ids = group_ids(&client)?;
    let person_ids = person_ids(&client)?;
    eprintln!(
        "wikidata: {} groups, {} people",
        group_ids.len(),
        person_ids.len()
    );
    let raw_groups = entity_batches(&client, &group_ids)?;
    let raw_people = entity_batches(&client, &person_ids)?;
    let group_set: BTreeSet<String> = group_ids.into_iter().collect();
    let person_set: BTreeSet<String> = person_ids.into_iter().collect();
    let links = collect_links(&raw_people, &raw_groups, &group_set, &person_set);
    let groups: Vec<Entity> = raw_groups.iter().filter_map(to_entity).collect();
    let people: Vec<Entity> = raw_people
        .iter()
        .filter_map(to_entity)
        .filter(|p| p.item("instance").any(|i| i == "Q5"))
        .collect();
    eprintln!("wikidata: {} memberships", links.len());
    let all: Vec<&Entity> = groups.iter().chain(people.iter()).collect();
    let (item_labels, country_codes) = value_labels(&client, &all)?;
    Ok(Snapshot {
        fetched_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        groups,
        people,
        links,
        item_labels,
        country_codes,
    })
}

const THUMBNAIL_WIDTH: u32 = 500;

pub fn commons_image(file: &str) -> String {
    use md5::{Digest, Md5};
    let name = file
        .rsplit('/')
        .next()
        .unwrap_or(file)
        .trim()
        .replace(' ', "_");
    let hash: String = Md5::digest(name.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let rendered = if name.to_lowercase().ends_with(".svg") {
        format!("{THUMBNAIL_WIDTH}px-{name}.png")
    } else {
        format!("{THUMBNAIL_WIDTH}px-{name}")
    };
    let mut url = reqwest::Url::parse("https://upload.wikimedia.org/wikipedia/commons/thumb/")
        .expect("valid base url");
    url.path_segments_mut()
        .expect("base url has path")
        .pop_if_empty()
        .extend([&hash[..1], &hash[..2], &name, &rendered]);
    url.to_string()
}

#[cfg(test)]
mod tests {
    use super::commons_image;

    #[test]
    fn builds_commons_thumbnail_urls() {
        assert_eq!(
            commons_image("KARINA - AESPA - 2025.01.28.jpg"),
            "https://upload.wikimedia.org/wikipedia/commons/thumb/1/1b/KARINA_-_AESPA_-_2025.01.28.jpg/500px-KARINA_-_AESPA_-_2025.01.28.jpg"
        );
        assert!(commons_image("Logo.svg").ends_with("/500px-Logo.svg.png"));
    }
}
