import type { EntityType, Group, Idol, SearchResult } from "./types";

const NO_MATCH = Number.POSITIVE_INFINITY;
const MEMBER_PENALTY = 4;
const FUZZY_WHEN_FEWER_THAN = 5;
const TOKEN_PENALTY = 0.5;
const ALIAS_PENALTY = 0.5;
const CONTEXT_PENALTY: Record<EntityType, number> = { idol: 1, group: 2 };
const BROWSE_SCORE = 1;
const YEAR = /^(19[89]\d|20[0-4]\d)$/;
const COMPANY_SUFFIX =
	/(entertainment|ent|music|inc|co|corp|corporation|company|label|labels)$/;

export function companyKey(name: string): string {
	const normalized = normalize(name);
	const stripped = normalized.replace(COMPANY_SUFFIX, "");
	return stripped.length >= 2 ? stripped : normalized;
}

export interface QueryFilters {
	text: string;
	agency?: string;
	year?: string;
}

export function parseFilters(query: string): QueryFilters {
	const filters: QueryFilters = { text: "" };
	const words: string[] = [];
	for (const word of query.trim().split(/\s+/)) {
		const [key, ...rest] = word.split(":");
		const value = rest.join(":");
		if (value && /^(agency|company|label)$/i.test(key ?? "")) {
			filters.agency = companyKey(value);
		} else if (value && /^(debut|year)$/i.test(key ?? "") && YEAR.test(value)) {
			filters.year = value;
		} else if (YEAR.test(word)) {
			filters.year = word;
		} else if (word) {
			words.push(word);
		}
	}
	filters.text = words.join(" ");
	return filters;
}

function currentCompanyKeys(item: Idol | Group): string[] {
	const companies = item.companies ?? [];
	const current = companies.filter((c) => !c.end);
	return unique((current.length ? current : companies).map((c) => c.name)).map(
		companyKey,
	);
}

export function normalize(text: string): string {
	return text
		.normalize("NFKD")
		.replace(/\p{M}/gu, "")
		.toLowerCase()
		.replace(/[^\p{L}\p{N}]/gu, "");
}

function editDistance(a: string, b: string, max: number): number {
	if (Math.abs(a.length - b.length) > max) return max + 1;
	let previous = Array.from({ length: b.length + 1 }, (_, i) => i);
	for (let i = 1; i <= a.length; i++) {
		const current = [i];
		let rowMin = i;
		for (let j = 1; j <= b.length; j++) {
			const cost = a[i - 1] === b[j - 1] ? 0 : 1;
			const value = Math.min(
				(previous[j] ?? 0) + 1,
				(current[j - 1] ?? 0) + 1,
				(previous[j - 1] ?? 0) + cost,
			);
			current.push(value);
			rowMin = Math.min(rowMin, value);
		}
		if (rowMin > max) return max + 1;
		previous = current;
	}
	return previous[b.length] ?? max + 1;
}

function allowedTypos(needle: string): number {
	if (needle.length >= 8) return 2;
	if (needle.length >= 4) return 1;
	return 0;
}

export function matchScore(key: string, needle: string, fuzzy = true): number {
	if (!needle || !key) return NO_MATCH;
	if (key === needle) return 0;
	const lengthGap = (key.length - needle.length) / Math.max(key.length, 1);
	if (key.startsWith(needle)) return 1 + lengthGap;
	if (key.includes(needle)) return 2 + lengthGap;
	if (!fuzzy) return NO_MATCH;
	const typos = allowedTypos(needle);
	if (typos === 0) return NO_MATCH;
	if (key[0] !== needle[0] && key[1] !== needle[1]) return NO_MATCH;
	const distance = editDistance(key, needle, typos);
	if (distance <= typos) return 3 + distance;
	if (key.length > needle.length) {
		const prefixDistance = editDistance(
			key.slice(0, needle.length),
			needle,
			typos,
		);
		if (prefixDistance <= typos) return 3.5 + prefixDistance;
	}
	return NO_MATCH;
}

function bestScore(
	keys: readonly string[],
	needle: string,
	fuzzy: boolean,
): number {
	let best = NO_MATCH;
	for (const key of keys) {
		const score = matchScore(key, needle, fuzzy);
		if (score < best) best = score;
		if (best === 0) break;
	}
	return best;
}

function entryScore(entry: IndexEntry, needle: string, fuzzy: boolean): number {
	const named = bestScore(entry.keys, needle, fuzzy);
	if (named === 0) return 0;
	return Math.min(
		named,
		bestScore(entry.aliases, needle, fuzzy) + ALIAS_PENALTY,
	);
}

interface IndexEntry {
	type: EntityType;
	item: Idol | Group;
	keys: string[];
	aliases: string[];
	context: string[];
	companies: string[];
	debutYear?: string;
	popularity: number;
	order: number;
}

function unique(values: Iterable<string | undefined>): string[] {
	const out = new Set<string>();
	for (const value of values) {
		if (!value) continue;
		const normalized = normalize(value);
		if (normalized) out.add(normalized);
	}
	return [...out];
}

function idolEntry(idol: Idol): IndexEntry {
	return {
		type: "idol",
		item: idol,
		keys: unique([
			idol.name,
			idol.names.korean,
			idol.names.japanese,
			idol.names.chinese,
			idol.names.full,
			idol.names.native,
		]),
		aliases: unique(idol.names.aliases ?? []),
		context: unique((idol.groups ?? []).map((g) => g.name)),
		companies: currentCompanyKeys(idol),
		debutYear: idol.debutDate?.slice(0, 4),
		popularity: idol.rank ?? Number.MAX_SAFE_INTEGER,
		order: 0,
	};
}

function groupEntry(group: Group): IndexEntry {
	return {
		type: "group",
		item: group,
		keys: unique([
			group.name,
			group.names.korean,
			group.names.japanese,
			group.names.chinese,
		]),
		aliases: unique(group.names.aliases ?? []),
		context: unique((group.members ?? []).map((m) => m.name)),
		companies: currentCompanyKeys(group),
		debutYear: group.debutDate?.slice(0, 4),
		popularity: group.rank ?? Number.MAX_SAFE_INTEGER,
		order: 0,
	};
}

function tokenScore(
	entry: IndexEntry,
	tokens: string[],
	fuzzy: boolean,
): number {
	let total = 0;
	let matchedPrimary = false;
	for (const token of tokens) {
		const primary = entryScore(entry, token, fuzzy);
		const context =
			bestScore(entry.context, token, fuzzy) + CONTEXT_PENALTY[entry.type];
		if (primary <= context) matchedPrimary = true;
		const best = Math.min(primary, context);
		if (best === NO_MATCH) return NO_MATCH;
		total += best;
	}
	if (!matchedPrimary) return NO_MATCH;
	return total / tokens.length + TOKEN_PENALTY;
}

export class SearchIndex {
	private readonly entries: IndexEntry[];
	private readonly memberIds = new Map<string, string[]>();
	private readonly entryById = new Map<string, IndexEntry>();
	private readonly companyKeys = new Set<string>();

	constructor(idols: readonly Idol[], groups: readonly Group[]) {
		this.entries = [...groups.map(groupEntry), ...idols.map(idolEntry)];
		[...this.entries]
			.sort(
				(a, b) =>
					a.popularity - b.popularity ||
					Number(b.item.active) - Number(a.item.active) ||
					a.item.name.localeCompare(b.item.name),
			)
			.forEach((entry, position) => {
				entry.order = position;
			});
		for (const entry of this.entries) {
			this.entryById.set(entry.item.id, entry);
			for (const key of entry.companies) this.companyKeys.add(key);
		}
		for (const group of groups) {
			const ids = (group.members ?? [])
				.filter((m) => m.current && m.id)
				.map((m) => m.id as string);
			this.memberIds.set(group.id, ids);
		}
	}

	private score(
		whole: string,
		tokens: string[],
		type: EntityType | "all",
		fuzzy: boolean,
	): Map<IndexEntry, number> {
		const scores = new Map<IndexEntry, number>();
		for (const entry of this.entries) {
			if (type !== "all" && entry.type !== type) continue;
			let score = entryScore(entry, whole, fuzzy);
			if (tokens.length > 1) {
				score = Math.min(score, tokenScore(entry, tokens, fuzzy));
			}
			if (score !== NO_MATCH) scores.set(entry, score);
		}
		return scores;
	}

	search(
		query: string,
		type: EntityType | "all",
		limit: number,
		includeMembers: boolean,
	): SearchResult[] {
		const filters = this.withImpliedAgency(parseFilters(query));
		if (filters.agency === undefined && filters.year === undefined) {
			return this.byName(query, type, limit, includeMembers);
		}
		const matches = (entry: IndexEntry) =>
			(filters.agency === undefined ||
				entry.companies.includes(filters.agency)) &&
			(filters.year === undefined || entry.debutYear === filters.year);
		const filtered = filters.text
			? this.byName(filters.text, type, Number.MAX_SAFE_INTEGER, false)
					.filter((result) => {
						const entry = this.entryById.get(result.item.id);
						return entry !== undefined && matches(entry);
					})
					.slice(0, limit)
			: this.browse(type, limit, matches);
		return filtered.length
			? filtered
			: this.byName(query, type, limit, includeMembers);
	}

	private withImpliedAgency(filters: QueryFilters): QueryFilters {
		if (filters.agency !== undefined || !filters.text) return filters;
		const key = companyKey(filters.text);
		if (!this.companyKeys.has(key)) return filters;
		const whole = normalize(filters.text);
		const namedExactly = this.entries.some(
			(entry) => entryScore(entry, whole, false) === 0,
		);
		return namedExactly ? filters : { ...filters, agency: key, text: "" };
	}

	private browse(
		type: EntityType | "all",
		limit: number,
		matches: (entry: IndexEntry) => boolean,
	): SearchResult[] {
		return this.entries
			.filter(
				(entry) => (type === "all" || entry.type === type) && matches(entry),
			)
			.sort(
				(a, b) =>
					Number(a.type === "idol") - Number(b.type === "idol") ||
					a.order - b.order,
			)
			.slice(0, limit)
			.map((entry) => toResult(entry, BROWSE_SCORE));
	}

	private byName(
		query: string,
		type: EntityType | "all",
		limit: number,
		includeMembers: boolean,
	): SearchResult[] {
		const whole = normalize(query);
		if (!whole) return [];
		const tokens = query
			.split(/\s+/)
			.map(normalize)
			.filter((t) => t.length > 0);

		let scores = this.score(whole, tokens, type, false);
		if (scores.size < Math.min(limit, FUZZY_WHEN_FEWER_THAN)) {
			scores = this.score(whole, tokens, type, true);
		}

		if (includeMembers && type !== "group") {
			for (const [entry, score] of [...scores]) {
				if (entry.type !== "group" || score > 0) continue;
				for (const id of this.memberIds.get(entry.item.id) ?? []) {
					const member = this.entryById.get(id);
					if (!member) continue;
					const memberScore = score + MEMBER_PENALTY;
					if ((scores.get(member) ?? NO_MATCH) > memberScore) {
						scores.set(member, memberScore);
					}
				}
			}
		}

		return [...scores]
			.sort(([a, scoreA], [b, scoreB]) => scoreA - scoreB || a.order - b.order)
			.slice(0, limit)
			.map(([entry, score]) => toResult(entry, score));
	}
}

function toResult(entry: IndexEntry, score: number): SearchResult {
	return entry.type === "idol"
		? { type: "idol", item: entry.item as Idol, score }
		: { type: "group", item: entry.item as Group, score };
}
