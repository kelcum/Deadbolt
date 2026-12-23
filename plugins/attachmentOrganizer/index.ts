import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { ChannelStore, MessageStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

interface Bookmark { id: string; link: string; names: string[]; }

const messageMenu: Equicord.NavContextMenuPatchCallback = (children, { channelId, messageId }) => {
    const userId = UserStore.getCurrentUser()?.id;
    const channel = channelId ? ChannelStore.getChannel(channelId) : undefined;
    const message = channelId && messageId ? MessageStore.getMessage(channelId, messageId) : undefined;
    if (!userId || !channel || !message?.attachments?.length) return;
    const entry: Bookmark = {
        id: message.id,
        link: "https://discord.com/channels/" + (channel.guild_id || "@me") + "/" + channel.id + "/" + message.id,
        names: message.attachments.slice(0, 10).map((attachment: { filename: string; }) => attachment.filename.slice(0, 100)),
    };
    children.push({
        id: "deadbolt-attachment-bookmark",
        label: "Bookmark Attachments",
        async onClick() {
            try {
                let saved = false;
                await DataStore.update<Bookmark[]>("zot:AttachmentOrganizer:" + userId, old => {
                    const entries = old ?? [];
                    if (entries.length >= 100 && !entries.some(e => e.id === entry.id)) return entries;
                    saved = true;
                    return [entry, ...entries.filter(e => e.id !== entry.id)];
                });
                showToast?.(saved ? "Attachment bookmark saved." : "Attachment bookmark limit reached.");
            } catch {
                showToast?.("Could not save attachment bookmark.", "critical");
            }
        },
    });
};

definePlugin({
    name: "AttachmentOrganizer",
    description: "Bookmark messages containing attachments and search their filenames without downloading or storing files.",
    authors: [DeadboltDevs.Zot],
    tags: ["Media", "Organisation"],
    contextMenus: { message: messageMenu },
    commands: [{
        name: "dbattachments",
        description: "Search or remove your attachment bookmarks.",
        inputType: ApplicationCommandInputType.BUILT_IN,
        options: [
            { name: "action", description: "Choose an action.", type: ApplicationCommandOptionType.STRING, required: true, choices: [{ name: "list", label: "list", value: "list" }, { name: "remove", label: "remove", value: "remove" }] },
            { name: "query", description: "Filename filter or message ID.", type: ApplicationCommandOptionType.STRING },
            { name: "page", description: "List page.", type: ApplicationCommandOptionType.INTEGER },
        ],
        async execute(opts, ctx) {
            const userId = UserStore.getCurrentUser()?.id;
            const reply = (content: string) => { if (UserStore.getCurrentUser()?.id === userId) sendBotMessage(ctx.channel.id, { content }); };
            if (!userId) return;
            const key = "zot:AttachmentOrganizer:" + userId;
            const query = findOption(opts, "query", "").trim();
            if (findOption<string>(opts, "action", "list") === "remove") {
                if (!/^\d{17,20}$/.test(query)) return reply("Enter the message ID shown with a bookmark.");
                await DataStore.update<Bookmark[]>(key, old => (old ?? []).filter(e => e.id !== query));
                return reply("Attachment bookmark removed if present.");
            }
            const entries = (await DataStore.get<Bookmark[]>(key) ?? []).filter(e => !query || e.names.some(n => n.toLowerCase().includes(query.toLowerCase())) || e.id === query);
            const page = Math.max(1, Math.trunc(Number(findOption(opts, "page", 1))) || 1);
            const lines = entries.slice((page - 1) * 5, page * 5).map(e => e.names.join(", ").slice(0, 200) + "\n" + e.link + "\nID: " + e.id);
            return reply(lines.length ? lines.join("\n\n") : "No attachment bookmarks on this page.");
        }
    }],
});
