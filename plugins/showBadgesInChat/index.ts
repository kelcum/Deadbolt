import { getProfileBadges } from "@api/Badges";
import { definePluginSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { type Dev, Devs, EquicordDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const discordBadges: readonly [number, string, string][] = [
    [0, "Discord Staff", "5e74e9b61934fc1f67c65515d1f7e60d"],
    [1, "Partnered Server Owner", "3f9748e53446a137a052f3454e2de41e"],
    [2, "HypeSquad Events", "bf01d1073931f921909045f3a39fd264"],
    [6, "HypeSquad Bravery", "8a88d63823d8a71cd5e390baa45efa02"],
    [7, "HypeSquad Brilliance", "011940fd013da3f7fb926e4a1cd2e618"],
    [8, "HypeSquad Balance", "3aa41de486fa12454c3761e8e223442e"],
    [3, "Discord Bug Hunter", "2717692c7dca7289b35297368a940dd0"],
    [14, "Discord Bug Hunter", "848f79194d4be5ff5f81505cbd0ce1e6"],
    [17, "Early Verified Bot Developer", "6df5892e0f35b051f8b61eace34f4967"],
    [9, "Early Supporter", "7060786766c9c840eb3019e725d2b358"],
    [18, "Moderator Programs Alumni", "fee1624003e2fee35cb398e125dc479b"],
];

const vencordContributors = new Set(Object.values<Dev>(Devs).map(dev => dev.id));
const equicordContributors = new Set([...Object.values<Dev>(EquicordDevs), ...Object.values<Dev>(Devs).filter(dev => dev.equicord)].map(dev => dev.id));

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
    { key: "EquicordDonor", label: "Equicord donor badges", showKey: "showEquicordDonor", posKey: "EquicordDonorPosition" },
    { key: "EquicordContributor", label: "Equicord contributor badge", showKey: "showEquicordContributor", posKey: "EquicordContributorPosition" },
    { key: "VencordDonor", label: "Vencord donor badges", showKey: "showVencordDonor", posKey: "VencordDonorPosition" },
    { key: "VencordContributor", label: "Vencord contributor badge", showKey: "showVencordContributor", posKey: "VencordContributorPosition" },
    { key: "DiscordProfile", label: "Discord profile badges (HypeSquad, Discord Staff, Early Supporter, etc.)", showKey: "showDiscordProfile", posKey: "DiscordProfilePosition" },
    { key: "DiscordNitro", label: "Nitro badge", showKey: "showDiscordNitro", posKey: "DiscordNitroPosition" },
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

definePlugin({
    name: "ShowBadgesInChat",
    description: "Shows the message author's badges beside their name in chat.",
    tags: ["Appearance", "Chat"],
    authors: [Devs.Inbestigator, EquicordDevs.KrystalSkull],
    settings,
    renderMessageDecoration({ message }) {
        const author = message.author;
        if (!author?.id) return null;
        const user = UserStore.getUser(author.id) ?? author;
        const flags = Number(user.flags || user.public_flags || author.public_flags || 0);
        const premiumType = Number(user.premium_type ?? author.premium_type ?? 0);
        const profileBadges = getProfileBadges(author.id);
        const children: Equicord.UiNode[] = getSortedBadgeGroups()
            .filter(group => settings.store[group.showKey])
            .flatMap((group): [string, string][] => {
                switch (group.key) {
                    case "EquicordDonor":
                    case "VencordDonor": {
                        const source = group.key === "EquicordDonor" ? "equicord_donor" : "vencord_donor";
                        return profileBadges.filter(b => b.id.startsWith(source + "_badge_") && b.iconSrc)
                            .map(b => [b.iconSrc!, b.description || group.label]);
                    }
                    case "EquicordContributor":
                        return equicordContributors.has(author.id) ? [["https://equicord.org/assets/favicon.png", "Equicord Contributor"]] : [];
                    case "VencordContributor":
                        return vencordContributors.has(author.id) ? [["https://cdn.discordapp.com/emojis/1092089799109775453.png", "Vencord Contributor"]] : [];
                    case "DiscordProfile":
                        return discordBadges.filter(([bit]) => flags & (1 << bit)).map(([, name, hash]) => [`https://cdn.discordapp.com/badge-icons/${hash}.png`, name]);
                    case "DiscordNitro":
                        return premiumType > 0 ? [[
                            "https://cdn.discordapp.com/badge-icons/2ba85e8026a8614b640c2837bcdfe21b.png",
                            premiumType === 3 ? "Discord Nitro Basic" : premiumType === 1 ? "Discord Nitro Classic" : "Discord Nitro",
                        ]] : [];
                }
            })
            .map(([src, tooltip]) => ({ type: "image", src, tooltip, size: 20 }));
        return children.length ? { type: "row", gap: 2, align: "center", children } : null;
    },
});
