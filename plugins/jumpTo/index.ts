import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, ui, stores, messages, RestAPI, native } = equicord;

const cleanups: (() => void)[] = [];

function buildMessageUrl(guildId: string | null | undefined, channelId: string, messageId: string): string {
    return `https://discord.com/channels/${guildId || "@me"}/${channelId}/${messageId}`;
}

function openMessage(guildId: string | null | undefined, channelId: string, messageId: string) {
    native.openExternal?.(buildMessageUrl(guildId, channelId, messageId).replace("https://discord.com", "discord://-"));
}

async function resolveGuildId(channelId: string, hint?: string | null): Promise<string | undefined> {
    const known = stores.channel(channelId)?.guild_id ?? hint ?? undefined;
    if (known) return known;
    try {
        const { body } = await RestAPI.get<{ guild_id?: string | null; }>({ url: `/channels/${channelId}` });
        if (typeof body?.guild_id === "string" && body.guild_id) return body.guild_id;
    } catch {
        // DM or unreachable channel
    }
    return undefined;
}

async function jumpToFirst(event: Equicord.UiClickEvent) {
    const channelId = event.channelId;
    if (!channelId) return;
    const guildId = await resolveGuildId(channelId, event.guildId);
    openMessage(guildId, channelId, "0");
}

async function jumpToLast(event: Equicord.UiClickEvent) {
    const channelId = event.channelId;
    if (!channelId) return;
    try {
        const guildId = await resolveGuildId(channelId, event.guildId);
        const { body } = await RestAPI.get<{ id: string; }[]>({
            url: `/channels/${channelId}/messages`,
            query: { limit: 1 },
        });
        if (Array.isArray(body) && body[0]?.id) openMessage(guildId, channelId, body[0].id);
        else native.showToast?.("No messages found in this channel.", "info");
    } catch {
        native.showToast?.("Could not load the last message.", "danger");
    }
}

function channelHasRecipient(channel: Record<string, any> | undefined, userId: string): boolean {
    if (!channel) return false;
    if (Array.isArray(channel.recipient_ids) && channel.recipient_ids.includes(userId)) return true;
    if (Array.isArray(channel.recipients) && channel.recipients.some((r: any) => String(r?.id) === userId)) return true;
    return false;
}

function jumpToDm(event: Equicord.UiClickEvent, jump: (context: Equicord.UiClickEvent) => unknown) {
    let channel = event.channelId ? stores.channel(event.channelId) : undefined;
    if ((!channel || Number(channel.type) !== 1 || (event.userId && !channelHasRecipient(channel, event.userId))) && event.userId) {
        channel = stores.channels().find(ch => Number(ch?.type) === 1 && channelHasRecipient(ch, event.userId!));
    }
    if (!channel || channel.guild_id) {
        native.showToast?.("Select a user from their direct message.", "info");
        return;
    }
    return jump({ ...event, channelId: String(channel.id), guildId: undefined });
}

async function jumpToMessageAuthor(event: Equicord.UiClickEvent, first: boolean) {
    const { channelId, messageId } = event;
    if (!channelId) return;
    const guildId = await resolveGuildId(channelId, event.guildId);
    const msg = messageId ? (stores.message(channelId, messageId) ?? await getContextMessage(event)) : undefined;
    const authorId = msg?.author?.id ?? event.userId;
    if (!authorId || !guildId) {
        native.showToast?.("Jump to author's message is only available in server channels.", "info");
        return;
    }

    try {
        const { body } = await RestAPI.get<{ messages?: { id: string; author?: { id?: string; }; }[][]; }>({
            url: `/guilds/${guildId}/messages/search`,
            query: { channel_id: channelId, author_id: authorId, sort_by: "timestamp", sort_order: first ? "asc" : "desc" },
        });
        const target = body?.messages?.flat().find(message => message.author?.id === authorId) ?? body?.messages?.[0]?.[0];
        if (target?.id) openMessage(guildId, channelId, target.id);
        else native.showToast?.("No messages found from this user in this channel.", "info");
    } catch {
        native.showToast?.("Failed to search for messages.", "danger");
    }
}

definePlugin({
    name: "JumpTo",
    description: "Adds context menu options to jump to the start or bottom of a channel/DM.",
    tags: ["Chat", "Utility"],
    authors: [
        { name: "Samwich", id: "976176454511509554" },
        { name: "thororen", id: "848339671629299742" },
    ],

    start() {
        for (const navId of ["channel-context", "gdm-context", "thread-context"]) {
            cleanups.push(
                ui.contextMenus.add(navId, { icon: "icons/ArrowLargeUp.svg", id: "vc-jump-to-first", label: "Jump To First Message", onClick: jumpToFirst }),
                ui.contextMenus.add(navId, { icon: "icons/ArrowLargeDown.svg", id: "vc-jump-to-last", label: "Jump To Last Message", onClick: jumpToLast }),
            );
        }
        cleanups.push(
            ui.contextMenus.add("user-context", { icon: "icons/ArrowLargeUp.svg", id: "vc-jump-to-first", label: "Jump To First Message", onClick: event => jumpToDm(event, jumpToFirst) }),
            ui.contextMenus.add("user-context", { icon: "icons/ArrowLargeDown.svg", id: "vc-jump-to-last", label: "Jump To Last Message", onClick: event => jumpToDm(event, jumpToLast) }),
            ui.contextMenus.add("message", { icon: "icons/ArrowLargeUp.svg", id: "vc-jump-to-first-user", label: "Jump To First Message", onClick: event => jumpToMessageAuthor(event, true) }),
            ui.contextMenus.add("message", { icon: "icons/ArrowLargeDown.svg", id: "vc-jump-to-last-user", label: "Jump To Last Message", onClick: event => jumpToMessageAuthor(event, false) }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "jumpto",
            description: "Build or fetch a jump link to the first or last message in this channel",
            usage: "/jumpto [first|last|user <userId> [first|last]]",
            execute(ctx) {
                const mode = (ctx.args[0] || "first").toLowerCase();
                const ch = stores.channel(ctx.channelId);
                const guildId: string | null = ch?.guild_id ?? null;

                if (mode === "user") {
                    const userId = ctx.args[1]?.replace(/\D/g, "");
                    const first = (ctx.args[2] || "first").toLowerCase() !== "last";
                    if (!userId || !guildId) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /jumpto user <userId> [first|last] (inside a server channel)");
                        return { cancel: true };
                    }
                    void RestAPI.get<{ messages?: { id: string; author?: { id?: string; }; }[][]; }>({
                        url: `/guilds/${guildId}/messages/search`,
                        query: { channel_id: ctx.channelId, author_id: userId, sort_by: "timestamp", sort_order: first ? "asc" : "desc" },
                    }).then(res => {
                        const target = res.body?.messages?.flat().find(m => m.author?.id === userId) ?? res.body?.messages?.[0]?.[0];
                        if (!target?.id) {
                            messages.sendBotMessage(ctx.channelId, "No messages found from this user in this channel.");
                            return;
                        }
                        const url = buildMessageUrl(guildId, ctx.channelId, String(target.id));
                        native.copyToClipboard?.(url);
                        messages.sendBotMessage(ctx.channelId, `User's ${first ? "first" : "last"} message link: ${url}`);
                    }).catch(() => {
                        messages.sendBotMessage(ctx.channelId, "Failed to search for messages.");
                    });
                    return { cancel: true };
                }

                if (mode === "first") {
                    const url = buildMessageUrl(guildId, ctx.channelId, "0");
                    native.copyToClipboard?.(url);
                    messages.sendBotMessage(ctx.channelId, `First message link: ${url}`);
                    return { cancel: true };
                }

                if (mode === "last") {
                    const cached = stores.messages(ctx.channelId, 1);
                    if (cached.length > 0 && cached[0]?.id) {
                        const url = buildMessageUrl(guildId, ctx.channelId, String(cached[0].id));
                        native.copyToClipboard?.(url);
                        messages.sendBotMessage(ctx.channelId, `Latest message link: ${url}`);
                        return { cancel: true };
                    }
                    void RestAPI.get<any[]>({ url: `/channels/${ctx.channelId}/messages`, query: { limit: 1 } })
                        .then(res => {
                            const id = res.body?.[0]?.id;
                            if (!id) {
                                messages.sendBotMessage(ctx.channelId, "No messages found in this channel.");
                                return;
                            }
                            const url = buildMessageUrl(guildId, ctx.channelId, String(id));
                            native.copyToClipboard?.(url);
                            messages.sendBotMessage(ctx.channelId, `Latest message link: ${url}`);
                        })
                        .catch(() => {
                            messages.sendBotMessage(ctx.channelId, "Failed to fetch latest message.");
                        });
                    return { cancel: true };
                }

                messages.sendBotMessage(ctx.channelId, "Usage: /jumpto <first|last>");
                return { cancel: true };
            },
        },
    ],
});
