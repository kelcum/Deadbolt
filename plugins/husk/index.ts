import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, RestAPI, native } = equicord;

const settings = definePluginSettings({
    findInServer: {
        description: "Attempt to find emoji of same name in server before using ID in settings (useful if no nitro)",
        type: OptionType.BOOLEAN,
        default: true,
    },
    emojiName: {
        description: "Emoji name (default (from Vencord Server): husk)",
        type: OptionType.STRING,
        default: "husk",
    },
    emojiID: {
        description: "Emoji ID (default (from Vencord Server): 1026532993923293184)",
        type: OptionType.STRING,
        default: "1026532993923293184",
    },
});

function resolveHuskEmoji(channelId: string): { name: string; id: string; } {
    const wantedName = (settings.store.emojiName || "husk").trim();
    const fallbackId = String(settings.store.emojiID ?? "1026532993923293184").trim();
    if (settings.store.findInServer) {
        const guildId = stores.channel(channelId)?.guild_id;
        const guild = guildId ? stores.guild(guildId) : undefined;
        const emojis: any[] = Array.isArray(guild?.emojis) ? guild.emojis : [];
        const exact = emojis.find(e => e?.name === wantedName && e.id);
        if (exact) return { name: String(exact.name), id: String(exact.id) };
        const ci = emojis.find(e => typeof e?.name === "string" && e.name.toLowerCase() === wantedName.toLowerCase() && e.id);
        if (ci) return { name: String(ci.name), id: String(ci.id) };
    }
    return { name: wantedName, id: fallbackId };
}

function encodeReaction(emoji: { name: string; id: string; }): string {
    return encodeURIComponent(emoji.id ? `${emoji.name}:${emoji.id}` : emoji.name);
}

let active = false;
let removePopover: (() => void) | null = null;

definePlugin({
    name: "Husk",
    description: "Adds Husk button (check settings to change used emoji)",
    tags: ["Emotes", "Fun"],
    authors: [{ name: "nin0dev", id: "1395533040914141235" }],
    settings,

    start() {
        active = true;
        removePopover = ui.messagePopover.add("husk-react", {
            icon: "icons/EmojiFaceWithCrossedOutEyes.svg",
            tooltip: "Husk",
            label: "Husk",
            async onClick(event) {
                const channelId = event.channelId || "";
                const msg = await getContextMessage(event);
                if (!active) return;
                const msgId = msg?.id;
                if (!channelId || !msgId) {
                    native.showToast?.("Husk: no message in context", "warning");
                    return;
                }
                const emoji = resolveHuskEmoji(channelId);
                const encoded = encodeReaction(emoji);
                void RestAPI.put(`/channels/${channelId}/messages/${msgId}/reactions/${encoded}/@me`)
                    .then(() => { if (active) native.showToast?.(`Reacted with :${emoji.name}:`, "success"); })
                    .catch(() => { if (active) native.showToast?.("Husk: failed to add reaction", "danger"); });
            },
        });
    },

    stop() {
        active = false;
        removePopover?.();
        removePopover = null;
    },

    commands: [
        {
            name: "husk",
            description: "React to a message (or latest message in this channel) with the configured Husk emoji",
            usage: "/husk [messageId]",
            execute(ctx) {
                const msgId = ctx.args[0] || stores.messages(ctx.channelId, 1)[0]?.id;
                if (!msgId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /husk <messageId>");
                    return { cancel: true };
                }
                const emoji = resolveHuskEmoji(ctx.channelId);
                const encoded = encodeReaction(emoji);
                void RestAPI.put(`/channels/${ctx.channelId}/messages/${msgId}/reactions/${encoded}/@me`).catch(() => {
                    if (active) messages.sendBotMessage(ctx.channelId, "Husk: failed to add reaction.");
                });
                return { cancel: true };
            },
        },
    ],
});
