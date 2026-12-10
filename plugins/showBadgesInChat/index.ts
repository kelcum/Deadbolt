import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, badges, ui, stores, messages, native } = equicord;

type BadgeGroupKey =
    | "EquicordDonor"
    | "EquicordContributor"
    | "VencordDonor"
    | "VencordContributor"
    | "DiscordProfile"
    | "DiscordNitro";

interface BadgeGroupMeta {
    key: BadgeGroupKey;
    label: string;
    showKey:
        | "showEquicordDonor"
        | "showEquicordContributor"
        | "showVencordDonor"
        | "showVencordContributor"
        | "showDiscordProfile"
        | "showDiscordNitro";
    posKey:
        | "EquicordDonorPosition"
        | "EquicordContributorPosition"
        | "VencordDonorPosition"
        | "VencordContributorPosition"
        | "DiscordProfilePosition"
        | "DiscordNitroPosition";
}

const BADGE_GROUPS: readonly BadgeGroupMeta[] = [
    { key: "EquicordDonor", label: "Equicord Donor badges", showKey: "showEquicordDonor", posKey: "EquicordDonorPosition" },
    { key: "EquicordContributor", label: "Equicord Contributor badge", showKey: "showEquicordContributor", posKey: "EquicordContributorPosition" },
    { key: "VencordDonor", label: "Vencord Donor badges", showKey: "showVencordDonor", posKey: "VencordDonorPosition" },
    { key: "VencordContributor", label: "Vencord Contributor badge", showKey: "showVencordContributor", posKey: "VencordContributorPosition" },
    { key: "DiscordProfile", label: "Discord Profile badges", showKey: "showDiscordProfile", posKey: "DiscordProfilePosition" },
    { key: "DiscordNitro", label: "Discord Nitro badge", showKey: "showDiscordNitro", posKey: "DiscordNitroPosition" },
];

function getSortedBadgeGroups(): BadgeGroupMeta[] {
    return [...BADGE_GROUPS].sort((a, b) => Number(settings.store[a.posKey] ?? 0) - Number(settings.store[b.posKey] ?? 0));
}

function moveBadgeGroup(key: BadgeGroupKey, delta: -1 | 1): void {
    const ordered = getSortedBadgeGroups();
    const idx = ordered.findIndex(g => g.key === key);
    const target = idx + delta;
    if (idx < 0 || target < 0 || target >= ordered.length) return;
    const [moved] = ordered.splice(idx, 1);
    ordered.splice(target, 0, moved);
    ordered.forEach((group, position) => {
        settings.store[group.posKey] = position;
    });
}

const settings = definePluginSettings({
    showEquicordDonor: {
        type: OptionType.BOOLEAN,
        description: "Enable to show Equicord Donor badges in chat.",
        hidden: true,
        default: true,
    },
    EquicordDonorPosition: {
        type: OptionType.NUMBER,
        description: "The position of the Equicord Donor badges.",
        hidden: true,
        default: 0,
    },
    showEquicordContributor: {
        type: OptionType.BOOLEAN,
        description: "Enable to show Equicord Contributor badges in chat.",
        hidden: true,
        default: true,
    },
    EquicordContributorPosition: {
        type: OptionType.NUMBER,
        description: "The position of the Equicord Contributor badge.",
        hidden: true,
        default: 1,
    },
    showVencordDonor: {
        type: OptionType.BOOLEAN,
        description: "Enable to show Vencord donor badges in chat.",
        hidden: true,
        default: true,
    },
    VencordDonorPosition: {
        type: OptionType.NUMBER,
        description: "The position of the Vencord Donor badges.",
        hidden: true,
        default: 4,
    },
    showVencordContributor: {
        type: OptionType.BOOLEAN,
        description: "Enable to show Vencord contributor badges in chat.",
        hidden: true,
        default: true,
    },
    VencordContributorPosition: {
        type: OptionType.NUMBER,
        description: "The position of the Vencord Contributor badge.",
        hidden: true,
        default: 5,
    },
    showDiscordProfile: {
        type: OptionType.BOOLEAN,
        description: "Enable to show Discord profile badges in chat.",
        hidden: true,
        default: true,
    },
    DiscordProfilePosition: {
        type: OptionType.NUMBER,
        description: "The position of the Discord profile badges.",
        hidden: true,
        default: 6,
    },
    showDiscordNitro: {
        type: OptionType.BOOLEAN,
        description: "Enable to show Discord Nitro badges in chat.",
        hidden: true,
        default: true,
    },
    DiscordNitroPosition: {
        type: OptionType.NUMBER,
        description: "The position of the Discord Nitro badge.",
        hidden: true,
        default: 7,
    },
    badgeSettings: {
        type: OptionType.COMPONENT,
        description: "Setup badge layout and visibility",
        render(): Equicord.UiNode {
            const ordered = getSortedBadgeGroups();
            return {
                type: "stack",
                gap: 6,
                children: [
                    {
                        type: "text",
                        text: "Toggle and reorder badge categories displayed beside message authors in chat.",
                        color: "muted",
                    },
                    ...ordered.map((group, index): Equicord.UiNode => ({
                        type: "row",
                        gap: 6,
                        justify: "between",
                        children: [
                            {
                                type: "switch",
                                id: `toggle-${group.key}`,
                                label: group.label,
                                value: Boolean(settings.store[group.showKey]),
                                action: `toggle:${group.key}`,
                            },
                            {
                                type: "row",
                                gap: 4,
                                children: [
                                    {
                                        type: "button",
                                        id: `up-${group.key}`,
                                        label: "Up",
                                        tooltip: `Move ${group.label} up`,
                                        icon: "icons/ChevronSmallUp.svg",
                                        size: "small",
                                        variant: "secondary",
                                        disabled: index === 0,
                                        action: `up:${group.key}`,
                                    },
                                    {
                                        type: "button",
                                        id: `down-${group.key}`,
                                        label: "Down",
                                        tooltip: `Move ${group.label} down`,
                                        icon: "icons/ChevronSmallDown.svg",
                                        size: "small",
                                        variant: "secondary",
                                        disabled: index === ordered.length - 1,
                                        action: `down:${group.key}`,
                                    },
                                ],
                            },
                        ],
                    })),
                ],
            };
        },
        onAction(action: string) {
            const [verb, key] = action.split(":") as [string, BadgeGroupKey | undefined];
            const group = BADGE_GROUPS.find(g => g.key === key);
            if (!group) return;
            if (verb === "toggle") settings.store[group.showKey] = !settings.store[group.showKey];
            else if (verb === "up") moveBadgeGroup(group.key, -1);
            else if (verb === "down") moveBadgeGroup(group.key, 1);
        },
    },
});

const PUBLIC_FLAG_LABELS: ReadonlyArray<readonly [number, string]> = [
    [1 << 0, "Discord Staff"],
    [1 << 1, "Partnered Server Owner"],
    [1 << 2, "HypeSquad Events"],
    [1 << 6, "HypeSquad Bravery"],
    [1 << 7, "HypeSquad Brilliance"],
    [1 << 8, "HypeSquad Balance"],
    [1 << 3, "Discord Bug Hunter"],
    [1 << 14, "Discord Bug Hunter"],
    [1 << 17, "Early Verified Bot Developer"],
    [1 << 9, "Early Supporter"],
    [1 << 18, "Moderator Programs Alumni"],
    [1 << 22, "Active Developer"],
];

function classifyRegisteredBadge(badge: Equicord.ProfileBadge): BadgeGroupKey | null {
    const raw = `${badge.source ?? ""} ${badge.owner ?? ""} ${badge.id ?? ""} ${badge.description ?? ""}`.toLowerCase();
    if (raw.includes("equicord") && (raw.includes("donor") || raw.includes("donator"))) return "EquicordDonor";
    if (raw.includes("equicord") && (raw.includes("contrib") || raw.includes("dev"))) return "EquicordContributor";
    if (raw.includes("vencord") && (raw.includes("donor") || raw.includes("donator"))) return "VencordDonor";
    if (raw.includes("vencord") && (raw.includes("contrib") || raw.includes("dev"))) return "VencordContributor";
    return null;
}

function collectUserBadges(userId: string, fallbackAuthor?: Record<string, any>): string[] {
    const registered = badges.get(userId);
    const user = stores.user(userId) ?? fallbackAuthor;
    const buckets: Record<BadgeGroupKey, string[]> = {
        EquicordDonor: [],
        EquicordContributor: [],
        VencordDonor: [],
        VencordContributor: [],
        DiscordProfile: [],
        DiscordNitro: [],
    };
    const uncategorized: string[] = [];

    for (const b of registered) {
        const label = b.description || b.id;
        const bucket = classifyRegisteredBadge(b);
        if (bucket) buckets[bucket].push(label);
        else uncategorized.push(label);
    }

    if (user) {
        const flags = Number(user.flags ?? fallbackAuthor?.flags ?? 0) | Number(user.public_flags ?? fallbackAuthor?.public_flags ?? 0);
        for (const [bit, label] of PUBLIC_FLAG_LABELS) {
            if ((flags & bit) !== 0) buckets.DiscordProfile.push(label);
        }
        const premiumType = Number(user.premium_type ?? fallbackAuthor?.premium_type ?? 0);
        if (premiumType > 0) {
            const suffix = premiumType === 3 ? " Basic" : premiumType === 1 ? " Classic" : "";
            buckets.DiscordNitro.push(`Discord Nitro${suffix}`);
        }
    }

    const out: string[] = [];
    for (const group of getSortedBadgeGroups()) {
        if (!settings.store[group.showKey]) continue;
        out.push(...buckets[group.key]);
    }
    out.push(...uncategorized);
    return out;
}

definePlugin({
    name: "ShowBadgesInChat",
    description: "Shows the message author's badges beside their name in chat.",
    tags: ["Appearance", "Chat"],
    authors: [
        { name: "Inbestigator", id: "761777382041714690" },
        { name: "krystalskullofficial", id: "929208515883569182" },
    ],
    settings,

    commands: [
        {
            name: "chatbadges",
            description: "List all Equicord/Vencord/Discord badges for a user",
            usage: "/chatbadges [userId]",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /chatbadges <userId>");
                    return { cancel: true };
                }
                const desc = collectUserBadges(userId);
                messages.sendBotMessage(
                    ctx.channelId,
                    desc.length ? `Badges for ${userId}: ${desc.join(", ")}` : `No badges found for ${userId}.`,
                );
                return { cancel: true };
            },
        },
    ],
});
