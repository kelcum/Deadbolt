import { definePluginSettings } from "@api/Settings";
import { RelationshipStore, SelectedChannelStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { openExternal } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    regex: {
        type: OptionType.STRING,
        description: "Regex to trigger on",
        default: "hop on (?:fortnite|fn)",
    },
    url: {
        type: OptionType.STRING,
        description: "URL to open",
        default: "com.epicgames.launcher://apps/fn%3A4fe75bbc5a674f4f9b356b5c90567da5%3AFortnite?action=launch&silent=true",
    },
});

function isBlockedUser(userId?: string): boolean {
    if (!userId) return false;
    const rel = RelationshipStore.getRelationship(userId);
    if (rel && Number(rel.type) === 2) return true;
    return RelationshipStore.getBlocked().some(r => String(r?.id ?? r?.user?.id ?? "") === userId);
}

definePlugin({
    name: "HopOn",
    description: "Hop on! Opens a configurable URL when a message matches a custom regex in the current channel.",
    authors: [Devs.ImLvna],
    tags: ["Fun"],
    settings,

    gateway: {
        MESSAGE_CREATE(msg: { channel_id?: string; author?: { id?: string; }; content?: string; optimistic?: boolean; state?: string; }) {
            if (!msg?.content || typeof msg.content !== "string" || msg.optimistic || msg.state === "SENDING") return;
            const channelId = msg.channel_id ? String(msg.channel_id) : "";
            if (!channelId || channelId !== SelectedChannelStore.getChannelId()) return;
            const authorId = msg.author?.id ? String(msg.author.id) : "";
            if (isBlockedUser(authorId)) return;

            const pattern = settings.store.regex.trim();
            const targetUrl = settings.store.url.trim();
            if (!pattern || !targetUrl) return;
            try {
                if (new RegExp(pattern, "i").test(msg.content)) {
                    openExternal?.(targetUrl);
                }
            } catch {
                // Invalid user regex.
            }
        },
    },
});
