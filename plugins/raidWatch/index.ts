import { showNotification } from "@api/Notifications";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, PermissionStore } from "@api/Stores";
import { DeadboltDevs, PermissionsBits } from "@utils/constants";
import { openChannel } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    joins: {
        type: OptionType.SLIDER,
        description: "Alert when this many people join one server within a minute.",
        markers: [5, 10, 15, 20, 30, 50],
        default: 10,
        stickToMarkers: true,
    },
    modOnly: {
        type: OptionType.BOOLEAN,
        description: "Only watch servers where you can kick or ban members.",
        default: true,
    }
});

const joins = new Map<string, Map<string, number>>();
const alerted = new Map<string, number>();

function track(guildId: string | undefined, userId: string) {
    if (!guildId) return;
    const guild = GuildStore.getGuild(guildId);
    if (!guild) return;
    if (settings.store.modOnly && !PermissionStore.can(PermissionsBits.KICK_MEMBERS, guild) && !PermissionStore.can(PermissionsBits.BAN_MEMBERS, guild)) return;

    const now = Date.now();
    let recent = joins.get(guildId);
    if (!recent) joins.set(guildId, recent = new Map());
    recent.set(userId, now);
    for (const [id, at] of recent) if (now - at > 60_000) recent.delete(id);

    if (recent.size < settings.store.joins || now - (alerted.get(guildId) ?? 0) < 600_000) return;
    alerted.set(guildId, now);
    showNotification({
        title: `Possible raid in ${guild.name}`,
        body: `${recent.size} people joined in the last minute.`,
        icon: guild.icon ? `https://cdn.discordapp.com/icons/${guild.id}/${guild.icon}.png?size=64` : undefined,
        permanent: true,
        onClick() {
            const channel = ChannelStore.getChannels(guildId).find(c => c.type === 0);
            if (channel) openChannel?.(channel.id, guildId);
        },
    });
}

definePlugin({
    name: "RaidWatch",
    description: "Warns you when a burst of people joins a server you moderate, so you can lock it down quickly.",
    tags: ["Servers", "Notifications"],
    authors: [DeadboltDevs.K3],
    settings,

    gateway: {
        GUILD_MEMBER_ADD({ guild_id, user }: { guild_id: string; user: { id: string; }; }) {
            track(guild_id, user.id);
        },
        MESSAGE_CREATE({ guild_id, type, author }: { guild_id?: string; type: number; author: { id: string; }; }) {
            if (type === 7) track(guild_id, author.id);
        }
    },

    stop() {
        joins.clear();
        alerted.clear();
    }
});
