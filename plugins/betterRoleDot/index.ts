import { refreshMemberListDecorators } from "@api/MemberListDecorators";
import { definePluginSettings } from "@api/Settings";
import { GuildStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { Devs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    bothStyles: {
        type: OptionType.BOOLEAN,
        description: "Show both role dot and coloured names",
        restartNeeded: true,
        default: false,
    },
    copyRoleColorInProfilePopout: {
        type: OptionType.BOOLEAN,
        description: "Allow click on role dot in profile popout to copy role color",
        restartNeeded: true,
        default: false,
    },
});

interface Role {
    id: string;
    position: number;
    color?: number;
    colors?: { primary_color?: number; };
}

interface Member {
    user?: { id: string; };
    user_id?: string;
    roles?: string[];
}

const members = new Map<string, string[]>();

function remember(guildId: string, member?: Member) {
    const id = member?.user?.id ?? member?.user_id;
    if (!settings.store.bothStyles || !guildId || !id || !Array.isArray(member?.roles)) return;
    const key = guildId + ":" + id;
    members.delete(key);
    if (members.size >= 4096) members.delete(members.keys().next().value!);
    members.set(key, member.roles);
}

function hex(role: Role) {
    const color = role.colors?.primary_color || role.color;
    if (color && Number.isInteger(color) && color > 0 && color <= 0xffffff) return "#" + color.toString(16).padStart(6, "0");
}

function copyColor(color: string) {
    if (copyToClipboard?.(color)) showToast?.("Copied " + color, "success");
}

definePlugin({
    name: "BetterRoleDot",
    description: "Copy role colour on RoleDot (accessibility setting) click. Also allows using both RoleDot and coloured names simultaneously",
    tags: ["Roles", "Appearance"],
    authors: [Devs.Ven, Devs.AutumnVN],
    isVencord: true,
    settings,

    renderMemberListDecorator({ user, guildId, type }) {
        if (!settings.store.bothStyles || type !== "guild" || !guildId || !user?.id) return null;
        const guild = GuildStore.getGuild(guildId);
        const ids = members.get(guildId + ":" + user.id)
            ?? guild?.members?.find((m: Member) => (m.user?.id ?? m.user_id) === user.id)?.roles;
        if (!ids?.length) return null;
        let top: Role | undefined;
        for (const role of guild?.roles ?? []) {
            if (role.id === guildId || !ids.includes(role.id) || !hex(role)) continue;
            if (!top || role.position > top.position) top = role;
        }
        const color = top && hex(top);
        return color ? { text: "●", color, tooltip: color, onClick: () => copyColor(color) } : null;
    },

    gateway: {
        "equicord:role-dot-click"({ guildId, roleId }: { guildId: string; roleId: string; }) {
            if (!settings.store.bothStyles && !settings.store.copyRoleColorInProfilePopout) return;
            const role = GuildStore.getGuild(guildId)?.roles?.find((r: Role) => r.id === roleId);
            const color = role && hex(role);
            if (color) copyColor(color);
        },
        GUILD_MEMBER_LIST_UPDATE({ guild_id, ops }: { guild_id: string; ops: { item?: { member?: Member; }; items?: { member?: Member; }[]; }[]; }) {
            if (!settings.store.bothStyles) return;
            for (const op of ops ?? []) {
                remember(guild_id, op.item?.member);
                for (const item of op.items ?? []) remember(guild_id, item.member);
            }
        },
        GUILD_MEMBER_UPDATE(member: Member & { guild_id: string; }) {
            if (!settings.store.bothStyles) return;
            remember(member.guild_id, member);
            refreshMemberListDecorators(member.user?.id ?? member.user_id);
        },
        READY() {
            members.clear();
        },
    },

    stop() {
        members.clear();
    },
});
