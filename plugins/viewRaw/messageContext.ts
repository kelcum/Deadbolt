type Message = Record<string, any>;

/** Resolve exactly the selected message, including when it is outside the shared cache. */
export async function getContextMessage(
    { channelId, messageId }: { channelId?: string; messageId?: string; },
): Promise<Message | undefined> {
    if (!channelId || !messageId) return;
    const cached = equicord.stores.message(channelId, messageId);
    if (cached?.id === messageId) return cached;
    return getRestMessage(channelId, messageId);
}

export async function getRestMessage(channelId: string, messageId: string): Promise<Message | undefined> {
    try {
        const { body } = await equicord.RestAPI.get<Message[]>({
            url: "/channels/" + channelId + "/messages",
            query: { around: messageId, limit: 1 },
        });
        return Array.isArray(body) ? body.find(message => message?.id === messageId) : undefined;
    } catch {
        equicord.log.warn("Could not load selected message");
        return undefined;
    }
}
