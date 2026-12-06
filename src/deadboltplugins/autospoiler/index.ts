/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 dxcoy
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { ApplicationCommandInputType, sendBotMessage } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { addMessagePreSendListener, removeMessagePreSendListener } from "@api/MessageEvents";
import { definePluginSettings } from "@api/Settings";
import definePlugin, { OptionType } from "@utils/types";

const STORE_KEY = "Deadbolt_AutoSpoiler_Channels";
const PREFIX = "SPOILER_";

const settings = definePluginSettings({
    everywhere: {
        type: OptionType.BOOLEAN,
        description: "Mark attachments as spoilers in every chat, not just the ones you turned on.",
        default: false
    },
    fileTypes: {
        type: OptionType.SELECT,
        description: "Which attachments get hidden.",
        options: [
            { label: "Everything", value: "all", default: true },
            { label: "Images and videos only", value: "media" },
            { label: "Images only", value: "images" }
        ]
    }
});

interface UploadLike {
    filename: string;
    isImage: boolean;
    isVideo: boolean;
}

let enabled: string[] = [];

function shouldHide(upload: UploadLike) {
    switch (settings.store.fileTypes) {
        case "images": return upload.isImage;
        case "media": return upload.isImage || upload.isVideo;
        default: return true;
    }
}

const listener = (channelId: string, _message: unknown, options: { uploads?: UploadLike[]; }) => {
    if (!settings.store.everywhere && !enabled.includes(channelId)) return;

    for (const upload of options.uploads ?? []) {
        if (!shouldHide(upload) || upload.filename.startsWith(PREFIX)) continue;
        upload.filename = `${PREFIX}${upload.filename}`;
    }
};

export default definePlugin({
    name: "Auto spoiler",
    description: "Automatically hides attachments behind a spoiler in the chats you choose. Made by dxcoy.",
    authors: [{ name: "dxcoy", id: 720465317226086413n }],
    tags: ["Chat", "Privacy"],
    dependencies: ["CommandsAPI", "MessageEventsAPI"],
    settings,
    commands: [
        {
            name: "autospoiler",
            description: "Turn automatic spoilers on or off for the chat you're in.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                const { id } = ctx.channel;
                const wasOn = enabled.includes(id);
                enabled = wasOn ? enabled.filter(x => x !== id) : [...enabled, id];
                await DataStore.set(STORE_KEY, enabled);
                sendBotMessage(ctx.channel.id, {
                    content: wasOn
                        ? "Auto spoiler is **off** in this chat."
                        : "Auto spoiler is **on** in this chat. Files you send here will be hidden behind a spoiler."
                });
            }
        },
        {
            name: "autospoilerlist",
            description: "Show the chats where auto spoiler is on.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            execute(_, ctx) {
                const prefix = settings.store.everywhere ? "Auto spoiler is on **everywhere**.\n" : "";
                sendBotMessage(ctx.channel.id, {
                    content: prefix + (enabled.length ? `Turned on in: ${enabled.map(id => `<#${id}>`).join(", ")}` : "No chats have it turned on.")
                });
            }
        }
    ],

    async start() {
        enabled = (await DataStore.get<string[]>(STORE_KEY)) ?? [];
        addMessagePreSendListener(listener);
    },

    stop() {
        removeMessagePreSendListener(listener);
    }
});
