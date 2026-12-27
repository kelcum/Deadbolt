import { addMessageAccessory } from "@api/MessageAccessories";
import { isPluginEnabled } from "@api/PluginManager";
import { Settings } from "@api/Settings";
import { ChannelStore, GuildStore, UserStore } from "@api/Stores";
import { getCachedUser } from "@api/Users";
import { openUserProfile } from "@utils/native";

interface Role {
    id: string;
    name?: string;
    icon?: string;
    position: number;
    color?: number;
    colors?: { primary_color?: number; };
}

function roleColor(role?: Role) {
    const value = role?.colors?.primary_color || role?.color;
    if (value && Number.isInteger(value) && value > 0 && value <= 0xffffff) return "#" + value.toString(16).padStart(6, "0");
}

export function defaultAvatarIndex(userId: string): number {
    if (!/^\d+$/.test(userId)) return 0;
    try {
        return Number((BigInt(userId) >> 22n) % 6n);
    } catch {
        return 0;
    }
}

export function avatarUrlFor(userId: string, mentionObj?: Record<string, any>, guildId?: string): { name: string; url: string } {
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

export function addMentionAccessory(owner: "MentionAvatars" | "RoleColorEverywhere") {
    const avatars = owner === "MentionAvatars";
    addMessageAccessory(owner, ({ message, channel, channelId }) => {
        if (!Settings.plugins[owner]?.mentionsBelow) return null;
        const text = message.content;
        if (typeof text !== "string" || !text.includes("<@")) return null;
        if (!avatars && isPluginEnabled("MentionAvatars")) return null;
        const colors = (!avatars || isPluginEnabled("RoleColorEverywhere")) && Settings.plugins.RoleColorEverywhere?.chatMentions !== false;
        if (!avatars && !colors) return null;
        const guildId = message.guild_id ?? channel?.guild_id ?? ChannelStore.getChannel(channelId)?.guild_id;
        const guild = guildId && GuildStore.getGuild(guildId);
        const roles: Role[] = Array.isArray(guild?.roles) ? guild.roles : [];
        const users = Array.isArray(message.mentions) ? message.mentions : [];
        const seen = new Set<string>();
        const children: Equicord.UiNode[] = [];
        for (const match of text.replace(/\|\|[\s\S]*?(?:\|\||$)|`{3}[\s\S]*?(?:`{3}|$)|`[^`\n]*`/g, "").matchAll(/<@([!&]?)(\d{1,20})>/g)) {
            const [, kind, id] = match;
            if (match.input[match.index - 1] === "\\" || seen.has(id)) continue;
            seen.add(id);
            const role = kind === "&";
            const mention = role ? undefined : users.find(user => user?.id === id);
            const member = role ? undefined : guild?.members?.find((m: any) => (m.user?.id ?? m.user_id) === id);
            const user = member ? { ...member.user, ...mention, member: { ...member, ...mention?.member } } : mention;
            let top = role ? roles.find(r => r.id === id) : undefined;
            if (!role && colors) {
                const ids = user?.member?.roles;
                if (Array.isArray(ids)) {
                    for (const r of roles) {
                        if (r.id !== guildId && ids.includes(r.id) && roleColor(r) && (!top || r.position > top.position)) top = r;
                    }
                }
            }
            const color = colors ? roleColor(top) : undefined;
            if (!avatars && !color) continue;
            const { name, url } = role
                ? { name: top?.name || id, url: top?.icon && `https://cdn.discordapp.com/role-icons/${id}/${top.icon}.webp?size=24&quality=lossless` }
                : avatarUrlFor(id, user, guildId);
            const prefix = !avatars || role || Settings.plugins.MentionAvatars?.showAtSymbol !== false ? "@" : "";
            const parts: Equicord.UiNode[] = [];
            if (avatars) {
                parts.push(url ? { type: "avatar", userId: role ? undefined : id, src: url, name, size: 16 }
                    : { type: "icon", icon: "icons/ShieldUser.svg", size: 16 });
            }
            parts.push({ type: "text", text: prefix + name, size: 13, weight: 500, color });
            children.push({ type: "row", gap: 3, action: !role && openUserProfile ? id : undefined, children: parts });
            if (children.length === 20) break;
        }
        return children.length ? { type: "row", gap: 8, wrap: true, children } : null;
    }, undefined, ({ action }) => {
        if (action && /^\d+$/.test(action)) openUserProfile?.(action);
    });
}
