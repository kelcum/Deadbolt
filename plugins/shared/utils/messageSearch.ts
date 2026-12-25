import { RestAPI } from "@api/RestAPI";

interface SearchMessage {
    id: string;
    channel_id?: string;
    author?: { id?: string; };
    hit?: boolean;
}

export async function findAuthorMessage(guildId: string | null, channelId: string, authorId: string, order: "asc" | "desc") {
    const { body } = await RestAPI.get<{ messages?: SearchMessage[][]; }>({
        url: guildId ? `/guilds/${guildId}/messages/search` : `/channels/${channelId}/messages/search`,
        query: { channel_id: channelId, author_id: authorId, sort_by: "timestamp", sort_order: order, offset: 0 },
    });
    const matches = body?.messages?.flat().filter(message => message?.id && message.hit !== false
        && (!message.channel_id || message.channel_id === channelId)
        && message.author?.id === authorId);
    return (matches?.find(message => message.hit) ?? matches?.[0])?.id;
}
