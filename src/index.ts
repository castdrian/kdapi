import { readFileSync } from "node:fs";
import { companyKey, normalize, parseFilters, SearchIndex } from "./search";
import type {
	Dataset,
	Group,
	Idol,
	SearchOptions,
	SearchResult,
} from "./types";

export const DATASET_URL = new URL("../data/dataset.json", import.meta.url);

export function loadDataset(source: string | URL = DATASET_URL): Dataset {
	return JSON.parse(readFileSync(source, "utf8")) as Dataset;
}

export class KDApi {
	readonly dataset: Dataset;
	private readonly idolsById: Map<string, Idol>;
	private readonly groupsById: Map<string, Group>;
	private readonly index: SearchIndex;

	constructor(dataset: Dataset = loadDataset()) {
		this.dataset = dataset;
		this.idolsById = new Map(dataset.idols.map((idol) => [idol.id, idol]));
		this.groupsById = new Map(dataset.groups.map((group) => [group.id, group]));
		this.index = new SearchIndex(dataset.idols, dataset.groups);
	}

	get idols(): readonly Idol[] {
		return this.dataset.idols;
	}

	get groups(): readonly Group[] {
		return this.dataset.groups;
	}

	get(id: string): Idol | Group | undefined {
		return this.idolsById.get(id) ?? this.groupsById.get(id);
	}

	getIdol(id: string): Idol | undefined {
		return this.idolsById.get(id);
	}

	getGroup(id: string): Group | undefined {
		return this.groupsById.get(id);
	}

	members(group: Group, options: { includeFormer?: boolean } = {}): Idol[] {
		return (group.members ?? [])
			.filter((member) => options.includeFormer || member.current)
			.map((member) => (member.id ? this.idolsById.get(member.id) : undefined))
			.filter((idol): idol is Idol => idol !== undefined);
	}

	groupsOf(idol: Idol): Group[] {
		return (idol.groups ?? [])
			.map((membership) =>
				membership.id ? this.groupsById.get(membership.id) : undefined,
			)
			.filter((group): group is Group => group !== undefined);
	}

	search(query: string, options: SearchOptions = {}): SearchResult[] {
		const { type = "all", limit = 10, includeMembers = true } = options;
		return this.index.search(query, type, limit, includeMembers);
	}
}

let shared: KDApi | undefined;

export function kdapi(): KDApi {
	shared ??= new KDApi();
	return shared;
}

export function search(
	query: string,
	options: SearchOptions = {},
): SearchResult[] {
	return kdapi().search(query, options);
}

export function getItemById(id: string): Idol | Group | undefined {
	return kdapi().get(id);
}

export function isIdol(item: Idol | Group): item is Idol {
	return item.id.startsWith("idol/");
}

export function isGroup(item: Idol | Group): item is Group {
	return item.id.startsWith("group/");
}

export type { QueryFilters } from "./search";
export type * from "./types";
export { companyKey, normalize, parseFilters };
