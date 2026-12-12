const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

const SLOT_ID = "whos-watching";
const streamViewers = new Map<string, string[]>();
let removeSlot: (() => void) | null = null;
let running = false;

function getDisplayName(userId: string): string {
    const rel = stores.relationship(userId);
    const u = stores.user(userId);
    return String(rel?.nickname || u?.global_name || u?.globalName || u?.username || userId);
}

function formatStreamLabel(streamKey: string): string {
    const parts = streamKey.split(":");
    if (parts[0] === "guild" && parts.length >= 4) {
        const ch = stores.channel(parts[2]);
        const owner = getDisplayName(parts[3]);
        if (ch?.name) return `#${ch.name} (${owner})`;
        return `${owner}'s stream`;
    }
    if (parts[0] === "call" && parts.length >= 3) {
        const ch = stores.channel(parts[1]);
        const owner = getDisplayName(parts[2]);
        return ch?.name ? `${ch.name} (${owner})` : `DM Call (${owner})`;
    }
    return streamKey;
}

function formatStreamViewers(): { lines: string[]; totalViewers: number; } {
    const lines: string[] = [];
    let totalViewers = 0;
    for (const [key, ids] of streamViewers.entries()) {
        totalViewers += ids.length;
        const names = ids.map(getDisplayName);
        lines.push(`${formatStreamLabel(key)}: ${names.length ? names.join(", ") : "No spectators"}`);
    }
    return { lines, totalViewers };
}

function updateUserAreaSlot(): void {
    if (!removeSlot) return;
    const { lines, totalViewers } = formatStreamViewers();
    const active = streamViewers.size > 0;
    const tooltip = !active
        ? "WhosWatching: no active stream"
        : totalViewers > 0
            ? `Spectators (${totalViewers}): ${lines.join(" | ")}`
            : "Spectators (0): No spectators";
    ui.userArea.update(SLOT_ID, {
        icon: "icons/Eye.svg",
        tooltip,
        active: totalViewers > 0,
        color: totalViewers > 0 ? "positive" : active ? "brand" : "default",
    });
}

function syncUserAreaSlot(): void {
    if (!running) return;
    if (settings.store.showPanel && !removeSlot) {
        removeSlot = ui.userArea.add(SLOT_ID, {
            icon: "icons/Eye.svg",
            label: "Stream Spectators",
            tooltip: "WhosWatching: no active stream",
            active: false,
            color: "default",
            onClick() {
                if (streamViewers.size === 0) {
                    native.showToast?.("WhosWatching: no active tracked streams right now.", "info");
                    return;
                }
                const { lines, totalViewers } = formatStreamViewers();
                ui.modals.confirm({
                    title: `Spectators (${totalViewers})`,
                    body: lines.join("\n"),
                    confirmText: "Copy Spectator List",
                    onConfirm() {
                        native.copyToClipboard?.(lines.join("\n"));
                        native.showToast?.(`WhosWatching: copied ${totalViewers} spectator(s) to clipboard.`, "success");
                    },
                });
            },
        });
        updateUserAreaSlot();
    } else if (!settings.store.showPanel && removeSlot) {
        removeSlot();
        removeSlot = null;
    }
}

const settings = definePluginSettings({
    showPanel: {
        description: "Show spectators under screenshare panel",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
        onChange() {
            syncUserAreaSlot();
        },
    },
});

definePlugin({
    name: "WhosWatching",
    description: "Hover over the screenshare icon to view what users are watching your stream",
    tags: ["Activity"],
    authors: [
        { name: "fres", id: "843448897737064448" },
        { name: "thororen", id: "848339671629299742" },
    ],
    settings,

    start() {
        running = true;
        syncUserAreaSlot();
    },

    stop() {
        running = false;
        removeSlot?.();
        removeSlot = null;
        streamViewers.clear();
    },

    gateway: {
        READY() {
            streamViewers.clear();
            updateUserAreaSlot();
        },
        STREAM_CREATE(data: Record<string, any>) {
            if (typeof data?.stream_key === "string") {
                streamViewers.set(data.stream_key, Array.isArray(data.viewer_ids) ? data.viewer_ids.map(String) : []);
                updateUserAreaSlot();
            }
        },
        STREAM_UPDATE(data: Record<string, any>) {
            if (typeof data?.stream_key === "string" && Array.isArray(data.viewer_ids)) {
                streamViewers.set(data.stream_key, data.viewer_ids.map(String));
                updateUserAreaSlot();
            }
        },
        STREAM_DELETE(data: Record<string, any>) {
            if (typeof data?.stream_key === "string") {
                streamViewers.delete(data.stream_key);
                updateUserAreaSlot();
            }
        },
        VOICE_STATE_UPDATE(vs: { user_id?: string; self_stream?: boolean; channel_id?: string | null }) {
            if (typeof vs?.user_id !== "string") return;
            let changed = false;
            if (!vs.channel_id || vs.self_stream === false) {
                for (const key of Array.from(streamViewers.keys())) {
                    if (key.endsWith(`:${vs.user_id}`)) {
                        streamViewers.delete(key);
                        changed = true;
                    }
                }
            }
            if (!vs.channel_id) {
                for (const [key, viewers] of streamViewers.entries()) {
                    const filtered = viewers.filter(id => id !== vs.user_id);
                    if (filtered.length !== viewers.length) {
                        streamViewers.set(key, filtered);
                        changed = true;
                    }
                }
            }
            if (changed) updateUserAreaSlot();
        },
    },

    commands: [
        {
            name: "viewers",
            description: "List users currently watching tracked streams",
            usage: "/viewers",
            execute(ctx) {
                if (streamViewers.size === 0) {
                    messages.sendBotMessage(ctx.channelId, "WhosWatching: no active tracked streams.");
                    return { cancel: true };
                }
                const { lines } = formatStreamViewers();
                messages.sendBotMessage(ctx.channelId, lines.join("\n"));
                return { cancel: true };
            },
        },
    ],
});
