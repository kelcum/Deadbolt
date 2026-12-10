export function removeCancelledSend(channelId: string, nonce: string) {
    const guildId = equicord.stores.channel(channelId)?.guild_id;
    // Phoenix keys the failed local echo of the cancelled send by its nonce.
    equicord.gateway.dispatch("MESSAGE_DELETE", { id: nonce, channel_id: channelId, ...guildId && { guild_id: guildId } });
}
