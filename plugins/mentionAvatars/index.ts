import { addMessageAccessory, refreshMessageAccessories, removeMessageAccessory } from "@api/MessageAccessories";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, UserStore } from "@api/Stores";
import { getCachedUser } from "@api/Users";
import { Devs } from "@utils/constants";
import { openUserProfile } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    showAtSymbol: {
        displayName: "Show @ Symbol",
        type: OptionType.BOOLEAN,
        description: "Show the @ symbol on user mentions.",
        default: true,
        onChange: () => refreshMessageAccessories(),
    },
});

function defaultAvatarIndex(userId: string): number {
    if (!/^\d+$/.test(userId)) return 0;
    try {
        return Number((BigInt(userId) >> 22n) % 6n);
    } catch {
        return 0;
    }
}

function avatarUrlFor(userId: string, mentionObj?: Record<string, any>, guildId?: string): { name: string; url: string } {
    const cached = UserStore.getUser(userId);
    const nativeUser = getCachedUser(userId);
    const name = String(
        mentionObj?.member?.nick
        || mentionObj?.global_name
        || mentionObj?.username
        || cached?.global_name
        || cached?.username
        || nativeUser?.globalName
        || nativeUser?.username
        || userId,
    );
    const guildAvatar = guildId && mentionObj?.member?.avatar ? String(mentionObj.member.avatar) : null;
    if (guildAvatar && guildId) {
        return {
            name,
            url: `https://cdn.discordapp.com/guilds/${guildId}/users/${userId}/avatars/${guildAvatar}.${guildAvatar.startsWith("a_") ? "gif" : "png"}?size=256`,
        };
    }
    const hash = mentionObj?.avatar
        ? String(mentionObj.avatar)
        : (cached?.avatar ? String(cached.avatar) : (nativeUser?.avatar ?? null));
    const url = hash
        ? `https://cdn.discordapp.com/avatars/${userId}/${hash}.${hash.startsWith("a_") ? "gif" : "png"}?size=256`
        : `https://cdn.discordapp.com/embed/avatars/${defaultAvatarIndex(userId)}.png`;
    return { name, url };
}

function roleIconFor(roleId: string, guildId?: string): { name: string; url: string | null } {
    const guild = guildId ? GuildStore.getGuild(guildId) : undefined;
    const roles: Record<string, any>[] = Array.isArray(guild?.roles) ? guild.roles : [];
    const role = roles.find(r => String(r?.id) === roleId);
    const name = String(role?.name || roleId);
    const url = role?.icon
        ? `https://cdn.discordapp.com/role-icons/${roleId}/${role.icon}.webp?size=24&quality=lossless`
        : null;
    return { name, url };
}

definePlugin({
    name: "MentionAvatars",
    description: "Shows avatars and role icons for mentions.",
    tags: ["Appearance", "Customisation"],
    authors: [Devs.Ven, Devs.SerStars],
    isVencord: true,
    settings,

    start() {
        addMessageAccessory("MentionAvatars", ({ message, channel, channelId }) => {
            const text = message.content;
            if (typeof text !== "string" || !text.includes("<@") || text.includes("||")) return null;
            const guildId = message.guild_id ?? channel?.guild_id ?? ChannelStore.getChannel(channelId)?.guild_id;
            const users = Array.isArray(message.mentions) ? message.mentions : [];
            const seen = new Set<string>();
            const children: Equicord.UiNode[] = [];
            for (const match of text.replace(/`{3}[\s\S]*?(?:`{3}|$)|`[^`\n]*`/g, "").matchAll(/<@([!&]?)(\d{1,20})>/g)) {
                const [, kind, id] = match;
                if (match.input[match.index - 1] === "\\" || seen.has(id)) continue;
                seen.add(id);
                const role = kind === "&";
                const { name, url } = role
                    ? roleIconFor(id, guildId)
                    : avatarUrlFor(id, users.find(user => user?.id === id), guildId);
                const prefix = role || settings.store.showAtSymbol ? "@" : "";
                children.push({
                    type: "row",
                    gap: 3,
                    action: !role && openUserProfile ? id : undefined,
                    children: [
                        url ? { type: "avatar", userId: role ? undefined : id, src: url, name, size: 16 }
                            : { type: "icon", icon: "icons/ShieldUser.svg", size: 16 },
                        { type: "text", text: prefix + name, size: 13, weight: 500 },
                    ],
                });
                if (children.length === 20) break;
            }
            return children.length ? { type: "row", gap: 8, wrap: true, children } : null;
        }, undefined, ({ action }) => {
            if (action && /^\d+$/.test(action)) openUserProfile?.(action);
        });
    },

    stop() {
        removeMessageAccessory("MentionAvatars");
    },
});
