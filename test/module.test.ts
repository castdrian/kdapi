import { describe, expect, test } from "bun:test";
import {
	type Group,
	getItemById,
	type Idol,
	isGroup,
	isIdol,
	kdapi,
	normalize,
	search,
} from "../src/index";

const api = kdapi();
const names = (query: string, limit = 5) =>
	search(query, { limit }).map((r) => r.item.name);

describe("dataset", () => {
	test("has unique ids", () => {
		const ids = [...api.idols, ...api.groups].map((e) => e.id);
		expect(new Set(ids).size).toBe(ids.length);
	});

	test("references resolve", () => {
		for (const group of api.groups) {
			for (const member of group.members ?? []) {
				if (member.id) expect(api.getIdol(member.id)).toBeDefined();
			}
		}
		for (const idol of api.idols) {
			for (const membership of idol.groups ?? []) {
				if (membership.id) expect(api.getGroup(membership.id)).toBeDefined();
			}
		}
	});

	test("keeps stable kpopping ids", () => {
		expect(api.getGroup("group/aespa")?.name).toBe("aespa");
		expect(api.getIdol("idol/Karina2")?.name).toBe("Karina");
	});

	test("lists each group once", () => {
		expect(api.groups.filter((g) => g.name === "aespa")).toHaveLength(1);
	});
});

describe("search", () => {
	test("ranks exact group matches first", () => {
		const [first] = search("stayc");
		expect(first?.type).toBe("group");
		expect(first?.item.name).toBe("STAYC");
	});

	test("includes members of an exactly matched group", () => {
		const results = search("stayc", { limit: 10 });
		expect(results.some((r) => r.type === "idol")).toBe(true);
	});

	test("matches idol plus group queries in either order", () => {
		for (const query of ["sumin stayc", "stayc sumin"]) {
			const [first] = search(query);
			expect(first?.type).toBe("idol");
			expect(first?.item.name).toBe("Sumin");
		}
		expect(names("wonyoung ive")[0]).toBe("Wonyoung");
		expect(names("bts jimin")[0]).toBe("Jimin");
	});

	test("handles korean and japanese names", () => {
		expect(names("스테이씨")[0]).toBe("STAYC");
		expect(names("ステイシー")[0]).toBe("STAYC");
		expect(names("트와이스")[0]).toBe("TWICE");
	});

	test("ignores spacing and punctuation", () => {
		expect(names("lesserafim")[0]).toBe("LE SSERAFIM");
		expect(names("le sserafim")[0]).toBe("LE SSERAFIM");
	});

	test("tolerates typos", () => {
		expect(names("blakpink")[0]).toBe("BLACKPINK");
	});

	test("prefers popular entries for ambiguous names", () => {
		const [first] = search("karina", { type: "idol" });
		expect(first?.item.id).toBe("idol/Karina2");
	});

	test("ranks stage names above aliases", () => {
		const results = search("yujin", { type: "idol", limit: 5 });
		expect(results[0]?.item.name).toBe("Yujin");
		expect(results.map((r) => r.item.id)).not.toContain("idol/Yunho");
	});

	test("links entries to their kpop wiki pages with photos", () => {
		const yujin = getItemById("idol/Yujin3") as Idol;
		expect(yujin.sources.fandom).toBe("https://kpop.fandom.com/wiki/An_Yujin");
		expect(yujin.imageUrl).toStartWith("https://static.wikia.nocookie.net/");
	});

	test("filters by type", () => {
		expect(
			search("sumin", { type: "idol" }).every((r) => r.type === "idol"),
		).toBe(true);
		expect(
			search("stayc", { type: "group" }).every((r) => r.type === "group"),
		).toBe(true);
	});

	test("respects the limit", () => {
		expect(search("k", { limit: 3 })).toHaveLength(3);
	});

	test("returns nothing for blank queries", () => {
		expect(search("")).toEqual([]);
		expect(search("  ")).toEqual([]);
		expect(search("!!")).toEqual([]);
	});
});

describe("lookups", () => {
	test("resolves ids and relations", () => {
		const group = getItemById("group/aespa") as Group;
		expect(isGroup(group)).toBe(true);
		const members = api.members(group);
		expect(members.map((m) => m.name)).toContain("Karina");
		const karina = members.find((m) => m.name === "Karina") as Idol;
		expect(isIdol(karina)).toBe(true);
		expect(api.groupsOf(karina).map((g) => g.id)).toContain("group/aespa");
	});

	test("returns undefined for unknown ids", () => {
		expect(getItemById("non-existent-id")).toBeUndefined();
	});

	test("normalizes text", () => {
		expect(normalize("LE SSERAFIM")).toBe("lesserafim");
		expect(normalize("Rosé")).toBe("rose");
	});
});
