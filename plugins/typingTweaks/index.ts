import { addChatBarButton, updateChatBarButton } from "@api/ChatButtons";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, RelationshipStore, UserStore } from "@api/Stores";
import { Devs, EquicordDevs } from "@utils/constants";
import { trackTyping } from "@utils/typing";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    showAvatars: {
        onChange: refresh,
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show avatars in the typing indicator",
    },
    showRoleColors: {
        onChange: refresh,
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in the typing indicator",
    },
    alternativeFormatting: {
        onChange: refresh,
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show a more useful message when several users are typing",
    },
    amITyping: {
        type: OptionType.BOOLEAN,
        default: false,
        onChange: refresh,
        description: "Shows you if other people can see you typing",
    },
});

const typing = trackTyping(refresh);
let remove: (() => void) | undefined;

function refresh() {
    const current = typing.current;
    const channel = current && typing.channels.get(current);
    const self = UserStore.getCurrentUser()?.id;
    const users = channel ? [...channel.values()].filter(user => {
        if (user.id === self) return settings.store.amITyping;
        const rel = RelationshipStore.getRelationship(user.id);
        return rel?.type !== 2 && !rel?.user_ignored;
    }) : [];
    if (!current || !users.length) {
        remove?.();
        remove = undefined;
        return;
    }

    const { showRoleColors, showAvatars, alternativeFormatting } = settings.store;
    const guild = ChannelStore.getChannel(current)?.guild_id;
    const roles = guild && showRoleColors ? GuildStore.getGuild(guild)?.roles ?? [] : [];
    const children: Equicord.UiNode[] = [];
    const count = users.length > 3 ? (alternativeFormatting ? 2 : 0) : users.length;
    for (const [index, user] of users.slice(0, count).entries()) {
        if (index) children.push({ type: "text", text: index === users.length - 1 ? "and" : ",", size: 12, color: "muted" });
        if (showAvatars) children.push({ type: "avatar", userId: user.id, name: user.name, size: 18 });
        let color: string | undefined;
        let highest = -1;
        for (const role of roles) {
            const value = role.colors?.primary_color || role.color;
            if (!value || role.position <= highest || !user.roles.includes(role.id)) continue;
            color = "#" + value.toString(16).padStart(6, "0");
            highest = role.position;
        }
        children.push({ type: "text", text: user.name, color, weight: 600, size: 12 });
    }
    const suffix = !count ? "Several people are typing..." : users.length > count
        ? `and ${users.length - count} others are typing...`
        : users.length === 1 ? "is typing..." : "are typing...";
    children.push({ type: "text", text: suffix, color: "muted", size: 12 });
    const node: Equicord.UiNode = { type: "row", gap: 4, children };
    if (remove) updateChatBarButton("typing-users", { node });
    else remove = addChatBarButton("typing-users", { chat: "main", node });
}

definePlugin({
    name: "TypingTweaks",
    description: "Show avatars and role colours in the typing indicator",
    tags: ["Appearance", "Customisation"],
    authors: [Devs.zt, Devs.sadan, EquicordDevs.MrDiamond],
    isVencord: true,
    isModified: true,
    settings,
    gateway: typing.gateway,
    stop: typing.clear,
});
