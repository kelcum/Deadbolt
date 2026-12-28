import { arrangeBadges, BadgePosition, BadgeRarity, getEveryBadge, type ProfileBadge } from "@api/Badges";
import * as DataStore from "@api/DataStore";
import { refreshMessageDecorations } from "@api/MessageDecorations";
import { definePluginSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

import { closeBadge, openBadge } from "../shared/badgeDetails";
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
    colors: string[];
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
    roles: Partial<Record<RoleKey, { name: string; subtitle?: string; detail: string; colors?: [string, string]; }>>;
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
        colors: ["#f4efe6", "#c9b896", "#fffaf0", "#dccdb0"],
    },
    {
        id: "null_creator_badge",
        name: "Null Creator",
        detail: "Created Null.",
        icon: "nullCreatorLogo.png",
        rarity: BadgeRarity.MYTHIC,
        users: ["1555246495840600183", "814591199071567873"],
        colors: ["#e9eef4", "#9aa3ae", "#ffffff", "#c3ccd6"],
    },
    {
        id: "deadbolt_creator_badge",
        name: "Deadbolt Creator",
        detail: "Created Deadbolt, a cold, no-frills fork of Equicord.",
        icon: "deadboltCreatorLogo.png",
        rarity: BadgeRarity.MYTHIC,
        users: [K3.id],
        colors: ["#e9eef4", "#a7b1bd", "#ffffff", "#c3ccd6"],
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
        colors: ["#d8e5d9", "#a3d9b4", "#78ffaa", "#a3d9b4", "#d8e5d9"],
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
        colors: ["#f6efe4", "#f3c79d", "#c9a6e8", "#f3c79d", "#f6efe4"],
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
        colors: ["#ffffff", "#6b6b6b", "#ffffff", "#a8a8a8"],
    },
    {
        id: "deadbolt_contributor_badge",
        name: "Deadbolt Contributor",
        detail: "Helped build Deadbolt.",
        icon: "roleIcons/deadboltContributor.png",
        rarity: BadgeRarity.EPIC,
        users: [Zot.id, m0pu.id, dxcoy.id, maws.id],
        colors: ["#e9eef4", "#a7b1bd", "#ffffff", "#c9d0d8"],
        role: "contributor",
    },
    {
        id: "deadbolt_plugin_creator_badge",
        name: "Plugin Creator",
        detail: "Made a plugin that ships with Deadbolt.",
        icon: "roleIcons/pluginCreator.png",
        rarity: BadgeRarity.EPIC,
        users: [Zot.id, m0pu.id, dxcoy.id, maws.id, reqon.id],
        colors: ["#dfe4ea", "#8f98a4", "#f2f5f8", "#aab3be"],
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
    return list.map(({ id, users, name, shared, colors, request }) => ({ id, colors, users: users.map(String), name, shared: shared?.map(String), pair: request?.pair }));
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

function teamBadge({ id, name, detail, icon, colors, rarity, role, tip, obtainedAt }: TeamBadge): ProfileBadge {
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
        colors: edit?.colors ? [...edit.colors, "#ffffff", edit.colors[0]] : colors,
        infoLabel: "Deadbolt",
        rarity,
        iconSrc,
        largeIconSrc: iconSrc,
        contextMenu: "copy",
    };
}

function customBadge({ id, name, colors }: CustomBadge): ProfileBadge {
    const iconSrc = `${RENDERED}/${remote.rendered.badges[id]}`;
    return {
        id: `requested_${id}`,
        key: name,
        name,
        description: name,
        detail: "A custom badge made with the Deadbolt badge designer.",
        infoLabel: "Deadbolt",
        rarity: BadgeRarity.RARE,
        colors: colors?.length === 1 ? [colors[0], "#ffffff", colors[0]] : colors?.length ? [...colors, colors[0]] : undefined,
        iconSrc,
        largeIconSrc: iconSrc,
        contextMenu: "copy",
    };
}

const hiddenOf = (userId: string) => remote.prefs[userId]?.hidden ?? [];

const deadboltBadgesOf = (userId: string) => [
    ...team.filter(badge => badge.users.includes(userId)).map(teamBadge),
    ...remote.custom.filter(badge => badge.users.includes(userId) && remote.rendered.badges[badge.id]).map(customBadge),
];

let saving: string | undefined;

const settings = definePluginSettings({
    arrange: {
        type: OptionType.COMPONENT,
        render(): Equicord.UiNode {
            const badges = myBadges();
            const hiddenHere = settings.store.hidden ?? [];
            if (!badges.length) return { type: "text", text: "You don't have any badges yet.", color: "muted" };
            return {
                type: "stack",
                gap: 8,
                children: [
                    { type: "text", size: 14, color: "muted", text: "Hiding a Deadbolt badge hides it from everyone on Deadbolt. The order, and hiding any other badge, only change what you see." },
                    ...badges.map((badge, index): Equicord.UiNode => {
                        const everyone = badge.infoLabel === "Deadbolt";
                        const off = everyone ? hiddenOf(myId()!).includes(badge.id) : hiddenHere.includes(badge.id);
                        return {
                            type: "row",
                            gap: 8,
                            children: [
                                { type: "image", src: badge.iconSrc!, size: 28, radius: 0 },
                                {
                                    type: "stack",
                                    gap: 4,
                                    flexGrow: 1,
                                    children: [
                                        { type: "text", text: badge.name ?? badge.description ?? "Badge", weight: 500, color: off ? "muted" : undefined },
                                        { type: "text", size: 12, color: "muted", text: off ? "Hidden" : everyone ? "Showing to everyone on Deadbolt" : "Showing" },
                                        { type: "row", gap: 8, children: [
                                            { type: "button", id: `up-${badge.id}`, label: "Move up", icon: "icons/ChevronSmallUp.svg", size: "small", variant: "secondary", disabled: !index, action: `up|${badge.id}` },
                                            { type: "button", id: `down-${badge.id}`, label: "Move down", icon: "icons/ChevronSmallDown.svg", size: "small", variant: "secondary", disabled: index === badges.length - 1, action: `down|${badge.id}` },
                                            { type: "button", id: `toggle-${badge.id}`, label: off ? "Show" : "Hide", size: "small", variant: "secondary", disabled: saving === badge.id, action: `toggle|${badge.id}` },
                                        ] },
                                    ],
                                },
                            ],
                        };
                    }),
                    { type: "button", id: "reset-order", label: "Reset order", size: "small", variant: "secondary", disabled: !settings.store.order?.length, action: "reset|" },
                ],
            };
        },
        onAction(action) {
            const [verb, id] = action.split("|");
            const badges = myBadges();
            if (verb === "reset") {
                settings.store.order = [];
            } else if (verb === "toggle") {
                if (badges.find(badge => badge.id === id)?.infoLabel === "Deadbolt") return void toggleForEveryone(id);
                const hidden = settings.store.hidden ?? [];
                settings.store.hidden = hidden.includes(id) ? hidden.filter(other => other !== id) : [...hidden, id];
            } else {
                const order = badges.map(badge => badge.id);
                const from = order.indexOf(id);
                const to = from + (verb === "up" ? -1 : 1);
                if (from < 0 || !order[to]) return;
                [order[from], order[to]] = [order[to], order[from]];
                settings.store.order = order;
            }
            arrange();
        },
    },
}).withPrivateSettings<{ order?: string[]; hidden?: string[]; revision?: number; }>();

const myId = () => UserStore.getCurrentUser()?.id;

function myBadges() {
    const me = myId();
    if (!me) return [];
    const shown = getEveryBadge(me).filter(badge => badge.iconSrc);
    const order = settings.store.order ?? [];
    const place = ({ id }: ProfileBadge) => order.includes(id) ? order.indexOf(id) : order.length;
    return [...deadboltBadgesOf(me), ...shown.filter(badge => badge.infoLabel !== "Deadbolt")].sort((a, b) => place(a) - place(b));
}

function arrange() {
    const me = myId();
    if (!me) return;
    arrangeBadges(me, settings.store.order ?? [], settings.store.hidden ?? []);
    refreshMessageDecorations(me);
}

async function toggleForEveryone(id: string) {
    const me = myId();
    if (!me || saving) return;
    saving = id;
    const hidden = hiddenOf(me);
    const showing = !hidden.includes(id);
    try {
        const res = await fetch(`${API}/prefs`, {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({ userId: me, hidden: showing ? [...hidden, id] : hidden.filter(other => other !== id) }),
        });
        const data = await res.json<Partial<Remote> & { error?: string; }>();
        if (!res.ok || !data.prefs) throw new Error(data.error ?? `HTTP ${res.status}`);
        remote = { ...remote, prefs: data.prefs };
        await DataStore.set(BADGE_CACHE_KEY, remote);
        showToast?.(showing ? "Hidden. Nobody on Deadbolt sees that badge on you now." : "That badge is showing again.");
    } catch (err) {
        showToast?.(`Couldn't save that: ${(err as Error).message}`, "critical");
    } finally {
        saving = undefined;
        settings.store.revision = (settings.store.revision ?? 0) + 1;
        arrange();
    }
}

definePlugin({
    name: "DeadboltBadges",
    description: "Shows Deadbolt's team badges and the custom badges people made with the badge designer.",
    authors: [K3],
    required: true,
    settings,
    gateway: {
        READY: arrange,
    },
    userProfileBadges: [
        {
            id: "deadbolt_badges",
            position: BadgePosition.START,
            getBadges: ({ userId }) => deadboltBadgesOf(userId)
                .filter(badge => !hiddenOf(userId).includes(badge.id))
                .map(badge => ({ ...badge, onClick: () => openBadge(userId, badge) })),
        },
    ],
    async start() {
        const cached = await DataStore.get<Remote>(BADGE_CACHE_KEY);
        if (cached) remote = cached;
        arrange();
        timer = setInterval(refresh, REFRESH_MS);
        await refresh();
    },
    stop() {
        clearInterval(timer);
        closeBadge();
    },
});
