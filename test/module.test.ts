import { describe, expect, test } from "bun:test";
import {
	type Group,
	getItemById,
	type Idol,
	isGroup,
	isIdol,
	kdapi,
	normalize,
	parseFilters,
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

describe("filters", () => {
	test("reads agency and debut year from the query", () => {
		expect(parseFilters("agency:Starship 2021 ive")).toEqual({
			text: "ive",
			agency: "starship",
			year: "2021",
		});
		expect(parseFilters("debut:2015 twice")).toEqual({
			text: "twice",
			year: "2015",
		});
	});

	test("lists acts of an agency when the query names one", () => {
		const results = search("starship", { limit: 10 });
		expect(results.map((r) => r.item.name)).toContain("IVE");
		expect(
			results.every((r) =>
				(r.item.companies ?? []).some((c) =>
					normalize(c.name).startsWith("starship"),
				),
			),
		).toBe(true);
	});

	test("narrows by debut year", () => {
		const results = search("2021", { type: "group", limit: 25 });
		expect(results.map((r) => r.item.name)).toContain("IVE");
		expect(results.every((r) => r.item.debutDate?.startsWith("2021"))).toBe(
			true,
		);
		expect(names("jyp 2021", 1)).toEqual(["Xdinary Heroes"]);
	});

	test("keeps exact names ahead of agencies", () => {
		const [first] = search("ive");
		expect(first?.item.name).toBe("IVE");
		expect(first?.score).toBe(0);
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
