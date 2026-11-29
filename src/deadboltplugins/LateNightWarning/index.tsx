/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { definePluginSettings } from "@api/Settings";
import { resolveUserTimezone } from "@equicordplugins/timezones";
import { Devs } from "@utils/constants";
import { getUniqueUsername } from "@utils/discord";
import definePlugin, { OptionType } from "@utils/types";
import { Alerts, ChannelStore, UserStore } from "@webpack/common";

const CONFIRM_WINDOW_MS = 15_000;
const QUIET_FOR_MS = 60 * 60_000;

const settings = definePluginSettings({
    startHour: {
        type: OptionType.SLIDER,
        description: "Their local hour when the night starts.",
        markers: [18, 19, 20, 21, 22, 23],
        default: 23,
        stickToMarkers: true
    },
    endHour: {
        type: OptionType.SLIDER,
        description: "Their local hour when the night ends.",
        markers: [4, 5, 6, 7, 8, 9, 10],
        default: 7,
        stickToMarkers: true
    }
});

const armed = new Map<string, number>();
const allowed = new Map<string, number>();

function localTime(timeZone: string) {
    const now = new Date();
    const hour = Number(new Intl.DateTimeFormat("en-US", { hour: "numeric", hourCycle: "h23", timeZone }).format(now));
    const label = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit", timeZone }).format(now);
    return { hour, label };
}

function isNight(hour: number) {
    return hour >= settings.store.startHour || hour < settings.store.endHour;
}

export default definePlugin({
    name: "LateNightWarning",
    description: "Asks before you DM someone whose local time is the middle of the night. Uses the time zones you set with the Timezones plugin.",
    tags: ["Chat", "Friends"],
    authors: [Devs.K3],
    dependencies: ["Timezones"],
    settings,

    onBeforeMessageSend(channelId) {
        const channel = ChannelStore.getChannel(channelId);
        if (!channel?.isDM()) return;
        const userId = channel.getRecipientId();
        const timeZone = userId && resolveUserTimezone(userId);
        if (!userId || !timeZone || (allowed.get(channelId) ?? 0) > Date.now()) return;

        const { hour, label } = localTime(timeZone);
        if (!isNight(hour)) return;

        if ((armed.get(channelId) ?? 0) > Date.now()) {
            armed.delete(channelId);
            allowed.set(channelId, Date.now() + QUIET_FOR_MS);
            return;
        }
        armed.set(channelId, Date.now() + CONFIRM_WINDOW_MS);

        const user = UserStore.getUser(userId);
        Alerts.show({
            title: "It's late for them",
            body: `It's ${label} for ${user ? getUniqueUsername(user) : "them"}. If you still want to send it, press send again within 15 seconds. You won't be asked again in this chat for an hour.`,
            confirmText: "Got it"
        });

        return { cancel: true };
    }
});
