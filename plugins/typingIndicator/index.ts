import { addChannelToolbarButton, updateHeaderBarButton } from "@api/HeaderBar";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, RelationshipStore, UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { trackTyping } from "@utils/typing";
import definePlugin, { OptionType } from "@utils/types";

const IndicatorMode = {
    Dots: 1,
    Avatars: 2,
} as const;

const settings = definePluginSettings({
    includeCurrentChannel: {
        onChange: refresh,
        type: OptionType.BOOLEAN,
        description: "Whether to show the typing indicator for the currently selected channel",
        default: true,
    },
    includeMutedChannels: {
        onChange: refresh,
        type: OptionType.BOOLEAN,
        description: "Whether to show the typing indicator for muted channels.",
        default: false,
    },
    includeIgnoredUsers: {
        onChange: refresh,
        type: OptionType.BOOLEAN,
        description: "Whether to show the typing indicator for ignored users.",
        default: false,
    },
    includeBlockedUsers: {
        onChange: refresh,
        type: OptionType.BOOLEAN,
        description: "Whether to show the typing indicator for blocked users.",
        default: false,
    },
    indicatorMode: {
        onChange: refresh,
        type: OptionType.SELECT,
        description: "How should the indicator be displayed?",
        options: [
            { label: "Avatars and animated dots", value: IndicatorMode.Dots | IndicatorMode.Avatars, default: true },
            { label: "Animated dots", value: IndicatorMode.Dots },
            { label: "Avatars", value: IndicatorMode.Avatars },
        ],
    },
});

const typing = trackTyping(refresh);
let remove: (() => void) | undefined;

function refresh() {
    const current = typing.current;
    const guild = current && ChannelStore.getChannel(current)?.guild_id;
    const children: Equicord.UiNode[] = [];
    if (guild && typing.channels.size) {
        const { indicatorMode, includeCurrentChannel, includeMutedChannels, includeIgnoredUsers, includeBlockedUsers } = settings.store;
        const self = UserStore.getCurrentUser()?.id;
        const overrides = includeMutedChannels ? [] : GuildStore.getGuildSettings().find(g => g.guild_id === guild)?.channel_overrides ?? [];
        for (const [id, users] of typing.channels) {
            if (!includeCurrentChannel && id === current) continue;
            const channel = ChannelStore.getChannel(id);
            if (!channel || channel.guild_id !== guild || !channel.name) continue;
            if (overrides.some((entry: any) => entry.muted && (entry.channel_id === id || entry.channel_id === channel.parent_id))) continue;
            const visible = [...users.values()].filter(user => {
                if (user.id === self) return false;
                const rel = RelationshipStore.getRelationship(user.id);
                return (includeBlockedUsers || rel?.type !== 2) && (includeIgnoredUsers || !rel?.user_ignored);
            });
            if (!visible.length) continue;
            const names = visible.slice(0, 3).map(user => user.name).join(", ");
            const extra = visible.length > 3 ? ` and ${visible.length - 3} others` : "";
            const tooltip = names + extra + (visible.length === 1 ? " is typing..." : " are typing...");
            children.push({ type: "text", text: "#" + channel.name, tooltip, size: 12 });
            if (indicatorMode & IndicatorMode.Avatars) {
                for (const user of visible.slice(0, 3)) {
                    children.push({ type: "avatar", userId: user.id, name: user.name, size: 18 });
                }
            }
            if (indicatorMode & IndicatorMode.Dots) children.push({ type: "text", text: "•••", tooltip, color: "muted", size: 11 });
            if (children.length >= 8) break;
        }
    }
    if (!children.length) {
        remove?.();
        remove = undefined;
        return;
    }
    const node: Equicord.UiNode = { type: "row", gap: 4, children };
    if (remove) updateHeaderBarButton("typing-indicator", { node });
    else remove = addChannelToolbarButton("typing-indicator", { node });
}

definePlugin({
    name: "TypingIndicator",
    description: "Adds an indicator if someone is typing on a channel.",
    tags: ["Notifications", "Appearance", "Servers"],
    authors: [Devs.Nuckyz, Devs.fawn, Devs.Sqaaakoi],
    isVencord: true,
    isModified: true,
    settings,
    gateway: typing.gateway,
    stop: typing.clear,
});
