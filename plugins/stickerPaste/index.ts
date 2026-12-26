import { addChatBarButton } from "@api/ChatButtons";
import { GuildStore, SelectedChannelStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

const DOUBLE_PICK_WINDOW_MS = 10_000;
const stagedByChannel = new Map<string, { stickerIds: string[]; stagedAt: number }>();
let removePreview: (() => void) | undefined;
let selected: string | null = null;

function refreshPreview() {
    removePreview?.();
    removePreview = undefined;
    if (!selected) return;
    const channel = selected;
    const staged = stagedByChannel.get(channel);
    if (!staged) return;
    const guilds = GuildStore.getGuilds();
    const names = staged.stickerIds.map(id => {
        for (const guild of guilds) {
            const sticker = guild.stickers?.find((item: any) => item.id === id);
            if (sticker?.name) return sticker.name;
        }
        return "Sticker " + id;
    });
    removePreview = addChatBarButton("staged-sticker", {
        chat: "main", label: names.join(", "), showLabel: true,
        icon: "icons/StickerMinus.svg", tooltip: "Remove " + names.join(", "),
        onClick() {
            stagedByChannel.delete(channel);
            refreshPreview();
        },
    });
}

definePlugin({
    name: "StickerPaste",
    description: "Makes picking a sticker in the sticker picker insert it into the chatbox instead of instantly sending",
    tags: ["Emotes", "Chat"],
    authors: [Devs.ImBanana],
    isVencord: true,

    start() {
        selected = SelectedChannelStore.getChannelId();
    },

    stop() {
        selected = null;
        stagedByChannel.clear();
        refreshPreview();
    },

    gateway: {
        READY() {
            stagedByChannel.clear();
            selected = SelectedChannelStore.getChannelId();
            refreshPreview();
        },
        "equicord:channel-select"({ channelId }) {
            selected = channelId;
            refreshPreview();
        },
        CHANNEL_DELETE({ id }) {
            if (stagedByChannel.delete(id) && selected === id) refreshPreview();
        },
    },

    onBeforeRestRequest(req) {
        if (req.method !== "POST" || !req.body || typeof req.body !== "object") return;
        const match = /^\/channels\/(\d+)\/messages(?:\?|$)/.exec(req.url);
        if (!match) return;
        const channelId = match[1];

        const stickerIds: string[] = Array.isArray(req.body.sticker_ids)
            ? req.body.sticker_ids.map((id: unknown) => String(id)).filter(Boolean)
            : [];
        const content = typeof req.body.content === "string" ? req.body.content.trim() : "";

        if (stickerIds.length > 0 && !content && !req.body.attachments?.length) {
            const existing = stagedByChannel.get(channelId);
            const sameSticker = existing
                && existing.stickerIds.length === stickerIds.length
                && existing.stickerIds.every((id, i) => id === stickerIds[i]);
            if (sameSticker && Date.now() - existing.stagedAt <= DOUBLE_PICK_WINDOW_MS) {
                stagedByChannel.delete(channelId);
                if (selected === channelId) refreshPreview();
                return;
            }
            stagedByChannel.set(channelId, { stickerIds, stagedAt: Date.now() });
            if (selected === channelId) refreshPreview();
            return { cancel: true };
        }

        const staged = stagedByChannel.get(channelId);
        if (staged) {
            if (!stickerIds.length) req.body.sticker_ids = staged.stickerIds;
            stagedByChannel.delete(channelId);
            if (selected === channelId) refreshPreview();
        }
    },
});
