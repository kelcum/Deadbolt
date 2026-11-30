/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";
import { saveFile } from "@utils/web";
import type { Message } from "@vencord/discord-types";
import { ChannelStore, GuildStore, Menu, moment } from "@webpack/common";

const settings = definePluginSettings({
    durationMinutes: {
        type: OptionType.SLIDER,
        description: "How long the calendar entry lasts, in minutes.",
        markers: [15, 30, 60, 90, 120, 180],
        default: 60
    }
});

function stamps(content: string) {
    return [...new Set([...content.matchAll(/<t:(-?\d{1,13})(?::[tTdDfFRsS])?>/g)].map(m => Number(m[1]) * 1000))];
}

function icsDate(ms: number) {
    return new Date(ms).toISOString().replace(/[-:]/g, "").replace(/\.\d{3}/, "");
}

function escape(text: string) {
    return text.replace(/\\/g, "\\\\").replace(/;/g, ";").replace(/,/g, "\\,").replace(/\r?\n/g, "\\n");
}

function titleOf(message: Message) {
    const line = message.content.replace(/<t:-?\d+(?::\w)?>/g, "").replace(/<a?:(\w+):\d+>/g, ":$1:").replace(/[*_~`>|#]/g, "").split("\n").map(l => l.trim()).find(Boolean);
    return (line ?? "Discord event").slice(0, 80);
}

function download(message: Message, start: number) {
    const channel = ChannelStore.getChannel(message.channel_id);
    const guild = channel?.guild_id ? GuildStore.getGuild(channel.guild_id) : null;
    const link = `https://discord.com/channels/${channel?.guild_id ?? "@me"}/${message.channel_id}/${message.id}`;
    const where = guild ? `#${channel.name} in ${guild.name}` : "Discord";
    const ics = [
        "BEGIN:VCALENDAR",
        "VERSION:2.0",
        "PRODID:-//Deadbolt//TimestampToCalendar//EN",
        "BEGIN:VEVENT",
        `UID:${message.id}-${start}@deadbolt`,
        `DTSTAMP:${icsDate(Date.now())}`,
        `DTSTART:${icsDate(start)}`,
        `DTEND:${icsDate(start + settings.store.durationMinutes * 60_000)}`,
        `SUMMARY:${escape(titleOf(message))}`,
        `DESCRIPTION:${escape(`${message.content}\n\n${link}`)}`,
        `LOCATION:${escape(where)}`,
        `URL:${link}`,
        "END:VEVENT",
        "END:VCALENDAR"
    ].join("\r\n");
    saveFile(new File([ics], `${titleOf(message).replace(/[^\w -]+/g, "").trim() || "event"}.ics`, { type: "text/calendar" }));
}

const messageMenu: NavContextMenuPatchCallback = (children, { message }: { message?: Message; }) => {
    const found = message?.content ? stamps(message.content) : [];
    if (!message || !found.length) return;

    children.push(found.length === 1
        ? <Menu.MenuItem id="vc-ts-calendar" label="Add to Calendar" action={() => download(message, found[0])} />
        : (
            <Menu.MenuItem id="vc-ts-calendar" label="Add to Calendar">
                {found.map(ms => <Menu.MenuItem key={ms} id={`vc-ts-calendar-${ms}`} label={moment(ms).format("LLL")} action={() => download(message, ms)} />)}
            </Menu.MenuItem>
        ));
};

export default definePlugin({
    name: "TimestampToCalendar",
    description: "Right click a message with a Discord timestamp in it and pick Add to Calendar to save it as a calendar file.",
    tags: ["Chat", "Utility"],
    authors: [Devs.K3],
    settings,

    contextMenus: {
        "message": messageMenu
    }
});
