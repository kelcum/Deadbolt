import { BadgePosition, BadgeRarity, type ProfileBadge } from "@api/Badges";
import * as DataStore from "@api/DataStore";
import { DeadboltDevs } from "@utils/constants";
import definePlugin from "@utils/types";

import { BADGE_CACHE_KEY, type CustomBadge } from "../shared/customBadges";

const API = "https://api.xan.gripe/v1/badges";
const RENDERED = "https://raw.githubusercontent.com/kelcum/Deadbolt/phoenix-badges";
const ICONS = "https://raw.githubusercontent.com/kelcum/Deadbolt/main/src/plugins/_api/badges";
const REFRESH_MS = 1000 * 60 * 30;

type RoleKey = "owner" | "contributor" | "plugin_creator";

interface TeamBadge {
    id: string;
    name: string;
    detail: string;
    icon: string;
    rarity: ProfileBadge["rarity"];
    users: string[];
    role?: RoleKey;
    tip?: string;
    obtainedAt?: string;
}

type PublishedBadge = CustomBadge & { request?: { pair?: string; }; };

interface Rendered {
    badges: Record<string, string>;
    roles: Partial<Record<RoleKey, string>>;
    team?: Record<string, string>;
}

interface Remote {
    custom: CustomBadge[];
    rendered: Rendered;
    roles: Partial<Record<RoleKey, { name: string; subtitle?: string; detail: string; }>>;
    prefs: Record<string, { hidden: string[]; }>;
}

const { K3, Zot, dxcoy, m0pu, maws, reqon } = DeadboltDevs;

const team: TeamBadge[] = [
    {
        id: "avora_creator_badge",
        name: "Avora Creator",
        detail: "Created Avora.",
        icon: "avoraCreatorLogo.png",
        rarity: BadgeRarity.MYTHIC,
        users: ["814591199071567873"],
    },
    {
        id: "null_creator_badge",
        name: "Null Creator",
        detail: "Created Null.",
        icon: "nullCreatorLogo.png",
        rarity: BadgeRarity.MYTHIC,
        users: ["1555246495840600183", "814591199071567873"],
    },
    {
        id: "deadbolt_creator_badge",
        name: "Deadbolt Creator",
        detail: "Created Deadbolt, a cold, no-frills fork of Equicord.",
        icon: "deadboltCreatorLogo.png",
        rarity: BadgeRarity.MYTHIC,
        users: [K3.id],
        role: "owner",
        tip: "Forged September 23, 2026",
        obtainedAt: "2026-09-23T12:00:00.000Z",
    },
    {
        id: "vesper_creator_badge",
        name: "NOCT Creator",
        detail: "Created NOCT.",
        icon: "noctCreatorLogo.png",
        rarity: BadgeRarity.MYTHIC,
        users: [K3.id],
        tip: "Woke up October 7, 2026",
        obtainedAt: "2026-10-07T12:00:00.000Z",
    },
    {
        id: "vitra_creator_badge",
        name: "KØRA Creator",
        detail: "Created KØRA.",
        icon: "roleIcons/vitraCreator.png",
        rarity: BadgeRarity.MYTHIC,
        users: [K3.id],
        tip: "Crafted October 7, 2026",
        obtainedAt: "2026-10-07T12:00:00.000Z",
    },
    {
        id: "ruinednz_badge",
        name: "ruinednz",
        detail: "One of a kind.",
        icon: "ruinednzBadge.png",
        rarity: BadgeRarity.MYTHIC,
        users: ["587048736719503381"],
    },
    {
        id: "deadbolt_contributor_badge",
        name: "Deadbolt Contributor",
        detail: "Helped build Deadbolt.",
        icon: "roleIcons/deadboltContributor.png",
        rarity: BadgeRarity.EPIC,
        users: [Zot.id, m0pu.id, dxcoy.id, maws.id],
        role: "contributor",
    },
    {
        id: "deadbolt_plugin_creator_badge",
        name: "Plugin Creator",
        detail: "Made a plugin that ships with Deadbolt.",
        icon: "roleIcons/pluginCreator.png",
        rarity: BadgeRarity.EPIC,
        users: [Zot.id, dxcoy.id, maws.id, reqon.id],
        role: "plugin_creator",
    },
];

let remote: Remote = { custom: [], rendered: { badges: {}, roles: {} }, roles: {}, prefs: {} };
let timer: number | undefined;

async function getJson<T>(url: string): Promise<T> {
    const res = await fetch(url);
    if (!res.ok) throw new Error(`${url}: ${res.status}`);
    return res.json<T>();
}

async function getCustomBadges() {
    const { badges } = await getJson<{ badges?: PublishedBadge[]; }>(`${API}/published`).catch(() => ({ badges: undefined }));
    const list = badges ?? await getJson<PublishedBadge[]>(`${ICONS}/requested/badges.json`);
    if (!Array.isArray(list)) throw new Error("the badge list is not a list");
    return list.map(({ id, users, name, shared, request }) => ({ id, users: users.map(String), name, shared: shared?.map(String), pair: request?.pair }));
}

async function refresh() {
    const load = async <T>(what: string, request: Promise<T | undefined>, saved: T) => {
        try {
            return await request ?? saved;
        } catch (err) {
            equicord.log.warn(`Couldn't load the ${what}, keeping the saved ones: ${(err as Error).message}`);
            return saved;
        }
    };
    const [custom, rendered, roles, prefs] = await Promise.all([
        load("custom badges", getCustomBadges(), remote.custom),
        load("badge images", getJson<Partial<Rendered>>(`${RENDERED}/badges.json`).then(({ badges, roles, team }) => badges && roles && { badges, roles, team }), remote.rendered),
        load("role badges", getJson<Partial<Remote>>(`${API}/roles`).then(({ roles }) => roles), remote.roles),
        load("hidden badges", getJson<Partial<Remote>>(`${API}/prefs`).then(({ prefs }) => prefs), remote.prefs),
    ]);
    remote = { custom, rendered, roles, prefs };
    await DataStore.set(BADGE_CACHE_KEY, remote);
}

function teamBadge({ id, name, detail, icon, rarity, role, tip, obtainedAt }: TeamBadge): ProfileBadge {
    const edit = role && remote.roles[role];
    const image = role ? remote.rendered.roles[role] : remote.rendered.team?.[id];
    const subtitle = edit?.subtitle?.includes("{plugins}") ? undefined : edit?.subtitle;
    const line = subtitle ?? tip ?? (role === "plugin_creator" ? detail : undefined);
    const iconSrc = image ? `${RENDERED}/${image}` : `${ICONS}/${icon}`;
    return {
        id,
        name: edit?.name || name,
        description: edit?.name || name,
        detail: edit?.detail || detail,
        key: line ? `${edit?.name || name}\n${line}` : edit?.name || name,
        obtainedAt,
        infoLabel: "Deadbolt",
        rarity,
        iconSrc,
        largeIconSrc: iconSrc,
        contextMenu: "copy",
    };
}

function customBadge({ id, name }: CustomBadge): ProfileBadge {
    const iconSrc = `${RENDERED}/${remote.rendered.badges[id]}`;
    return {
        id: `requested_${id}`,
        key: name,
        name,
        description: name,
        detail: "A custom badge made with the Deadbolt badge designer.",
        infoLabel: "Deadbolt",
        rarity: BadgeRarity.RARE,
        iconSrc,
        largeIconSrc: iconSrc,
        contextMenu: "copy",
    };
}

function badgesOf(userId: string) {
    const hidden = remote.prefs[userId]?.hidden ?? [];
    return [
        ...team.filter(badge => badge.users.includes(userId)).map(teamBadge),
        ...remote.custom.filter(badge => badge.users.includes(userId) && remote.rendered.badges[badge.id]).map(customBadge),
    ].filter(badge => !hidden.includes(badge.id));
}

definePlugin({
    name: "DeadboltBadges",
    description: "Shows Deadbolt's team badges and the custom badges people made with the badge designer.",
    authors: [K3],
    required: true,
    userProfileBadges: [
        {
            id: "deadbolt_badges",
            position: BadgePosition.START,
            getBadges: ({ userId }) => badgesOf(userId),
        },
    ],
    async start() {
        const cached = await DataStore.get<Remote>(BADGE_CACHE_KEY);
        if (cached) remote = cached;
        timer = setInterval(refresh, REFRESH_MS);
        await refresh();
    },
    stop() {
        clearInterval(timer);
    },
});
