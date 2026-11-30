/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";
import { Alerts } from "@webpack/common";

const settings = definePluginSettings({
    minLetters: {
        type: OptionType.SLIDER,
        description: "Only check messages with at least this many letters, so short shouts like OK or LOL pass.",
        markers: [8, 12, 16, 24, 32],
        default: 16
    },
    exclamations: {
        type: OptionType.BOOLEAN,
        description: "Also ask when a message has four or more exclamation marks in a row.",
        default: true
    }
});

const CONFIRM_WINDOW_MS = 15_000;
const STRIP = /```[\s\S]*?```|`[^`\n]*`|<a?:\w+:\d+>|<[@#][!&]?\d+>|<t:\d+(?::\w)?>|https?:\/\/\S+|:\w+:/g;

let armed: { key: string; until: number; } | null = null;

function reason(content: string) {
    const text = content.replace(STRIP, " ");
    const letters = text.match(/\p{L}/gu) ?? [];
    const upper = letters.filter(c => c !== c.toLowerCase()).length;
    if (letters.length >= settings.store.minLetters && upper / letters.length >= 0.8) return "It's almost all capital letters, which usually reads as shouting.";
    if (settings.store.exclamations && /!{4,}/.test(text)) return "It has a lot of exclamation marks in a row.";
    return null;
}

export default definePlugin({
    name: "ShoutGuard",
    description: "Asks before you send a message in all caps or with a pile of exclamation marks. Press send again to send it anyway.",
    tags: ["Chat"],
    authors: [Devs.K3],
    settings,

    onBeforeMessageSend(channelId, { content }) {
        const why = reason(content);
        if (!why) return;

        const key = `${channelId}:${content}`;
        if (armed?.key === key && armed.until > Date.now()) {
            armed = null;
            return;
        }
        armed = { key, until: Date.now() + CONFIRM_WINDOW_MS };

        Alerts.show({
            title: "Take a breath?",
            body: `${why} If that's what you meant, press send again within 15 seconds.`,
            confirmText: "Got it"
        });
        return { cancel: true };
    },

    stop() {
        armed = null;
    }
});
