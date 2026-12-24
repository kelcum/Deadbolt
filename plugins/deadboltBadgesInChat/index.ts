import { getProfileBadges } from "@api/Badges";
import { definePluginSettings } from "@api/Settings";
import { DeadboltDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    badgeSize: {
        type: OptionType.SLIDER,
        description: "How big each badge is, in pixels.",
        markers: [16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26],
        default: 20,
    },
    maxBadges: {
        type: OptionType.NUMBER,
        description: "Most badges shown next to a name. The rest go into a +N at the end.",
        default: 12,
        isValid: value => Number.isInteger(value) && value >= 1 || "Show at least one badge.",
    },
});

definePlugin({
    name: "DeadboltBadgesInChat",
    description: "Shows people's Deadbolt badges next to their name in chat.",
    authors: [DeadboltDevs.K3],
    tags: ["Appearance", "Chat"],
    enabledByDefault: true,
    settings,

    renderMessageDecoration({ message }) {
        const badges = message.author ? getProfileBadges(message.author.id).filter(badge => badge.infoLabel === "Deadbolt" && badge.iconSrc) : [];
        if (!badges.length) return null;
        const { badgeSize, maxBadges } = settings.store;
        const shown = badges.length > maxBadges ? badges.slice(0, Math.max(1, maxBadges - 1)) : badges;
        const rest = badges.length - shown.length;
        return {
            type: "row",
            gap: 2,
            align: "center",
            children: [
                ...shown.map(badge => ({ type: "image" as const, src: badge.iconSrc!, size: badgeSize })),
                ...(rest ? [{ type: "text" as const, text: `+${rest}`, size: 12, color: "muted" }] : []),
            ],
        };
    },
});
