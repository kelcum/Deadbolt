import { badges } from "@api/Badges";
import { type Dev, Devs, EquicordDevs } from "@utils/constants";
import definePlugin from "@utils/types";

const badgeIds = (devs: Dev[]) => new Set(devs.filter(dev => dev.id !== "0" && dev.badge !== false).map(dev => dev.id));

const vencordContributors = badgeIds(Object.values(Devs));
const equicordContributors = badgeIds([...Object.values(EquicordDevs), ...Object.values<Dev>(Devs).filter(dev => dev.equicord)]);

definePlugin({
    name: "ContributorBadges",
    description: "Adds the Equicord and Vencord contributor badges.",
    authors: [Devs.thororen],
    required: true,
    userProfileBadges: [
        {
            id: "vencord_contributor_badge",
            description: "Vencord Contributor",
            infoLabel: "Vencord",
            rarity: badges.BadgeRarity.MYTHIC,
            iconSrc: "https://cdn.discordapp.com/emojis/1562267648857997356.webp?size=128",
            largeIconSrc: "https://cdn.discordapp.com/emojis/1562267648857997356.webp?size=512",
            position: badges.BadgePosition.START,
            shouldShow: ({ userId }) => vencordContributors.has(userId),
        },
        {
            id: "equicord_contributor_badge",
            description: "Equicord Contributor",
            infoLabel: "Equicord",
            rarity: badges.BadgeRarity.MYTHIC,
            iconSrc: "https://cdn.discordapp.com/emojis/1563740725726683167.webp?size=128",
            largeIconSrc: "https://cdn.discordapp.com/emojis/1563740725726683167.webp?size=512",
            position: badges.BadgePosition.START,
            shouldShow: ({ userId }) => equicordContributors.has(userId),
        },
    ],
});
