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
import { ChannelStore, showToast, UserStore } from "@webpack/common";

const HOURS = Array.from({ length: 24 }, (_, h) => h);

const settings = definePluginSettings({
    startHour: {
        type: OptionType.SELECT,
        description: "Night starts at this hour of their day.",
        options: HOURS.map(h => ({ label: `${h}:00`, value: h, default: h === 23 }))
    },
    endHour: {
        type: OptionType.SELECT,
        description: "Night ends at this hour of their day.",
        options: HOURS.map(h => ({ label: `${h}:00`, value: h, default: h === 8 }))
    },
    toast: {
        type: OptionType.BOOLEAN,
        description: "Show a short note when a message went out silently.",
        default: true
    }
});

function theirTime(timeZone: string) {
    const now = new Date();
    const hour = Number(new Intl.DateTimeFormat("en-US", { hour: "numeric", hourCycle: "h23", timeZone }).format(now));
    const label = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit", timeZone }).format(now);
    return { hour, label };
}

function isNight(hour: number) {
    const { startHour, endHour } = settings.store;
    return startHour > endHour ? hour >= startHour || hour < endHour : hour >= startHour && hour < endHour;
}

export default definePlugin({
    name: "SilentAtNight",
    description: "Sends your DMs as @silent when it's night for the other person, so you don't wake them up. Uses the time zones you set with the Timezones plugin.",
    tags: ["Chat", "Friends"],
    authors: [Devs.K3],
    dependencies: ["Timezones"],
    settings,

    onBeforeMessageSend(channelId, message) {
        const channel = ChannelStore.getChannel(channelId);
        if (!channel?.isDM() || /^@silent(\s|$)/.test(message.content)) return;
        const userId = channel.getRecipientId();
        const timeZone = userId && resolveUserTimezone(userId);
        if (!userId || !timeZone) return;

        const { hour, label } = theirTime(timeZone);
        if (!isNight(hour)) return;
        message.content = `@silent ${message.content}`;

        if (!settings.store.toast) return;
        const user = UserStore.getUser(userId);
        showToast({ text: `Sent silently. It's ${label} for ${user ? getUniqueUsername(user) : "them"}.`, variant: "default" });
    }
});
