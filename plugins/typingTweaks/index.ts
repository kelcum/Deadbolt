import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, RelationshipStore, UserStore } from "@api/Stores";
import { Devs, EquicordDevs } from "@utils/constants";
import { setTypingTweaks } from "@utils/native";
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

function avatarUrlFor(userId: string, guildId: string | undefined, memberAvatar: string | null | undefined, userAvatar: string | null | undefined): string {
    if (guildId && memberAvatar) {
        const ext = memberAvatar.startsWith("a_") ? "gif" : "png";
        return `https://cdn.discordapp.com/guilds/${guildId}/users/${userId}/avatars/${memberAvatar}.${ext}?size=32`;
    }
    const avatar = userAvatar ?? UserStore.getUser(userId)?.avatar;
    if (avatar) {
        const ext = avatar.startsWith("a_") ? "gif" : "png";
        return `https://cdn.discordapp.com/avatars/${userId}/${avatar}.${ext}?size=32`;
    }
    try {
        const index = Number((BigInt(userId) >> 22n) % 6n);
        return `https://cdn.discordapp.com/embed/avatars/${index}.png`;
    } catch {
        return "https://cdn.discordapp.com/embed/avatars/0.png";
    }
}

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
        setTypingTweaks?.(null);
        return;
    }

    const { showRoleColors, showAvatars, alternativeFormatting } = settings.store;
    const guild = ChannelStore.getChannel(current)?.guild_id;
    const roles = guild && showRoleColors ? GuildStore.getGuild(guild)?.roles ?? [] : [];
    const payload = users.map(user => {
        let color: string | undefined;
        let highest = -1;
        for (const role of roles) {
            const value = role.colors?.primary_color || role.color;
            if (!value || role.position <= highest || !user.roles.includes(role.id)) continue;
            color = "#" + value.toString(16).padStart(6, "0");
            highest = role.position;
        }
        return {
            id: user.id,
            name: user.name,
            avatarUrl: showAvatars ? avatarUrlFor(user.id, guild, user.memberAvatar, user.avatar) : undefined,
            color,
        };
    });
    setTypingTweaks?.({
        showAvatars,
        showRoleColors,
        alternativeFormatting,
        users: payload,
    });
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
    start: refresh,
    stop() {
        typing.clear();
        setTypingTweaks?.(null);
    },
});
