const { definePlugin, ui, stores, messages, RestAPI, native } = equicord;

interface TrackedStream {
    streamKey: string;
    guildId?: string;
    channelId: string;
    ownerId: string;
}

const cleanups: (() => void)[] = [];
const activeStreamsByUser = new Map<string, TrackedStream>();

function parseStreamKey(streamKey: string): TrackedStream | undefined {
    const parts = streamKey.split(":");
    if (parts[0] === "guild" && parts.length >= 4) {
        return { streamKey, guildId: parts[1], channelId: parts[2], ownerId: parts[3] };
    }
    if (parts[0] === "call" && parts.length >= 3) {
        return { streamKey, channelId: parts[1], ownerId: parts[2] };
    }
    return undefined;
}

function findStreamForUser(userId: string): TrackedStream | undefined {
    const tracked = activeStreamsByUser.get(userId);
    if (tracked) return tracked;

    const vs = userId ? stores.voiceState(userId) : undefined;
    if (!vs?.channel_id || !vs.self_stream) return undefined;

    const guildId = vs.guild_id || stores.channel(vs.channel_id)?.guild_id;
    const streamKey = guildId
        ? `guild:${guildId}:${vs.channel_id}:${userId}`
        : `call:${vs.channel_id}:${userId}`;
    return { streamKey, guildId, channelId: String(vs.channel_id), ownerId: userId };
}

function findStreamInChannel(channelId: string): TrackedStream | undefined {
    for (const stream of activeStreamsByUser.values()) {
        if (stream.channelId === channelId) return stream;
    }
    for (const vs of stores.voiceChannelUsers(channelId)) {
        if (vs?.self_stream && typeof vs.user_id === "string") {
            return findStreamForUser(vs.user_id);
        }
    }
    return undefined;
}

async function openStreamPreview(userId: string): Promise<void> {
    const user = userId ? stores.user(userId) : undefined;
    const displayName = user?.global_name || user?.username || userId || "User";
    const stream = findStreamForUser(userId);

    if (!stream) {
        native.showToast?.(`${displayName} is not currently streaming.`, "info");
        return;
    }

    try {
        const res = await RestAPI.get<{ url?: string; }>({
            url: `/streams/${encodeURIComponent(stream.streamKey)}/preview`,
            query: { version: Date.now() },
        });
        const previewUrl = res.body?.url;
        if (previewUrl) {
            native.copyToClipboard?.(previewUrl);
            native.showToast?.(`Copied stream preview URL for ${displayName}.`, "success");
            ui.modals.confirm({
                title: `Stream Preview — ${displayName}`,
                body: `Streaming live in <#${stream.channelId}>.\nPreview URL copied to clipboard:\n${previewUrl}`,
                confirmText: "Open in Browser",
                onConfirm() {
                    native.openExternal?.(previewUrl);
                },
            });
            return;
        }
    } catch {
        // Preview endpoint unavailable or user stream has no thumbnail yet
    }

    ui.modals.alert(
        `Stream Preview — ${displayName}`,
        `${displayName} is live streaming in <#${stream.channelId}>.\nStream key: ${stream.streamKey}\nNo preview thumbnail URL was returned.`,
    );
}

function handleContextClick(event: Equicord.UiClickEvent): void {
    let userId = event.userId;
    if (!userId && event.channelId) {
        userId = findStreamInChannel(event.channelId)?.ownerId;
    }
    if (!userId) {
        native.showToast?.("Select a streaming user to view their preview.", "warning");
        return;
    }
    void openStreamPreview(userId);
}

definePlugin({
    name: "BiggerStreamPreview",
    description: "This plugin allows you to enlarge stream previews",
    tags: ["Media", "Appearance"],
    authors: [{ name: "phil", id: "305288513941667851" }],

    start() {
        cleanups.push(
            ui.contextMenus.add("user-context", {
                icon: "icons/ScreenStream.svg",
                id: "view-stream-preview",
                label: "View Stream Preview",
                onClick: handleContextClick,
            }),
            ui.contextMenus.add("stream-context", {
                icon: "icons/ScreenStream.svg",
                id: "view-stream-preview",
                label: "View Stream Preview",
                onClick: handleContextClick,
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
        activeStreamsByUser.clear();
    },

    gateway: {
        STREAM_CREATE(data: { stream_key?: string; }) {
            if (typeof data?.stream_key !== "string") return;
            const parsed = parseStreamKey(data.stream_key);
            if (parsed) activeStreamsByUser.set(parsed.ownerId, parsed);
        },
        STREAM_DELETE(data: { stream_key?: string; }) {
            if (typeof data?.stream_key !== "string") return;
            const parsed = parseStreamKey(data.stream_key);
            if (parsed) activeStreamsByUser.delete(parsed.ownerId);
        },
        VOICE_STATE_UPDATE(vs: { user_id?: string; channel_id?: string | null; guild_id?: string | null; self_stream?: boolean; }) {
            if (typeof vs?.user_id !== "string") return;
            if (!vs.channel_id || vs.self_stream === false) {
                activeStreamsByUser.delete(vs.user_id);
            } else if (vs.self_stream) {
                const guildId = typeof vs.guild_id === "string" ? vs.guild_id : stores.channel(vs.channel_id)?.guild_id;
                const streamKey = guildId
                    ? `guild:${guildId}:${vs.channel_id}:${vs.user_id}`
                    : `call:${vs.channel_id}:${vs.user_id}`;
                activeStreamsByUser.set(vs.user_id, {
                    streamKey,
                    guildId,
                    channelId: vs.channel_id,
                    ownerId: vs.user_id,
                });
            }
        },
    },

    commands: [
        {
            name: "streampreview",
            description: "Check whether a user is currently streaming in a tracked voice channel",
            usage: "/streampreview <userId>",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                const stream = userId ? findStreamForUser(userId) : undefined;
                if (!stream) {
                    messages.sendBotMessage(ctx.channelId, `User ${userId || "?"} is not currently streaming.`);
                } else {
                    messages.sendBotMessage(ctx.channelId, `User ${userId} is live streaming in <#${stream.channelId}>.`);
                    void openStreamPreview(userId);
                }
                return { cancel: true };
            },
        },
    ],
});
