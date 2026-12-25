import { addContextMenuItem } from "@api/ContextMenu";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, MessageStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const stickers = [
    { label: "Wumpus", value: "749054660769218631" },
    { label: "Nelly", value: "751606379340365864" },
    { label: "Clyde", value: "754108890559283200" },
    { label: "Choco", value: "781291131828699156" },
    { label: "Doggo", value: "816087792291282944" },
    { label: "Peach", value: "819128604311027752" },
];
const modes = [
    { label: "Greet", value: "Greet", default: true },
    { label: "Normal Message", value: "Message" },
];

const settings = definePluginSettings({
    greetMode: {
        type: OptionType.SELECT,
        options: modes,
        description: "Choose the greet mode",
    },
}).withPrivateSettings<{
    multiGreetChoices?: string[];
    unholyMultiGreetEnabled?: boolean;
}>();

const cleanups: (() => void)[] = [];
let active = false;

async function sendStickers(channelId: string, stickerIds: string[], replyId?: string) {
    const ids = [...new Set(stickerIds.map(id => id.trim()).filter(Boolean))];
    const normalMessage = settings.store.greetMode === "Message" || ids.length > 1;
    const limit = settings.store.unholyMultiGreetEnabled ? 3 : 1;
    if (!ids.length || ids.length > limit || ids.some(id => !/^\d{17,20}$/.test(id))) return;
    const isReplyGreet = !normalMessage && Boolean(replyId);
    const guildId = ChannelStore.getChannel(channelId)?.guild_id;
    const messageReference = replyId && normalMessage
        ? {
            type: 0,
            channel_id: channelId,
            message_id: replyId,
            ...(guildId ? { guild_id: guildId } : {}),
        }
        : undefined;
    const url = normalMessage
        ? `/channels/${channelId}/messages`
        : isReplyGreet
            ? `/channels/${channelId}/messages/${replyId}/greet`
            : `/channels/${channelId}/greet`;
    const body = isReplyGreet
        ? { sticker_ids: ids }
        : {
            ...(normalMessage ? { content: "", tts: false } : {}),
            sticker_ids: ids,
            ...(messageReference ? { message_reference: messageReference, allowed_mentions: { parse: [], replied_user: true } } : {}),
        };
    return (await RestAPI.post({ url, body })).ok;
}

definePlugin({
    name: "GreetStickerPicker",
    description: "Choose welcome stickers when replying to a message.",
    tags: ["Emotes", "Customisation"],
    authors: [Devs.Ven],
    isVencord: true,
    settings,

    start() {
        active = true;
        cleanups.push(
            addContextMenuItem("message", {
                id: "greet-with-sticker",
                label: "Reply with greet sticker",
                icon: "icons/Sticker.svg",
                render({ channelId, messageId }) {
                    return channelId && messageId && !MessageStore.getMessage(channelId, messageId)?.deleted ? {} : null;
                },
                onClick(event) {
                    const { channelId, messageId } = event;
                    if (!channelId || !messageId || MessageStore.getMessage(channelId, messageId)?.deleted) return;
                    let multi = Boolean(settings.store.unholyMultiGreetEnabled);
                    const saved = settings.store.multiGreetChoices;
                    const choices = new Set(Array.isArray(saved) ? saved.filter(id => stickers.some(s => s.value === id)).slice(0, 3) : []);
                    const single = new Set([stickers[0].value]);
                    let selected = multi ? choices : single;
                    let sending = false;
                    function footer(): Equicord.CustomModalFooterButton[] {
                        return [{ label: "Send", action: "send", variant: "primary", disabled: !selected.size }];
                    }
                    function contents(): Equicord.UiNode {
                        return {
                            type: "stack", gap: 8, children: [
                                { type: "select", id: "greet-mode", action: "mode", value: settings.store.greetMode, options: modes },
                                { type: "checkbox", label: "Unholy Multi-Greet", value: multi, action: "multi" },
                                ...stickers.map(({ label, value }): Equicord.UiNode => ({
                                    type: "row", align: "center", gap: 12, children: [
                                        { type: "image", src: `https://media.discordapp.net/stickers/${value}.png?size=64`, size: 44 },
                                        { type: "button", id: value, label, action: value, active: selected.has(value),
                                            variant: selected.has(value) ? "primary" : "secondary",
                                            disabled: multi && selected.size >= 3 && !selected.has(value) },
                                    ],
                                })),
                            ],
                        };
                    }
                    const modal = openModal({
                        title: "Reply with Greet Sticker",
                        body: contents(),
                        footer: footer(),
                        async onAction(action, value) {
                            if (!active || sending) return;
                            if (action === "send") {
                                if (!selected.size) return showToast?.("Choose a sticker.", "danger");
                                if (MessageStore.getMessage(channelId, messageId)?.deleted) return modal.close();
                                sending = true;
                                try {
                                    if (await sendStickers(channelId, [...selected], messageId)) modal.close();
                                    else showToast?.("Could not send the greeting.", "danger");
                                } catch {
                                    showToast?.("Could not send the greeting.", "danger");
                                } finally {
                                    sending = false;
                                }
                                return;
                            }
                            if (action === "mode" && (value === "Greet" || value === "Message")) settings.store.greetMode = value;
                            else if (action === "multi") {
                                multi = !multi;
                                settings.store.unholyMultiGreetEnabled = multi;
                                selected = multi ? choices : single;
                            } else if (stickers.some(s => s.value === action)) {
                                if (!multi) selected.clear();
                                if (selected.has(action)) selected.delete(action);
                                else if (selected.size < 3) selected.add(action);
                                if (multi) settings.store.multiGreetChoices = [...selected];
                            }
                            modal.update({ body: contents(), footer: footer() });
                        },
                    });
                },
            }),
        );
    },

    stop() {
        active = false;
        while (cleanups.length) cleanups.pop()?.();
    },
});
