const { definePlugin, dataStore, stores, native, ui } = equicord;

const STORE_KEY = "DraftNavigator_drafts";

interface StoredDraft {
    content: string;
    timestamp: number;
}

interface DraftEntry {
    channelId: string;
    name: string;
    location: string;
    content: string;
    timestamp: number;
    available: boolean;
}

let drafts: Record<string, StoredDraft> = {};
let active = false;
let removeChatButton: (() => void) | null = null;

function normalizeDrafts(raw: unknown): Record<string, StoredDraft> {
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) return {};
    const out: Record<string, StoredDraft> = {};
    for (const [cid, val] of Object.entries(raw as Record<string, any>)) {
        if (!cid) continue;
        if (typeof val === "string" && val.trim()) {
            out[cid] = { content: val, timestamp: 0 };
        } else if (val && typeof val === "object" && typeof val.content === "string" && val.content.trim()) {
            out[cid] = {
                content: val.content,
                timestamp: typeof val.timestamp === "number" && Number.isFinite(val.timestamp) ? val.timestamp : 0,
            };
        }
    }
    return out;
}

function getChannelDetails(channel: Record<string, any> | undefined, channelId: string): { name: string; location: string } {
    if (!channel) {
        return { name: `Unknown channel (${channelId})`, location: "Channel unavailable" };
    }
    const type = Number(channel.type);
    if (type === 1 || type === 3) {
        const recipients: string = Array.isArray(channel.recipients)
            ? channel.recipients
                .map((r: any) => {
                    const id = typeof r === "string" ? r : r?.id;
                    const user = id ? stores.user(id) : r;
                    return user?.global_name || user?.username || id || "";
                })
                .filter(Boolean)
                .join(", ")
            : "";
        return {
            name: channel.name || recipients || "Direct message",
            location: type === 3 ? "Group message" : "Direct message",
        };
    }
    const guild = channel.guild_id ? stores.guild(channel.guild_id) : undefined;
    const parent = channel.parent_id ? stores.channel(channel.parent_id) : undefined;
    const location = [guild?.name || "Server", parent?.name].filter(Boolean).join(" / ");
    return { name: `#${channel.name || channelId}`, location };
}

function listDraftEntries(query = ""): DraftEntry[] {
    const q = query.trim().toLowerCase();
    const list: DraftEntry[] = [];
    for (const [channelId, entry] of Object.entries(drafts)) {
        if (!entry.content.trim()) continue;
        const channel = stores.channel(channelId);
        const { name, location } = getChannelDetails(channel, channelId);
        list.push({
            channelId,
            name,
            location,
            content: entry.content,
            timestamp: entry.timestamp,
            available: Boolean(channel),
        });
    }
    list.sort((a, b) => b.timestamp - a.timestamp || a.channelId.localeCompare(b.channelId));
    if (!q) return list;
    return list.filter(d =>
        [d.name, d.location, d.content, d.channelId].some(v => v.toLowerCase().includes(q)),
    );
}

function openDraftNavigator(): void {
    const entries = listDraftEntries();
    if (!entries.length) {
        ui.modals.alert("Draft Navigator", "No unsent drafts saved.");
        return;
    }
    const lines = entries.slice(0, 15).map(d => {
        const preview = d.content.length > 500 ? `${d.content.slice(0, 500)}…` : d.content;
        return `${d.name} (${d.location})\n${preview}`;
    });
    ui.modals.confirm({
        title: `Draft Navigator (${entries.length} ${entries.length === 1 ? "draft" : "drafts"})`,
        body: lines.join("\n\n"),
        confirmText: "Copy Latest Draft",
        onConfirm() {
            if (native.copyToClipboard?.(entries[0].content)) {
                native.showToast?.(`Copied draft from ${entries[0].name}.`, "success");
            }
        },
    });
}

definePlugin({
    name: "DraftNavigator",
    description: "Search unsent drafts, preview their text, and jump to the channel.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "rot", id: "1021210809164111932" }],

    async start() {
        active = true;
        const saved = await dataStore.get(STORE_KEY);
        if (!active) return;
        drafts = normalizeDrafts(saved);
        removeChatButton = ui.chatButtons.add("draft-navigator", {
            chat: "any",
            icon: "icons/ClipboardList.svg",
            tooltip: "Draft Navigator",
            onClick() {
                openDraftNavigator();
            },
        });
    },

    stop() {
        active = false;
        removeChatButton?.();
        removeChatButton = null;
    },

    gateway: {
        MESSAGE_CREATE(data) {
            const meId = stores.me()?.id;
            const channelId = data?.channel_id;
            if (meId && data?.author?.id === meId && typeof channelId === "string" && drafts[channelId]) {
                delete drafts[channelId];
                void dataStore.set(STORE_KEY, drafts);
            }
        },
    },
});
