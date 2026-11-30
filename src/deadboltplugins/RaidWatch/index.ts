/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { showNotification } from "@api/Notifications";
import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";
import { GuildStore, IconUtils, NavigationRouter, PermissionsBits, PermissionStore } from "@webpack/common";

const settings = definePluginSettings({
    joins: {
        type: OptionType.SLIDER,
        description: "Alert when this many people join one server within a minute.",
        markers: [5, 10, 15, 20, 30, 50],
        default: 10,
        stickToMarkers: true
    },
    modOnly: {
        type: OptionType.BOOLEAN,
        description: "Only watch servers where you can kick or ban members.",
        default: true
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
        icon: IconUtils.getGuildIconURL({ id: guild.id, icon: guild.icon, size: 64 }) ?? undefined,
        permanent: true,
        onClick: () => NavigationRouter.transitionToGuild(guild.id)
    });
}

export default definePlugin({
    name: "RaidWatch",
    description: "Warns you when a burst of people joins a server you moderate, so you can lock it down quickly.",
    tags: ["Servers", "Notifications"],
    authors: [Devs.K3],
    settings,

    flux: {
        GUILD_MEMBER_ADD({ guildId, user }: { guildId: string; user: { id: string; }; }) {
            track(guildId, user.id);
        },
        MESSAGE_CREATE({ guildId, message }: { guildId?: string; message: { type: number; author: { id: string; }; }; }) {
            if (message.type === 7) track(guildId, message.author.id);
        }
    },

    stop() {
        joins.clear();
        alerted.clear();
    }
});
