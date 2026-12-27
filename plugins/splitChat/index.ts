import * as DataStore from "@api/DataStore";
import { ChannelStore, GuildStore, PermissionStore, SelectedChannelStore, UserStore } from "@api/Stores";
import { DeadboltDevs, PermissionsBits } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openSideChat, showToast } from "@utils/native";
import definePlugin from "@utils/types";

interface Saved { id: string; }

const TEXT_TYPES = [0, 1, 3, 5, 10, 11, 12];
const MAX_SAVED = 30;
const MAX_RECENT = 30;

let recent: string[] = [];
let recentOwner: string | undefined;

const storageKey = (userId: string) => `zot:SplitChat:${userId}`;

function currentOwner() {
    const id = UserStore.getCurrentUser()?.id;
    if (id !== recentOwner) {
        recentOwner = id;
        recent = [];
    }
    return id;
}

function available(id: string) {
    const channel = ChannelStore.getChannel(id);
    return channel && TEXT_TYPES.includes(channel.type) && (!channel.guild_id || PermissionStore.can(PermissionsBits.VIEW_CHANNEL, channel)) ? channel : null;
}

function title(channel: Record<string, any>) {
    if (channel.guild_id) return `${GuildStore.getGuild(channel.guild_id)?.name ?? "Server"} · #${channel.name}`;
    return channel.name || (channel.recipients ?? channel.recipient_ids?.map(UserStore.getUser) ?? [])
        .map((user?: Record<string, any>) => user?.global_name ?? user?.username).filter(Boolean).join(", ") || "Direct message";
}

async function save(userId: string, id: string) {
    if (currentOwner() !== userId || !available(id)) return "This channel is not supported.";
    let saved = false;
    await DataStore.update<Saved[]>(storageKey(userId), old => {
        const rows = old ?? [];
        if (rows.length >= MAX_SAVED && !rows.some(row => row.id === id)) return rows;
        saved = true;
        return [{ id }, ...rows.filter(row => row.id !== id)];
    });
    return saved ? "Split chat favorite saved." : "Split chat favorites are full.";
}

async function openPanel() {
    const userId = currentOwner();
    if (!userId) return;
    let favorites = await DataStore.get<Saved[]>(storageKey(userId)) ?? [];
    let query = "";
    let manual = "";
    let status = "";

    const body = (): Equicord.UiNode => {
        if (currentOwner() !== userId) return { type: "text", text: "Account changed. Reopen split chat." };
        const selected = SelectedChannelStore.getChannelId();
        const rows = [...new Set([...favorites.map(row => row.id), ...recent])].flatMap(id => {
            const channel = id !== selected && available(id);
            return channel && title(channel).toLowerCase().includes(query.toLowerCase()) ? [{ id, label: title(channel) }] : [];
        });
        return {
            type: "stack",
            gap: 12,
            children: [
                { type: "button", id: "split-save-current", label: "Save current chat for later", action: "save" },
                { type: "input", id: "split-query", value: query, placeholder: "Search saved and recent chats", action: "query" },
                rows.length ? {
                    type: "scroll",
                    maxHeight: 340,
                    gap: 8,
                    children: rows.map(({ id, label }) => ({
                        type: "row",
                        gap: 8,
                        align: "center",
                        children: [
                            { type: "stack", flexGrow: 1, children: [{ type: "text", text: label }] },
                            { type: "button", id: `split-open-${id}`, label: "Open beside chat", action: `open:${id}` },
                            ...(favorites.some(row => row.id === id) ? [{ type: "button" as const, id: `split-remove-${id}`, label: "Unpin", action: `remove:${id}` }] : []),
                        ],
                    })),
                } : { type: "text", text: "Visit a few channels or right-click one to save it.", size: 12, color: "muted" },
                {
                    type: "row",
                    gap: 8,
                    children: [
                        { type: "input", id: "split-manual", value: manual, placeholder: "Or enter channel ID", action: "manual" },
                        { type: "button", id: "split-open-manual", label: "Open", action: "manual-open" },
                    ],
                },
                ...(status ? [{ type: "text" as const, text: status, size: 12, color: "muted" as const }] : []),
            ],
        };
    };

    const modal = openModal({
        title: "Split chat",
        size: "md",
        body: body(),
        footer: [{ label: "Close", action: "close", variant: "primary" }],
        async onAction(action, value) {
            const [kind, target] = action.split(":");
            if (kind === "close") return modal.close();
            if (currentOwner() === userId) {
                status = "";
                if (kind === "query") query = value ?? "";
                else if (kind === "manual") manual = (value ?? "").trim();
                else if (kind === "open" || kind === "manual-open") {
                    const id = target ?? manual;
                    if (id !== SelectedChannelStore.getChannelId() && available(id) && openSideChat?.(id)) return modal.close();
                    status = openSideChat ? "Choose a different text channel, thread or DM you can open." : "Split chat does not work on this version of Phoenix yet.";
                } else {
                    if (kind === "save") status = await save(userId, SelectedChannelStore.getChannelId() ?? "");
                    else await DataStore.update<Saved[]>(storageKey(userId), old => (old ?? []).filter(row => row.id !== target));
                    favorites = await DataStore.get<Saved[]>(storageKey(userId)) ?? [];
                }
            }
            modal.update({ body: body() });
        },
    });
}

const menu: Equicord.NavContextMenuPatchCallback = (children, { channelId }) => {
    const userId = currentOwner();
    if (!userId || !channelId || !available(channelId)) return;
    children.push({
        id: "db-split-pin",
        label: "Save to Split Chat",
        onClick: async () => showToast?.(await save(userId, channelId)),
    });
};

definePlugin({
    name: "SplitChat",
    description: "Quickly open saved or recently visited conversations beside the main chat.",
    authors: [DeadboltDevs.Zot],
    tags: ["Chat", "Organisation"],

    contextMenus: {
        "channel-context": menu,
        "thread-context": menu,
    },

    toolboxActions: {
        "Open split chat": openPanel,
    },

    headerBarButton: {
        icon: "icons/PanelOpen.svg",
        render: () => ({ icon: "icons/PanelOpen.svg", label: "Split chat", tooltip: "Split chat", onClick: openPanel }),
    },

    gateway: {
        "equicord:channel-select"({ channelId }: { channelId: string; }) {
            if (currentOwner() && available(channelId)) recent = [channelId, ...recent.filter(id => id !== channelId)].slice(0, MAX_RECENT);
        },
    },

    stop() {
        recent = [];
        recentOwner = undefined;
    },
});
