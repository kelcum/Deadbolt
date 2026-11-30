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
    extraWords: {
        type: OptionType.STRING,
        description: "More words or phrases that mean you meant to attach something, separated by commas.",
        default: ""
    }
});

const FILE = "(?:file|files|screenshot|screenshots|screen ?shot|pic|pics|picture|pictures|image|images|photo|photos|video|clip|log|logs|pdf|document|doc|zip)";
const ENGLISH = new RegExp(`\\b(?:attached|attaching|attachment|attachments|i(?:'ve| have)? attach|(?:here(?:'s| is| are)|see|check|sending|sent you|look at) (?:the |my |this |these |a |an )?${FILE}|${FILE} (?:below|attached|above))\\b`, "i");
const POLISH = /załącz|w załączniku|zrzut(?: ekranu)? poniżej|(?:wysyłam|przesyłam|daję|łap) (?:ci )?(?:plik|zrzut|screen|zdjęcie|fotkę|logi?)/i;
const CONFIRM_WINDOW_MS = 15_000;

let armed: { key: string; until: number; } | null = null;

function talksAboutFile(content: string) {
    const text = content.replace(/```[\s\S]*?```|`[^`]*`/g, " ");
    if (/https?:\/\//i.test(text)) return false;
    if (ENGLISH.test(text) || POLISH.test(text)) return true;
    const lower = text.toLowerCase();
    return settings.store.extraWords.split(",").map(w => w.trim().toLowerCase()).some(w => w && lower.includes(w));
}

export default definePlugin({
    name: "ForgotAttachment",
    description: "Stops a message that talks about an attached file or screenshot when nothing is attached. Press send again to send it anyway.",
    tags: ["Chat", "Utility"],
    authors: [Devs.K3],
    settings,

    onBeforeMessageSend(channelId, { content }, options) {
        if (options.uploads?.length || options.stickers?.length || options.stickerIds?.length || !talksAboutFile(content)) return;

        const key = `${channelId}:${content}`;
        if (armed?.key === key && armed.until > Date.now()) {
            armed = null;
            return;
        }
        armed = { key, until: Date.now() + CONFIRM_WINDOW_MS };

        Alerts.show({
            title: "Forgot your file?",
            body: "Your message mentions an attachment, but nothing is attached. Add the file first, or press send again within 15 seconds to send it as it is.",
            confirmText: "Got it"
        });
        return { cancel: true };
    },

    stop() {
        armed = null;
    }
});
