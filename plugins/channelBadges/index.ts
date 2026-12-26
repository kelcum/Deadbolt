import { addChannelToolbarButton } from "@api/HeaderBar";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, SelectedChannelStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    oneBadgePerChannel: { type: OptionType.BOOLEAN, default: false, description: "Show only one badge per channel", restartNeeded: true },
    showTextBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Text badge", restartNeeded: true },
    showVoiceBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Voice badge", restartNeeded: true },
    showCategoryBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Category badge", restartNeeded: true },
    showDirectoryBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Directory badge", restartNeeded: true },
    showAnnouncementThreadBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Announcement Thread badge", restartNeeded: true },
    showPublicThreadBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Public Thread badge", restartNeeded: true },
    showPrivateThreadBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Private Thread badge", restartNeeded: true },
    showStageBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Stage badge", restartNeeded: true },
    showAnnouncementBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Announcement badge", restartNeeded: true },
    showForumBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Forum badge", restartNeeded: true },
    showMediaBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Media badge", restartNeeded: true },
    showNSFWBadge: { type: OptionType.BOOLEAN, default: true, description: "Show NSFW badge", restartNeeded: true },
    showLockedBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Locked badge", restartNeeded: true },
    showRulesBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Rules badge", restartNeeded: true },
    showUnknownBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Unknown badge", restartNeeded: true },

    textBadgeLabel: { type: OptionType.STRING, default: "Text", description: "Text badge label", restartNeeded: true },
    voiceBadgeLabel: { type: OptionType.STRING, default: "Voice", description: "Voice badge label", restartNeeded: true },
    categoryBadgeLabel: { type: OptionType.STRING, default: "Category", description: "Category badge label", restartNeeded: true },
    announcementBadgeLabel: { type: OptionType.STRING, default: "News", description: "Announcement badge label", restartNeeded: true },
    announcementThreadBadgeLabel: { type: OptionType.STRING, default: "News Thread", description: "Announcement Thread badge label", restartNeeded: true },
    publicThreadBadgeLabel: { type: OptionType.STRING, default: "Thread", description: "Public Thread badge label", restartNeeded: true },
    privateThreadBadgeLabel: { type: OptionType.STRING, default: "Private Thread", description: "Private Thread badge label", restartNeeded: true },
    stageBadgeLabel: { type: OptionType.STRING, default: "Stage", description: "Stage badge label", restartNeeded: true },
    directoryBadgeLabel: { type: OptionType.STRING, default: "Directory", description: "Directory badge label", restartNeeded: true },
    forumBadgeLabel: { type: OptionType.STRING, default: "Forum", description: "Forum badge label", restartNeeded: true },
    mediaBadgeLabel: { type: OptionType.STRING, default: "Media", description: "Media badge label", restartNeeded: true },
    nsfwBadgeLabel: { type: OptionType.STRING, default: "NSFW", description: "NSFW badge label", restartNeeded: true },
    lockedBadgeLabel: { type: OptionType.STRING, default: "Locked", description: "Locked badge label", restartNeeded: true },
    rulesBadgeLabel: { type: OptionType.STRING, default: "Rules", description: "Rules badge label", restartNeeded: true },
    unknownBadgeLabel: { type: OptionType.STRING, default: "Unknown", description: "Unknown badge label", restartNeeded: true },

    textBadgeColor: { type: OptionType.STRING, default: "", description: "Text badge color", restartNeeded: true },
    voiceBadgeColor: { type: OptionType.STRING, default: "", description: "Voice badge color", restartNeeded: true },
    categoryBadgeColor: { type: OptionType.STRING, default: "", description: "Category badge color", restartNeeded: true },
    announcementBadgeColor: { type: OptionType.STRING, default: "", description: "Announcement badge color", restartNeeded: true },
    announcementThreadBadgeColor: { type: OptionType.STRING, default: "", description: "Announcement Thread badge color", restartNeeded: true },
    publicThreadBadgeColor: { type: OptionType.STRING, default: "", description: "Public Thread badge color", restartNeeded: true },
    privateThreadBadgeColor: { type: OptionType.STRING, default: "", description: "Private Thread badge color", restartNeeded: true },
    stageBadgeColor: { type: OptionType.STRING, default: "", description: "Stage badge color", restartNeeded: true },
    directoryBadgeColor: { type: OptionType.STRING, default: "", description: "Directory badge color", restartNeeded: true },
    forumBadgeColor: { type: OptionType.STRING, default: "", description: "Forum badge color", restartNeeded: true },
    mediaBadgeColor: { type: OptionType.STRING, default: "", description: "Media badge color", restartNeeded: true },
    nsfwBadgeColor: { type: OptionType.STRING, default: "", description: "NSFW badge color", restartNeeded: true },
    lockedBadgeColor: { type: OptionType.STRING, default: "", description: "Locked badge color", restartNeeded: true },
    rulesBadgeColor: { type: OptionType.STRING, default: "", description: "Rules badge color", restartNeeded: true },
    unknownBadgeColor: { type: OptionType.STRING, default: "", description: "Unknown badge color", restartNeeded: true },
});

const types: Record<number, string> = {
    0: "text", 2: "voice", 4: "category", 5: "announcement",
    10: "announcementThread", 11: "publicThread", 12: "privateThread",
    13: "stage", 14: "directory", 15: "forum", 16: "media",
};
const colors: Record<string, string> = {
    voice: "#3ba55d", category: "#4f545c", directory: "#faa61a", announcement: "#faa61a",
    announcementThread: "#7289da", publicThread: "#7289da", privateThread: "#7289da",
    nsfw: "#e91e63", locked: "#b9bbbe", unknown: "#747f8d",
};
let removeBadges: (() => void) | undefined;

definePlugin({
    name: "ChannelBadges",
    description: "Adds badges to channels based on their type",
    tags: ["Appearance", "Customisation", "Servers"],
    authors: [Devs.creations, Devs.thororen],
    settings,

    start() {
        removeBadges = addChannelToolbarButton("channel-badges", () => {
            const id = SelectedChannelStore.getChannelId();
            const channel = id && ChannelStore.getChannel(id);
            if (!channel || !channel.guild_id) return null;

            const type = types[channel.type] ?? "unknown";
            const options: Record<string, string | boolean> = settings.store;
            if (!options[`show${type[0].toUpperCase() + type.slice(1)}Badge`]) return null;
            const keys: string[] = [];
            const thread = channel.thread_metadata;
            if (thread?.locked || thread?.archived) keys.push("locked");
            if (channel.nsfw || ([10, 11, 12].includes(channel.type) && channel.parent_id && ChannelStore.getChannel(channel.parent_id)?.nsfw)) keys.push("nsfw");
            if (settings.store.showRulesBadge && GuildStore.getGuild(channel.guild_id)?.rules_channel_id === id) keys.push("rules");
            keys.push(type);

            const children: Equicord.UiNode[] = [];
            const tips: string[] = [];
            for (const key of keys) {
                const name = key === "nsfw" ? "NSFW" : key[0].toUpperCase() + key.slice(1);
                if (!options[`show${name}Badge`]) continue;
                const text = String(options[key + "BadgeLabel"]).trim();
                if (!text) continue;
                const bg = String(options[key + "BadgeColor"]).trim() || colors[key] || "#5865f2";
                children.push({ type: "badge", text, bg, color: "#ffffff" });
                if (key === "locked") tips.push("This channel is locked.");
                else if (key === "nsfw") tips.push("This channel is marked as NSFW.");
                else if (key === "rules") tips.push("This is the server rules channel.");
                else tips.push(text);
                if (settings.store.oneBadgePerChannel) break;
            }
            if (!children.length) return null;
            const node: Equicord.UiNode = children.length === 1 ? children[0] : { type: "row", gap: 3, children };
            return { node, tooltip: tips.join("\n") };
        });
    },

    stop() {
        removeBadges?.();
        removeBadges = undefined;
    },
});
