export type Gender = "female" | "male";

export type GroupType = "girl" | "boy" | "coed";

export interface Names {
	korean?: string;
	japanese?: string;
	chinese?: string;
	full?: string;
	native?: string;
	aliases?: string[];
}

export interface Country {
	name: string;
	code?: string;
}

export interface Tenure {
	name: string;
	start?: string;
	end?: string;
}

export interface Color {
	name: string;
	hex?: string;
}

export interface Fandom {
	name?: string;
	colors?: Color[];
}

export type SocialPlatform =
	| "instagram"
	| "x"
	| "youtube"
	| "tiktok"
	| "spotify"
	| "deezer"
	| "facebook"
	| "weibo"
	| "fancafe"
	| "weverse"
	| "soundcloud"
	| "naver"
	| "vlive"
	| "website";

export type Socials = Partial<Record<SocialPlatform, string>>;

export interface Sources {
	kpopping?: string;
	wikidata?: string;
	fandom?: string;
	kprofiles?: string;
}

export interface Membership {
	id?: string;
	name: string;
	current: boolean;
	years?: string;
}

export interface Member {
	id?: string;
	name: string;
	current: boolean;
}

export interface GroupRef {
	id?: string;
	name: string;
}

export interface Idol {
	id: string;
	name: string;
	names: Names;
	gender?: Gender;
	active: boolean;
	birthDate?: string;
	deathDate?: string;
	debutDate?: string;
	activeYears?: string;
	heightCm?: number;
	weightKg?: number;
	bloodType?: string;
	mbti?: string;
	zodiac?: string;
	country?: Country;
	hometown?: string;
	companies?: Tenure[];
	groups?: Membership[];
	positions?: string[];
	languages?: string[];
	education?: string[];
	trainingPeriod?: string;
	representativeColors?: Color[];
	fandom?: Fandom;
	socials?: Socials;
	imageUrl?: string;
	description?: string;
	rank?: number;
	sources: Sources;
}

export interface Group {
	id: string;
	name: string;
	names: Names;
	type?: GroupType;
	active: boolean;
	debutDate?: string;
	disbandDate?: string;
	activeYears?: string;
	country?: Country;
	companies?: Tenure[];
	members?: Member[];
	parent?: GroupRef;
	subunits?: GroupRef[];
	fandom?: Fandom;
	socials?: Socials;
	imageUrl?: string;
	description?: string;
	wins?: number;
	rank?: number;
	sources: Sources;
}

export interface Dataset {
	schema: number;
	generatedAt: string;
	idols: Idol[];
	groups: Group[];
}

export type EntityType = "idol" | "group";

export type SearchResult =
	| { type: "idol"; item: Idol; score: number }
	| { type: "group"; item: Group; score: number };

export interface SearchOptions {
	type?: EntityType | "all";
	limit?: number;
	includeMembers?: boolean;
}
