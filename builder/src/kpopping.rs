use crate::model::{
    Color, Country, Fandom, Gender, Group, GroupRef, GroupType, Idol, Member, Membership, Names,
    Socials, Sources, Tenure,
};
use crate::text::{
    clean, non_empty, parse_cm, parse_compact_number, parse_date, parse_kg, parse_period,
    parse_rank, slug_from_url, social_key, split_list, strip_label,
};
use anyhow::{Context, Result};
use rayon::prelude::*;
use regex::Regex;
use scraper::{ElementRef, Html, Node, Selector};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

macro_rules! selector {
    ($name:ident, $css:expr) => {
        static $name: LazyLock<Selector> = LazyLock::new(|| Selector::parse($css).unwrap());
    };
}

selector!(CANONICAL, r#"link[rel="canonical"]"#);
selector!(OG_IMAGE, r#"meta[property="og:image"]"#);
selector!(META_DESCRIPTION, r#"meta[name="description"]"#);
selector!(H1, "h1");
selector!(NATIVE_NAME, "h2 .native-name");
selector!(DFN, "dfn");
selector!(EQUAL, ".data-grid .equal");
selector!(STRONG, "strong");
selector!(PARAGRAPH, "p");
selector!(ICON, "i");
selector!(SPAN, "span");
selector!(LINK, "a[href]");
selector!(FLAG, ".flag-icon");
selector!(CELL, "section.cell");
selector!(CELL_NAME, ".name");
selector!(CELL_VALUE, ".value");
selector!(FANDOM_BOX, ".fandom-box");
selector!(LEGEND, ".legend");
selector!(RECTANGLE, ".rectangle");
selector!(SOCIAL_LINK, ".socials a[href]");
selector!(STAT, ".stat-icons .stat");
selector!(ENCYCLOPEDIA, ".box.encyclopedia");
selector!(INTRODUCTION_ANCHOR, "#Introduction");
selector!(MEMBERS, "div.members");
selector!(MEMBER_LINK, "a.member[href]");
selector!(PROFILE_LINK, r#"a[href*="/profiles/"]"#);

static HEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"#[0-9A-Fa-f]{6}\b").unwrap());
static FLAG_CODE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"flag-icon-([a-z]{2})\b").unwrap());

fn text_of(element: ElementRef) -> String {
    clean(&element.text().collect::<Vec<_>>().join(" "))
}

fn rich_text_of(element: ElementRef) -> String {
    let mut out = String::new();
    for node in element.descendants() {
        match node.value() {
            Node::Text(text) => out.push_str(text),
            Node::Element(el) if el.name() == "br" => out.push('\n'),
            _ => {}
        }
    }
    out.split('\n')
        .map(clean)
        .collect::<Vec<_>>()
        .join("\n")
        .split("\n\n\n")
        .collect::<Vec<_>>()
        .join("\n\n")
        .trim()
        .to_string()
}

fn profile_slug(href: &str, kind: &str) -> Option<String> {
    let marker = format!("/profiles/{kind}/");
    let rest = href.split(marker.as_str()).nth(1)?;
    slug_from_url(&format!("x/{rest}"))
}

fn normalize_label(label: &str) -> String {
    let lowered = label.to_lowercase().replace("(s)", "");
    let without_parens = Regex::new(r"\([^)]*\)").unwrap().replace_all(&lowered, "");
    without_parens
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

struct GridEntry<'a> {
    label: String,
    label_element: ElementRef<'a>,
    value: ElementRef<'a>,
}

fn grid_entries(doc: &Html) -> Vec<GridEntry<'_>> {
    let equals: Vec<ElementRef> = doc.select(&EQUAL).collect();
    let mut entries = Vec::new();
    let mut i = 0;
    while i < equals.len() {
        let element = equals[i];
        let strongs: Vec<ElementRef> = element.select(&STRONG).collect();
        if strongs.is_empty() {
            i += 1;
            continue;
        }
        let paragraphs: Vec<ElementRef> = element.select(&PARAGRAPH).collect();
        if !paragraphs.is_empty() && paragraphs.len() == strongs.len() {
            for (strong, paragraph) in strongs.iter().zip(paragraphs) {
                entries.push(GridEntry {
                    label: strip_label(&text_of(*strong)),
                    label_element: *strong,
                    value: paragraph,
                });
            }
            i += 1;
            continue;
        }
        if let Some(next) = equals.get(i + 1) {
            entries.push(GridEntry {
                label: strip_label(&text_of(strongs[0])),
                label_element: element,
                value: *next,
            });
            i += 2;
        } else {
            i += 1;
        }
    }
    entries
}

struct Cell<'a> {
    label: String,
    name: ElementRef<'a>,
    value: ElementRef<'a>,
    in_companies: bool,
}

fn cells(doc: &Html) -> Vec<Cell<'_>> {
    doc.select(&CELL)
        .filter_map(|cell| {
            let name = cell.select(&CELL_NAME).next()?;
            let value = cell.select(&CELL_VALUE).next()?;
            let in_companies = cell
                .ancestors()
                .filter_map(ElementRef::wrap)
                .any(|a| a.value().id() == Some("star-companies"));
            Some(Cell {
                label: normalize_label(&strip_label(&text_of(name))),
                name,
                value,
                in_companies,
            })
        })
        .collect()
}

fn canonical_url(doc: &Html) -> Option<String> {
    doc.select(&CANONICAL)
        .next()
        .and_then(|l| l.value().attr("href"))
        .map(str::to_string)
}

fn stage_name(doc: &Html) -> Option<String> {
    let h1 = doc.select(&H1).next()?;
    h1.children()
        .find_map(|child| child.value().as_text().map(|t| t.to_string()))
        .and_then(|t| non_empty(&t))
}

fn native_names(doc: &Html, names: &mut Names) {
    for element in doc.select(&NATIVE_NAME) {
        let Some(dfn) = element.select(&DFN).next() else {
            continue;
        };
        let label = text_of(dfn).to_lowercase();
        let full = text_of(element);
        let value = non_empty(full.strip_prefix(&text_of(dfn)).unwrap_or(&full));
        if label.contains("korean") {
            names.korean = value;
        } else if label.contains("japanese") {
            names.japanese = value;
        } else if label.contains("chinese") {
            names.chinese = value;
        }
    }
}

fn image_url(doc: &Html) -> Option<String> {
    doc.select(&OG_IMAGE)
        .filter_map(|m| m.value().attr("content"))
        .find(|c| c.contains("/documents/") && !c.contains("favicon"))
        .map(str::to_string)
}

fn description(doc: &Html) -> Option<String> {
    let intro = doc
        .select(&ENCYCLOPEDIA)
        .find(|b| b.select(&INTRODUCTION_ANCHOR).next().is_some())
        .and_then(|b| {
            b.children()
                .filter_map(ElementRef::wrap)
                .find(|c| c.value().name() == "p")
        })
        .map(rich_text_of)
        .filter(|t| !t.is_empty());
    intro.or_else(|| {
        doc.select(&META_DESCRIPTION)
            .next()
            .and_then(|m| m.value().attr("content"))
            .and_then(non_empty)
    })
}

fn socials(doc: &Html) -> Socials {
    let mut out = Socials::new();
    for link in doc.select(&SOCIAL_LINK) {
        if let Some((key, url)) = link.value().attr("href").and_then(social_key) {
            out.entry(key.to_string()).or_insert(url);
        }
    }
    out
}

fn country(value: ElementRef) -> Option<Country> {
    let name = non_empty(&text_of(value))?;
    let code = value
        .select(&FLAG)
        .next()
        .and_then(|f| f.value().attr("class"))
        .and_then(|c| FLAG_CODE.captures(c))
        .map(|c| c[1].to_string());
    Some(Country { name, code })
}

fn colors(value: ElementRef) -> Vec<Color> {
    let boxes: Vec<Color> = value
        .select(&FANDOM_BOX)
        .filter_map(|b| {
            let name = b
                .select(&LEGEND)
                .next()
                .map(text_of)
                .and_then(|t| non_empty(&t))?;
            let hex = b
                .select(&RECTANGLE)
                .next()
                .and_then(|r| r.value().attr("style"))
                .and_then(|s| HEX.find(s))
                .map(|m| m.as_str().to_uppercase());
            Some(Color { name, hex })
        })
        .collect();
    if !boxes.is_empty() {
        return boxes;
    }
    split_list(&text_of(value))
        .into_iter()
        .map(|name| Color { name, hex: None })
        .collect()
}

fn companies(cells: &[Cell]) -> Vec<Tenure> {
    let mut seen = HashSet::new();
    cells
        .iter()
        .filter(|c| c.in_companies)
        .filter_map(|c| {
            let name = strip_label(&text_of(c.name));
            if name.is_empty() || name == "-" {
                return None;
            }
            let (start, end) = parse_period(&text_of(c.value));
            seen.insert((name.clone(), start.clone()))
                .then_some(Tenure { name, start, end })
        })
        .collect()
}

fn wins(doc: &Html) -> Option<u32> {
    doc.select(&STAT).find_map(|stat| {
        let icon = stat.select(&ICON).next()?.value().attr("class")?;
        icon.contains("fa-trophy")
            .then(|| stat.select(&STRONG).next().map(text_of))
            .flatten()
            .and_then(|t| parse_compact_number(&t))
    })
}

fn is_active_state(text: &str) -> bool {
    let lower = text.to_lowercase();
    !(lower.contains("disband")
        || lower.contains("inactive")
        || lower.contains("retired")
        || lower.contains("deceased"))
}

fn years_end(active_years: &str) -> Option<String> {
    let (_, end) = parse_period(active_years);
    end
}

fn group_ref(value: ElementRef) -> Vec<GroupRef> {
    let linked: Vec<GroupRef> = value
        .select(&LINK)
        .filter_map(|a| {
            let slug = profile_slug(a.value().attr("href")?, "group")?;
            Some(GroupRef {
                id: Some(format!("group/{slug}")),
                name: non_empty(&text_of(a))?,
            })
        })
        .collect();
    if !linked.is_empty() {
        return linked;
    }
    split_list(&text_of(value))
        .into_iter()
        .map(|name| GroupRef { id: None, name })
        .collect()
}

pub fn parse_idol(doc: &Html, url: &str) -> Option<Idol> {
    let slug = profile_slug(url, "idol")?;
    let mut idol = Idol {
        id: format!("idol/{slug}"),
        name: stage_name(doc)?,
        names: Names::default(),
        gender: None,
        active: true,
        birth_date: None,
        death_date: None,
        debut_date: None,
        active_years: None,
        height_cm: None,
        weight_kg: None,
        blood_type: None,
        mbti: None,
        zodiac: None,
        country: None,
        hometown: None,
        companies: Vec::new(),
        groups: Vec::new(),
        positions: Vec::new(),
        languages: Vec::new(),
        education: Vec::new(),
        training_period: None,
        representative_colors: Vec::new(),
        fandom: Fandom::default(),
        socials: socials(doc),
        image_url: image_url(doc),
        description: description(doc),
        rank: None,
        sources: Sources {
            kpopping: Some(url.to_string()),
            wikidata: None,
            fandom: None,
            kprofiles: None,
        },
    };
    native_names(doc, &mut idol.names);

    for entry in grid_entries(doc) {
        let value = text_of(entry.value);
        let group_link = entry
            .value
            .select(&LINK)
            .find_map(|a| profile_slug(a.value().attr("href")?, "group").map(|s| (s, text_of(a))));
        if let Some((group_slug, group_name)) = group_link {
            let icon_class = entry
                .label_element
                .select(&ICON)
                .filter_map(|i| i.value().attr("class"))
                .collect::<Vec<_>>()
                .join(" ");
            let years = entry
                .label_element
                .select(&SPAN)
                .next()
                .map(text_of)
                .map(|t| t.trim_matches(['(', ')']).to_string())
                .filter(|t| !t.is_empty());
            idol.groups.push(Membership {
                id: Some(format!("group/{group_slug}")),
                name: non_empty(&group_name).unwrap_or(group_slug),
                current: icon_class.contains("fa-play-circle"),
                years,
            });
            continue;
        }
        match entry.label.to_lowercase().as_str() {
            "hometown" => idol.hometown = non_empty(&value),
            "country" => idol.country = country(entry.value),
            "full name" => idol.names.full = non_empty(&value),
            "native name" => idol.names.native = non_empty(&value),
            "birthday" => idol.birth_date = parse_date(&value),
            "passed away" => idol.death_date = parse_date(&value),
            "blood type" => {
                idol.blood_type = non_empty(&value.to_uppercase().replace(['+', '-'], ""))
                    .filter(|b| matches!(b.as_str(), "A" | "B" | "O" | "AB"))
            }
            "height" => idol.height_cm = parse_cm(&value),
            "weight" => idol.weight_kg = parse_kg(&value),
            _ => {}
        }
    }

    let cells = cells(doc);
    idol.companies = companies(&cells);
    for cell in cells.iter().filter(|c| !c.in_companies) {
        let value = text_of(cell.value);
        match cell.label.as_str() {
            "current state" => idol.active = is_active_state(&value),
            "active years" => idol.active_years = non_empty(&value),
            "debut" => idol.debut_date = parse_date(&value),
            "zodiac sign" => idol.zodiac = non_empty(&value),
            "language" => idol.languages = split_list(&value),
            "education" => idol.education = split_list(&value),
            "mbti" => idol.mbti = non_empty(&value).map(|m| m.to_uppercase()),
            "training period" => idol.training_period = non_empty(&value),
            "kpopping rank" => idol.rank = parse_rank(&value),
            "fandom" => idol.fandom.name = non_empty(&value),
            "fandom color" => idol.fandom.colors = colors(cell.value),
            "representative color" => idol.representative_colors = colors(cell.value),
            _ => {}
        }
    }
    if idol.death_date.is_some() {
        idol.active = false;
    }
    Some(idol)
}

pub fn parse_group(doc: &Html, url: &str) -> Option<Group> {
    let slug = profile_slug(url, "group")?;
    let mut group = Group {
        id: format!("group/{slug}"),
        name: stage_name(doc)?,
        names: Names::default(),
        r#type: None,
        active: true,
        debut_date: None,
        disband_date: None,
        active_years: None,
        country: None,
        companies: Vec::new(),
        members: Vec::new(),
        parent: None,
        subunits: Vec::new(),
        fandom: Fandom::default(),
        socials: socials(doc),
        image_url: image_url(doc),
        description: description(doc),
        wins: wins(doc),
        rank: None,
        sources: Sources {
            kpopping: Some(url.to_string()),
            wikidata: None,
            fandom: None,
            kprofiles: None,
        },
    };
    native_names(doc, &mut group.names);

    let cells = cells(doc);
    group.companies = companies(&cells);
    for cell in cells.iter().filter(|c| !c.in_companies) {
        let value = text_of(cell.value);
        match cell.label.as_str() {
            "current state" => group.active = is_active_state(&value),
            "active years" => group.active_years = non_empty(&value),
            "debut" => group.debut_date = parse_date(&value),
            "country" => group.country = country(cell.value),
            "kpopping rank" => group.rank = parse_rank(&value),
            "fandom" => group.fandom.name = non_empty(&value),
            "fandom color" => group.fandom.colors = colors(cell.value),
            "main group" => group.parent = group_ref(cell.value).into_iter().next(),
            "subgroup" => group.subunits = group_ref(cell.value),
            _ => {}
        }
    }
    if !group.active {
        group.disband_date = group.active_years.as_deref().and_then(years_end);
    }

    let mut seen = HashSet::new();
    for block in doc.select(&MEMBERS) {
        let former = block
            .prev_siblings()
            .filter_map(ElementRef::wrap)
            .next()
            .is_some_and(|prev| prev.value().name() == "h3" && text_of(prev).contains("Past"));
        for link in block.select(&MEMBER_LINK) {
            let Some(member_slug) = link
                .value()
                .attr("href")
                .and_then(|h| profile_slug(h, "idol"))
            else {
                continue;
            };
            if !seen.insert(member_slug.clone()) {
                continue;
            }
            let name = link
                .select(&STRONG)
                .next()
                .map(text_of)
                .and_then(|t| non_empty(&t))
                .unwrap_or_else(|| member_slug.clone());
            group.members.push(Member {
                id: Some(format!("idol/{member_slug}")),
                name,
                current: !former,
            });
        }
    }
    Some(group)
}

pub enum ListKind {
    FemaleIdols,
    MaleIdols,
    GirlGroups,
    BoyGroups,
    CoedGroups,
}

enum Parsed {
    Idol(Box<Idol>),
    Group(Box<Group>),
    List(ListKind, Vec<String>),
    Skipped,
}

fn list_kind(url: &str) -> Option<ListKind> {
    Some(
        match url.trim_end_matches('/').rsplit_once("/profiles/")?.1 {
            "the-idols/women" => ListKind::FemaleIdols,
            "the-idols/men" => ListKind::MaleIdols,
            "the-groups/women" => ListKind::GirlGroups,
            "the-groups/men" => ListKind::BoyGroups,
            "the-groups/coed" => ListKind::CoedGroups,
            _ => return None,
        },
    )
}

fn parse_file(path: &Path) -> Result<Parsed> {
    let html =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let doc = Html::parse_document(&html);
    let Some(url) = canonical_url(&doc) else {
        return Ok(Parsed::Skipped);
    };
    if let Some(kind) = list_kind(&url) {
        let kind_path = match kind {
            ListKind::FemaleIdols | ListKind::MaleIdols => "idol",
            _ => "group",
        };
        let slugs = doc
            .select(&PROFILE_LINK)
            .filter_map(|a| profile_slug(a.value().attr("href")?, kind_path))
            .collect();
        return Ok(Parsed::List(kind, slugs));
    }
    if url.contains("/profiles/idol/") {
        return Ok(parse_idol(&doc, &url).map_or(Parsed::Skipped, |i| Parsed::Idol(Box::new(i))));
    }
    if url.contains("/profiles/group/") {
        return Ok(parse_group(&doc, &url).map_or(Parsed::Skipped, |g| Parsed::Group(Box::new(g))));
    }
    Ok(Parsed::Skipped)
}

pub struct Base {
    pub idols: Vec<Idol>,
    pub groups: Vec<Group>,
    pub skipped: usize,
}

pub fn parse_cache(cache_dir: &Path) -> Result<Base> {
    let mut files: Vec<PathBuf> = Vec::new();
    for sub in ["idols", "groups"] {
        for entry in std::fs::read_dir(cache_dir.join(sub))? {
            let path = entry?.path();
            if path.extension().is_some_and(|e| e == "html") {
                files.push(path);
            }
        }
    }
    files.sort();

    let parsed: Vec<Parsed> = files
        .par_iter()
        .map(|p| parse_file(p))
        .collect::<Result<_>>()?;

    let mut idols: HashMap<String, Idol> = HashMap::new();
    let mut groups: HashMap<String, Group> = HashMap::new();
    let mut genders: HashMap<String, Gender> = HashMap::new();
    let mut types: HashMap<String, GroupType> = HashMap::new();
    let mut skipped = 0;
    for item in parsed {
        match item {
            Parsed::Idol(idol) => {
                idols.entry(idol.id.clone()).or_insert(*idol);
            }
            Parsed::Group(group) => {
                groups.entry(group.id.clone()).or_insert(*group);
            }
            Parsed::List(kind, slugs) => {
                for slug in slugs {
                    match kind {
                        ListKind::FemaleIdols => {
                            genders.insert(format!("idol/{slug}"), Gender::Female);
                        }
                        ListKind::MaleIdols => {
                            genders.insert(format!("idol/{slug}"), Gender::Male);
                        }
                        ListKind::GirlGroups => {
                            types.insert(format!("group/{slug}"), GroupType::Girl);
                        }
                        ListKind::BoyGroups => {
                            types.insert(format!("group/{slug}"), GroupType::Boy);
                        }
                        ListKind::CoedGroups => {
                            types.insert(format!("group/{slug}"), GroupType::Coed);
                        }
                    }
                }
            }
            Parsed::Skipped => skipped += 1,
        }
    }

    for idol in idols.values_mut() {
        idol.gender = genders.get(&idol.id).copied();
        for membership in &mut idol.groups {
            membership.id = membership.id.take().filter(|id| groups.contains_key(id));
        }
    }
    let group_ids: HashSet<String> = groups.keys().cloned().collect();
    for group in groups.values_mut() {
        group.r#type = types.get(&group.id).copied();
        for member in &mut group.members {
            member.id = member.id.take().filter(|id| idols.contains_key(id));
        }
        for reference in group.parent.iter_mut().chain(group.subunits.iter_mut()) {
            reference.id = reference.id.take().filter(|id| group_ids.contains(id));
        }
    }

    let mut idols: Vec<Idol> = idols.into_values().collect();
    let mut groups: Vec<Group> = groups.into_values().collect();
    idols.sort_by(|a, b| a.id.cmp(&b.id));
    groups.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(Base {
        idols,
        groups,
        skipped,
    })
}
