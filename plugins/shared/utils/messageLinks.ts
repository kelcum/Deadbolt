import { ChannelStore, PermissionStore } from "@api/Stores";
import { PermissionsBits } from "@utils/constants";

export function linkedChannel(channelId: string) {
    const channel = ChannelStore.getChannel(channelId);
    if (!channel) return;
    if (channel.type === 1 || channel.type === 3 || PermissionStore.can(PermissionsBits.VIEW_CHANNEL, channel)) return channel;
}

export function messageLinks(content: string) {
    const links = new Map<string, string>();
    if (!content.includes("/channels/")) return links;
    const text = content.replace(/\|\|[\s\S]*?(?:\|\||$)|\x60{3}[\s\S]*?(?:\x60{3}|$)|\x60[^\x60\n]*\x60/g, " ");
    for (const [, channelId, messageId] of text.matchAll(/(?<![<\\])https?:\/\/(?:\w+\.)?discord(?:app)?\.com\/channels\/(?:\d{17,20}|@me)\/(\d{17,20})\/(\d{17,20})\b/g)) {
        if (!links.has(messageId)) links.set(messageId, channelId);
        if (links.size === 5) break;
    }
    return links;
}
