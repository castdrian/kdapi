# @castdrian/kdapi

K-pop idol and group dataset with fast multilingual search.

## Install

```bash
bun add @castdrian/kdapi
```

## Usage

```ts
import { getItemById, isIdol, kdapi, search } from "@castdrian/kdapi";

search("wonyoung ive");
search("트와이스", { type: "group", limit: 5 });
search("blakpink");
search("starship");
search("jyp 2021");
search("agency:hybe debut:2023");

const aespa = kdapi().getGroup("group/aespa");
const members = aespa ? kdapi().members(aespa) : [];

const item = getItemById("idol/Karina2");
if (item && isIdol(item)) console.log(item.birthDate);
```

`search` matches stage, Korean, Japanese, Chinese, full and native names plus aliases, ignores spacing and punctuation, tolerates typos, and understands "idol + group" queries in either order. Results are ranked by match quality, then popularity. A query that names an agency ("starship") lists its current acts unless something is called exactly that, a four-digit year narrows to acts that debuted that year, and `agency:` and `debut:` set either filter explicitly.

Ids are stable between releases: `idol/<slug>` and `group/<slug>` for kpopping-backed entries, `idol/wiki-<page>` and `group/wiki-<page>` for entries that only exist on the Kpop Wiki, `idol/<Q-id>` and `group/<Q-id>` for entries that only exist on Wikidata.

To load a newer dataset without upgrading the package, pass it to `new KDApi(dataset)`. Each GitHub release attaches `dataset.json` and `metadata.json`.

## Data

The dataset is built by the Rust tool in `builder/`:

- `data/base.json` is a frozen snapshot of kpopping.com profiles (September 2025), parsed from the HTML in `cache/`.
- Every build pulls K-pop groups and members from [Wikidata](https://www.wikidata.org) (CC0), matches them to the base by social handles, names and dates, fills gaps, adds new groups and idols, and records new or ended memberships and disbandments.
- Every build then reads every idol and group page (every page with a person or musical artist infobox) of the [Kpop Wiki](https://kpop.fandom.com) through its MediaWiki API, matches them the same way, and takes current photos, members, agencies, status and descriptions from them. Commons photos are the fallback.
- Every build then reads the member and soloist profiles on [kprofiles](https://kprofiles.com) through its WordPress API and fills in positions, MBTI, zodiac, blood type, height, weight, birth names, agencies and social handles. Only the labelled profile fields are used, and every matched entry links back to its post in `sources.kprofiles`.
- Bios come from the Kpop Wiki intro where there is one, with born and debut facts added to short intros. Every other entry gets a bio written from its own facts (role, groups, agency, birth date, debut).
- Idols and groups still without a photo get their [Deezer](https://www.deezer.com) artist photo: directly when Wikidata knows the Deezer artist, otherwise by searching Deezer for groups and soloists whose name is unique in the dataset, accepted only when exactly one Deezer artist has that name and their releases come out on the act's agency, a Korean label or under K-pop. No account or key is needed.
- The build drops member entries that repeat a linked member, validates the result (unique ids, resolvable references, no shrinkage) and fails instead of publishing bad data.
- Every build writes `quality.json`: likely duplicate idols and groups, memberships listed on one side only, and birth dates the sources disagree on.

```bash
bun run dataset
cargo run --release -- build --snapshot wikidata.json --fandom fandom.json --kprofiles kprofiles.json
cargo run --release -- base
```

The second form caches the Wikidata, Kpop Wiki and kprofiles snapshots for offline iteration. `base` reparses `cache/` into `data/base.json`.

CI rebuilds the dataset daily, commits it when it changed, publishes the package to GitHub Packages and creates a release with the dataset and quality report attached.

## Attribution

Profile text, photos and membership data from the [Kpop Wiki](https://kpop.fandom.com) are licensed under [CC BY-SA 3.0](https://creativecommons.org/licenses/by-sa/3.0/); every entry links back to its page in `sources.fandom`. Profile facts from [kprofiles](https://kprofiles.com) are credited with a link to each source post. Wikidata content is CC0.
