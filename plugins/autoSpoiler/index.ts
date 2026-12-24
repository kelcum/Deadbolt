import { ApplicationCommandInputType, sendBotMessage } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { definePluginSettings, migratePluginSettings } from "@api/Settings";
import { DeadboltDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const STORE_KEY = "Deadbolt_AutoSpoiler_Channels";
const PREFIX = "SPOILER_";

migratePluginSettings("AutoSpoiler", "Auto spoiler");

const settings = definePluginSettings({
    everywhere: {
        type: OptionType.BOOLEAN,
        description: "Mark attachments as spoilers in every chat, not just the ones you turned on.",
        default: false,
    },
    fileTypes: {
        type: OptionType.SELECT,
        description: "Which attachments get hidden.",
        options: [
            { label: "Everything", value: "all", default: true },
            { label: "Images and videos only", value: "media" },
            { label: "Images only", value: "images" },
        ]
    },
});

const IMAGE = /\.(?:png|jpe?g|gif|webp|avif|bmp)$/i;
const VIDEO = /\.(?:mp4|mov|webm|mkv|avi)$/i;

let enabled: string[] = [];

function shouldHide(filename: string) {
    switch (settings.store.fileTypes) {
        case "images": return IMAGE.test(filename);
        case "media": return IMAGE.test(filename) || VIDEO.test(filename);
        default: return true;
    }
}

definePlugin({
    name: "AutoSpoiler",
    description: "Automatically hides attachments behind a spoiler in the chats you choose. Made by dxcoy.",
    authors: [DeadboltDevs.dxcoy],
    tags: ["Chat", "Privacy"],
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
                        : "Auto spoiler is **on** in this chat. Files you send here will be hidden behind a spoiler.",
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
                    content: prefix + (enabled.length ? `Turned on in: ${enabled.map(id => `<#${id}>`).join(", ")}` : "No chats have it turned on."),
                });
            }
        },
    ],

    onBeforeRestRequest(request) {
        const channelId = /^\/channels\/(\d+)\/messages(?:\?|$)/.exec(request.url)?.[1];
        const attachments: { filename: string; }[] | undefined = request.body?.attachments;
        if (request.method !== "POST" || !channelId || !attachments) return;
        if (!settings.store.everywhere && !enabled.includes(channelId)) return;

        for (const attachment of attachments) {
            if (shouldHide(attachment.filename) && !attachment.filename.startsWith(PREFIX)) attachment.filename = PREFIX + attachment.filename;
        }
    },

    async start() {
        enabled = (await DataStore.get<string[]>(STORE_KEY)) ?? [];
    },
});
