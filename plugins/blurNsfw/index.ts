import { updateMessage } from "@api/MessageUpdater";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    blurAmount: {
        type: OptionType.NUMBER,
        description: "Blur Amount (in pixels)",
        default: 10,
        min: 0,
    },
    blurAllChannels: {
        type: OptionType.BOOLEAN,
        description: "Blur attachments in all channels (not just NSFW)",
        default: false,
    },
    ignoredChannels: {
        type: OptionType.STRING,
        description: "List of channel IDs to not blur attachments in, separated by a space or comma",
        default: "",
        multiline: true,
    },
});

function getBlurPx(): number {
    const raw = Number(settings.store.blurAmount);
    return Number.isFinite(raw) ? Math.max(0, raw) : 10;
}

function getIgnoredChannelIds(): Set<string> {
    const out = new Set<string>();
    for (const token of String(settings.store.ignoredChannels ?? "").split(/[\s,]+/)) {
        const id = token.trim();
        if (id) out.add(id);
    }
    return out;
}

function shouldBlur(channel?: Record<string, any>): boolean {
    if (!channel) return false;
    const id = typeof channel.id === "string" ? channel.id : "";
    const parentId = typeof channel.parent_id === "string" ? channel.parent_id : "";
    const isNsfw = Boolean(channel.nsfw || (parentId && ChannelStore.getChannel(parentId)?.nsfw));
    if (!isNsfw && !settings.store.blurAllChannels) return false;
    const ignored = getIgnoredChannelIds();
    return (!id || !ignored.has(id)) && (!parentId || !ignored.has(parentId));
}

function spoilerAttachments(msg: Record<string, any>, channelId = msg?.channel_id): Record<string, any> | undefined {
    if (!msg || !channelId || getBlurPx() <= 0 || !shouldBlur(ChannelStore.getChannel(channelId))) return;
    const patch: Record<string, any> = {};
    if (Array.isArray(msg.attachments)) {
        for (const [index, att] of msg.attachments.entries()) {
            if (typeof att?.filename !== "string" || att.filename.startsWith("SPOILER_")) continue;
            if (!/^(image|video)\//i.test(att.content_type ?? "") && !/\.(?:png|jpe?g|gif|webp|avif|mp4|mov|webm)$/i.test(att.filename)) continue;
            patch.attachments ??= [...msg.attachments];
            patch.attachments[index] = { ...att, filename: `SPOILER_${att.filename}` };
        }
    }
    if (Array.isArray(msg.message_snapshots)) {
        for (const [index, snapshot] of msg.message_snapshots.entries()) {
            const inner = spoilerAttachments(snapshot?.message, channelId);
            if (!inner) continue;
            patch.message_snapshots ??= [...msg.message_snapshots];
            patch.message_snapshots[index] = { ...snapshot, message: { ...snapshot.message, ...inner } };
        }
    }
    if (patch.attachments || patch.message_snapshots) return patch;
}

definePlugin({
    name: "BlurNSFW",
    description: "Obscure media in NSFW channels until clicked",
    tags: ["Privacy", "Appearance"],
    authors: [Devs.Ven],
    isVencord: true,
    isModified: true,
    settings,

    renderMessageAccessory({ message, channelId, messageId }) {
        const patch = spoilerAttachments(message);
        if (patch) updateMessage(channelId, messageId, patch);
    },

    gatewayBefore: {
        MESSAGE_CREATE(data: Record<string, any>) {
            const patch = spoilerAttachments(data);
            if (patch) return { ...data, ...patch };
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            const patch = spoilerAttachments(data);
            if (patch) return { ...data, ...patch };
        },
    },
});
