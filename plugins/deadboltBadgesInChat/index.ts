import { getProfileBadges, type ProfileBadge } from "@api/Badges";
import { definePluginSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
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
        description: "Most badges shown next to a name. The rest go into a +N chip that opens the full badge list.",
        default: 12,
        isValid: value => Number.isInteger(value) && value >= 1 || "Show at least one badge.",
    },
});

const badgesOf = (userId: string) => getProfileBadges(userId).filter(badge => badge.infoLabel === "Deadbolt" && badge.iconSrc);

const badgeName = (badge: ProfileBadge) => badge.name ?? badge.description ?? "Badge";

const badgeImage = (badge: ProfileBadge, size: number, userId?: string) => ({
    type: "image" as const,
    src: badge.iconSrc!,
    size,
    animated: badge.iconSrc!.endsWith(".gif"),
    radius: 0,
    tooltip: badge.key,
    tooltipColors: badge.colors,
    contributor: badge.id === "deadbolt_contributor_badge" || badge.id === "deadbolt_plugin_creator_badge" ? userId : undefined,
});

let modal: Equicord.CustomModalHandle | undefined;

function openBadges(userId: string) {
    const user = UserStore.getUser(userId);
    modal?.close();
    modal = openModal({
        title: `${user?.global_name ?? user?.username ?? "Their"}${user ? "'s" : ""} badges`,
        size: "sm",
        body: {
            type: "scroll",
            maxHeight: 420,
            gap: 8,
            children: badgesOf(userId).map(badge => ({
                type: "row",
                gap: 8,
                align: "center",
                children: [
                    badgeImage(badge, 24),
                    { type: "text", text: badgeName(badge), flexGrow: 1 },
                ],
            })),
        },
        footer: [{ label: "Close", action: "close", variant: "primary" }],
        onAction: () => modal?.close(),
    });
}

definePlugin({
    name: "DeadboltBadgesInChat",
    description: "Shows people's Deadbolt badges next to their name in chat.",
    authors: [DeadboltDevs.K3],
    tags: ["Appearance", "Chat"],
    enabledByDefault: true,
    settings,

    renderMessageDecoration({ message }) {
        const badges = message.author ? badgesOf(message.author.id) : [];
        if (!badges.length) return null;
        const { badgeSize, maxBadges } = settings.store;
        const shown = badges.length > maxBadges ? badges.slice(0, maxBadges - 1) : badges;
        const rest = badges.length - shown.length;
        return {
            type: "row",
            gap: 2,
            align: "center",
            children: [
                ...shown.map(badge => badgeImage(badge, badgeSize, message.author.id)),
                ...(rest ? [{ type: "button" as const, id: `badges-more-${message.id}`, label: `+${rest}`, size: "small" as const, variant: "secondary" as const, action: `badges:${message.author.id}` }] : []),
            ],
        };
    },

    start() {
        const meta = {
            messageDecorationFactory: true,
            onClick: ({ action }: Equicord.UiClickEvent & { action?: string; }) => {
                if (action?.startsWith("badges:")) openBadges(action.slice(7));
            },
        };
        equicord.ui.messageDecorations.add("DeadboltBadgesInChat", meta);
    },

    stop() {
        modal?.close();
        modal = undefined;
    },
});
