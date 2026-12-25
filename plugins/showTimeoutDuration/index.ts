import { refreshMessageDecorations } from "@api/MessageDecorations";
import { definePluginSettings } from "@api/Settings";
import { GuildStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const DisplayStyle = {
    Tooltip: "tooltip",
    Inline: "ssalggnikool",
} as const;

const settings = definePluginSettings({
    displayStyle: {
        description: "How to display the timeout duration",
        type: OptionType.SELECT,
        onChange: () => refreshMessageDecorations(),
        options: [
            { label: "In the Tooltip", value: DisplayStyle.Tooltip },
            { label: "Next to the timeout icon", value: DisplayStyle.Inline, default: true },
        ],
    },
});

const timeouts = new Map<string, number>();
const timers = new Map<string, number>();

function recordMember(guildId: string, m: Record<string, any>): void {
    const uid = m?.user?.id ?? m?.user_id;
    if (!uid || !("communication_disabled_until" in m)) return;
    const key = `${guildId}:${uid}`;
    const until = Date.parse(m.communication_disabled_until) || 0;
    const old = timeouts.get(key);
    if (old === until) return;
    if (timeouts.size >= 4096) timeouts.delete(timeouts.keys().next().value!);
    timeouts.set(key, until);
    if (old || until > Date.now()) refreshMessageDecorations(uid);
}

function hydrateFromStores(): void {
    for (const g of GuildStore.getGuilds()) {
        if (typeof g?.id === "string" && Array.isArray(g.members)) {
            for (const m of g.members) recordMember(g.id, m);
        }
    }
}

function formatRemaining(ms: number): string {
    const sec = Math.max(1, Math.floor(ms / 1000));
    const d = Math.floor(sec / 86400);
    const h = Math.floor((sec % 86400) / 3600);
    const m = Math.floor((sec % 3600) / 60);
    const s = sec % 60;
    if (d > 0) return `${d}d ${h}h`;
    if (h > 0) return `${h}h ${m}m`;
    if (m > 0) return `${m}m ${s}s`;
    return `${s}s`;
}

definePlugin({
    name: "ShowTimeoutDuration",
    description: "Shows how much longer a user's timeout will last, either in the timeout icon tooltip or next to it",
    authors: [Devs.Ven, Devs.Sqaaakoi],
    isVencord: true,
    tags: ["Servers", "Utility"],
    settings,

    start() {
        hydrateFromStores();
    },

    stop() {
        for (const timer of timers.values()) clearTimeout(timer);
        timers.clear();
        timeouts.clear();
    },

    renderMessageDecoration({ message, channel }) {
        const user = message.author?.id;
        const guild = message.guild_id ?? channel?.guild_id;
        if (!user || !guild) return null;
        const until = timeouts.get(`${guild}:${user}`) ?? Date.parse(message.member?.communication_disabled_until);
        const remaining = until - Date.now();
        if (!(remaining > 0)) return null;
        if (!timers.has(user)) {
            timers.set(user, setTimeout(() => {
                timers.delete(user);
                refreshMessageDecorations(user);
            }, Math.min(remaining, 1000)));
        }
        const text = `${formatRemaining(remaining)} timeout remaining`;
        const icon = { type: "icon", icon: "icons/Clock.svg", size: 16, color: "danger", tooltip: text } as const;
        if (settings.store.displayStyle === DisplayStyle.Tooltip) return icon;
        return {
            type: "row", align: "center", gap: 4,
            children: [icon, { type: "text", text, color: "danger", size: 12 }],
        };
    },

    gateway: {
        READY(data: { guilds?: Record<string, any>[]; }) {
            if (!Array.isArray(data?.guilds)) return;
            for (const g of data.guilds) {
                if (typeof g?.id === "string" && Array.isArray(g.members)) {
                    for (const m of g.members) recordMember(g.id, m);
                }
            }
        },
        GUILD_CREATE(g: Record<string, any>) {
            if (typeof g?.id === "string" && Array.isArray(g.members)) {
                for (const m of g.members) recordMember(g.id, m);
            }
        },
        GUILD_MEMBER_ADD(m: Record<string, any>) {
            if (typeof m?.guild_id === "string") recordMember(m.guild_id, m);
        },
        GUILD_MEMBER_UPDATE(m: Record<string, any>) {
            if (typeof m?.guild_id === "string") recordMember(m.guild_id, m);
        },
        GUILD_MEMBER_REMOVE(m: Record<string, any>) {
            const guildId = typeof m?.guild_id === "string" ? m.guild_id : "";
            const uid = m?.user?.id ?? m?.user_id;
            if (guildId && uid) recordMember(guildId, { user_id: uid, communication_disabled_until: null });
        },
        GUILD_DELETE(g: Record<string, any>) {
            const guildId = typeof g?.id === "string" ? g.id : "";
            if (!guildId) return;
            const prefix = `${guildId}:`;
            for (const key of timeouts.keys()) {
                if (key.startsWith(prefix)) timeouts.delete(key);
            }
        },
        GUILD_MEMBERS_CHUNK(data: Record<string, any>) {
            if (typeof data?.guild_id === "string" && Array.isArray(data.members)) {
                for (const m of data.members) recordMember(data.guild_id, m);
            }
        },
        GUILD_MEMBER_LIST_UPDATE(data: Record<string, any>) {
            const guildId = typeof data?.guild_id === "string" ? data.guild_id : "";
            if (!guildId || !Array.isArray(data?.ops)) return;
            for (const op of data.ops) {
                if (op?.item?.member) recordMember(guildId, op.item.member);
                if (Array.isArray(op?.items)) {
                    for (const item of op.items) {
                        if (item?.member) recordMember(guildId, item.member);
                    }
                }
            }
        },
    },
});
