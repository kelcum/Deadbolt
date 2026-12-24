import { addKeyListener, KeyboardEvent, removeKeyListener } from "@api/Keyboard";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, MessageStore, PermissionStore, SelectedChannelStore } from "@api/Stores";
import { DeadboltDevs, PermissionsBits } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    emojis: {
        type: OptionType.STRING,
        description: "Emojis for Alt+1 to Alt+9, separated by spaces.",
        default: "👍 ❤️ 😂 😮 😢 🔥 👀 ✅ ❌",
    }
});

function onKeyDown(e: KeyboardEvent) {
    if (e.repeat || !e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || !/^Digit[1-9]$/.test(e.code)) return;
    const emoji = settings.store.emojis.trim().split(/\s+/)[Number(e.code.slice(5)) - 1];
    const channelId = SelectedChannelStore.getChannelId();
    if (!emoji || !channelId) return;
    const message = MessageStore.getMessages(channelId).reduce<Record<string, any> | undefined>((last, m) => !last || BigInt(m.id) > BigInt(last.id) ? m : last, undefined);
    if (!message) return;
    e.preventDefault();

    const channel = ChannelStore.getChannel(channelId);
    if (channel?.guild_id && !PermissionStore.can(PermissionsBits.ADD_REACTIONS, channel)) {
        showToast?.("You can't add reactions in this channel.", "critical");
        return;
    }
    const reacted = message.reactions?.some((r: any) => r.me && r.emoji.name === emoji && !r.emoji.id);
    const url = `/channels/${channelId}/messages/${message.id}/reactions/${encodeURIComponent(emoji)}/@me`;
    (reacted ? RestAPI.del({ url }) : RestAPI.put({ url })).catch(() => showToast?.("Couldn't react to that message.", "critical"));
}

definePlugin({
    name: "ReactionKeybinds",
    description: "Press Alt+1 to Alt+9 to react with your favorite emojis to the latest message. Press again to remove it.",
    tags: ["Reactions", "Shortcuts"],
    authors: [DeadboltDevs.K3],
    settings,

    start() {
        addKeyListener("keydown", onKeyDown);
    },

    stop() {
        removeKeyListener("keydown", onKeyDown);
    }
});
