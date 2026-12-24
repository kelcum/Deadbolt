import { showNotification } from "@api/Notifications";
import { isPluginEnabled } from "@api/PluginManager";
import { definePluginSettings, PlainSettings } from "@api/Settings";
import { ChannelStore, GuildStore, RelationshipStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openChannel } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

import { isQuietNow } from "../shared/quietHours";

const BUSY_WINDOW_MS = 60_000;
const BLOCKED = 2;
const SUPPRESS_NOTIFICATIONS = 1 << 12;

const settings = definePluginSettings({
    busyAfter: {
        type: OptionType.SLIDER,
        description: "A channel counts as busy after this many notifications in one minute.",
        markers: [2, 3, 4, 5, 8, 10],
        default: 3,
        stickToMarkers: true,
    },
    intervalMinutes: {
        type: OptionType.SLIDER,
        description: "How often to send the summary, in minutes.",
        markers: [1, 2, 5, 10, 15, 30],
        default: 5,
        stickToMarkers: true,
    },
});

const others = new Set<string>();
const recent = new Map<string, number[]>();
const pending = new Map<string, number>();
let timer: ReturnType<typeof setTimeout> | undefined;

const plural = (count: number, word: string) => `${count} ${word}${count === 1 ? "" : "s"}`;
const recentTimes = (channelId: string) => (recent.get(channelId) ?? []).filter(t => Date.now() - t < BUSY_WINDOW_MS);

function isQuiet() {
    if (!isPluginEnabled("QuietHours")) return false;
    const { start = "23:00", end = "07:00" } = PlainSettings.plugins.QuietHours as { start?: string; end?: string; };
    return isQuietNow(start, end);
}

function clear() {
    clearTimeout(timer);
    timer = undefined;
    others.clear();
    recent.clear();
    pending.clear();
}

function flush() {
    timer = undefined;
    if (isQuiet()) return void pending.clear();
    const rows = [...pending].sort((a, b) => b[1] - a[1]);
    pending.clear();
    const total = rows.reduce((n, [, c]) => n + c, 0);
    const label = ([id, count]: [string, number]) => {
        const channel = ChannelStore.getChannel(id);
        const guild = channel?.guild_id ? GuildStore.getGuild(channel.guild_id) : null;
        return `#${channel?.name ?? "unknown"}${guild ? ` (${guild.name})` : ""}: ${count}`;
    };
    showNotification({
        title: `${plural(total, "message")} in busy channels`,
        body: rows.slice(0, 5).map(label).join("\n") + (rows.length > 5 ? `\nand ${plural(rows.length - 5, "more channel")}` : ""),
        onClick: () => openChannel?.(rows[0][0], ChannelStore.getChannel(rows[0][0])?.guild_id),
    });
}

definePlugin({
    name: "NotificationDigest",
    description: "When a channel gets busy, its notifications are held back and bundled into one summary every few minutes. Mentions and DMs still come through right away.",
    tags: ["Notifications"],
    authors: [DeadboltDevs.K3],
    settings,

    gatewayBefore: {
        MESSAGE_CREATE(message: Record<string, any>) {
            const me = UserStore.getCurrentUser()?.id;
            const flags: number = message.flags ?? 0;
            if (!me || message.author?.id === me || flags & SUPPRESS_NOTIFICATIONS || isQuiet() || RelationshipStore.getRelationship(message.author?.id)?.type === BLOCKED) return;
            const guildId = message.guild_id ?? ChannelStore.getChannel(message.channel_id)?.guild_id;
            if (!guildId || message.mention_everyone || message.mention_roles?.length || message.mentions?.some((u: any) => u.id === me)) return;

            if (!pending.has(message.channel_id) && recentTimes(message.channel_id).length < settings.store.busyAfter) {
                others.add(message.id);
                if (others.size > 200) others.delete(others.values().next().value!);
                return;
            }
            recent.set(message.channel_id, [...recentTimes(message.channel_id), Date.now()]);
            pending.set(message.channel_id, (pending.get(message.channel_id) ?? 0) + 1);
            timer ??= setTimeout(flush, settings.store.intervalMinutes * 60_000);
            return { ...message, flags: flags | SUPPRESS_NOTIFICATIONS };
        },
    },

    gateway: {
        READY: clear,
        "equicord:notification"({ channelId, messageId }: Equicord.MessageNotification) {
            if (others.delete(messageId)) recent.set(channelId, [...recentTimes(channelId), Date.now()]);
        },
    },

    stop: clear,
});
