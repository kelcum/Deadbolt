const { OptionType, RestAPI, definePlugin, definePluginSettings, messages, native, stores, ui } = equicord;

const DEFAULT_WELCOME_STICKER_ID = "749054660769218631";

const settings = definePluginSettings({
    greetMode: {
        type: OptionType.SELECT,
        options: [
            { label: "Greet (you can only greet 3 times)", value: "Greet", default: true },
            { label: "Normal Message (you can greet spam)", value: "Message" },
        ],
        description: "Choose the greet mode",
    },
    multiGreetChoices: {
        type: OptionType.CUSTOM,
        description: "Selected welcome sticker IDs for multi-greet",
        default: [] as string[],
        hidden: true,
    },
    unholyMultiGreetEnabled: {
        type: OptionType.BOOLEAN,
        description: "Allow up to three greet stickers in normal message mode",
        default: false,
        hidden: true,
    },
});

const cleanups: (() => void)[] = [];
let active = false;

function readConfiguredChoices(): string[] {
    const raw = settings.store.multiGreetChoices as unknown;
    const list = Array.isArray(raw)
        ? raw.map(v => String(v).trim()).filter(Boolean)
        : typeof raw === "string"
            ? raw.split(/[\s,]+/).map(v => v.trim()).filter(Boolean)
            : [];
    const deduped = [...new Set(list)];
    return deduped.length ? deduped : [DEFAULT_WELCOME_STICKER_ID];
}

function sendStickers(channelId: string, stickerIds: string[], replyId?: string) {
    const ids = [...new Set(stickerIds.map(id => id.trim()).filter(Boolean))];
    const normalMessage = settings.store.greetMode === "Message" || ids.length > 1;
    const limit = settings.store.unholyMultiGreetEnabled ? 3 : 1;
    if (!ids.length || ids.length > limit || ids.some(id => !/^\d{17,20}$/.test(id))) {
        native.showToast?.(
            limit === 1
                ? "Choose one valid sticker ID (or enable unholyMultiGreetEnabled for up to 3)."
                : "Choose 1 to 3 valid sticker IDs.",
            "warning",
        );
        return;
    }
    const isReplyGreet = !normalMessage && Boolean(replyId);
    const guildId = stores.channel(channelId)?.guild_id;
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
    void RestAPI.post({
        url,
        body,
    }).catch(() => {
        if (active) native.showToast?.("Discord could not send the selected greet sticker.", "warning");
    });
}

definePlugin({
    name: "GreetStickerPicker",
    description: "Allows you to use any greet sticker instead of only the random one by right-clicking the 'Wave to say hi!' button",
    tags: ["Emotes", "Customisation"],
    authors: [{ name: "V", id: "343383572805058560" }],
    settings,

    start() {
        active = true;
        cleanups.push(
            ui.contextMenus.add("message", {
                id: "greet-with-sticker",
                label: "Reply with greet sticker",
                icon: "icons/Sticker.svg",
                onClick(event) {
                    const { channelId, messageId } = event;
                    if (!channelId || !messageId) return;
                    const choices = readConfiguredChoices();
                    const toSend = settings.store.unholyMultiGreetEnabled ? choices.slice(0, 3) : [choices[0]];
                    ui.modals.confirm({
                        title: "Reply with greet sticker",
                        body: `Send greet sticker${toSend.length > 1 ? "s" : ""} (${settings.store.greetMode} mode)?\n${toSend.join(", ")}`,
                        confirmText: "Send sticker",
                        onConfirm() { if (active) sendStickers(channelId, toSend, messageId); },
                    });
                },
            }),
        );
    },

    stop() {
        active = false;
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [{
        name: "greetsticker",
        usage: "/greetsticker [stickerId...|mode <Greet|Message>|set <stickerIds...>]",
        description: "Greet this channel with a selected Discord sticker",
        execute(ctx) {
            const first = (ctx.args[0] || "").trim().toLowerCase();
            if (first === "mode") {
                const next = ctx.args[1]?.trim();
                if (next === "Greet" || next === "Message") {
                    settings.store.greetMode = next;
                    messages.sendBotMessage(ctx.channelId, `GreetStickerPicker mode set to ${next}.`);
                } else {
                    messages.sendBotMessage(ctx.channelId, `Current greet mode: ${settings.store.greetMode}. Usage: /greetsticker mode <Greet|Message>`);
                }
                return { cancel: true };
            }
            if (first === "set") {
                const ids = ctx.rawArgs.slice(ctx.args[0].length).trim().split(/[\s,]+/).filter(id => /^\d{17,20}$/.test(id));
                if (!ids.length || ids.length > 3) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /greetsticker set <1-3 valid sticker IDs>");
                    return { cancel: true };
                }
                settings.store.multiGreetChoices = [...new Set(ids)];
                messages.sendBotMessage(ctx.channelId, `Saved greet sticker choice(s): ${settings.store.multiGreetChoices.join(", ")}`);
                return { cancel: true };
            }
            const rawIds = ctx.rawArgs.trim()
                ? ctx.rawArgs.trim().split(/[\s,]+/).filter(Boolean)
                : readConfiguredChoices().slice(0, settings.store.unholyMultiGreetEnabled ? 3 : 1);
            sendStickers(ctx.channelId, rawIds);
            return { cancel: true };
        },
    }],
});
