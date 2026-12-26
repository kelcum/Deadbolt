import { findGroupChildrenByChildId, NavContextMenuPatchCallback } from "@api/ContextMenu";
import * as DataStore from "@api/DataStore";
import { refreshMemberListDecorators } from "@api/MemberListDecorators";
import { addServerListElement, updateServerListElement } from "@api/ServerList";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, MessageStore, UserStore } from "@api/Stores";
import { setUiExtensionHidden } from "@api/UI";
import { Devs, EquicordDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openChannel } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const STORE_KEY = "Ghosted_unansweredDms";

interface GhostEntry {
    lastMessageAt: number;
    authorId: string;
    lastMessageId?: string;
    hasQuestion?: boolean;
    isBot?: boolean;
    group?: boolean;
}

let ghostedDms: Record<string, GhostEntry> = {};
const clearedChannels = new Map<string, string>();
let removeIndicator: (() => void) | null = null;
const ghost = "equicord/ghost.svg";
let started = false;
let accountId: string | undefined;
let expiryTimer: ReturnType<typeof setTimeout> | undefined;
let activeModal: Equicord.CustomModalHandle | undefined;

function saveEntries(): void {
    if (accountId) void DataStore.set(`${STORE_KEY}:${accountId}`, ghostedDms);
}

function resetAccount(): void {
    clearTimeout(expiryTimer);
    expiryTimer = undefined;
    activeModal?.close();
    activeModal = undefined;
    accountId = undefined;
    ghostedDms = {};
    clearedChannels.clear();
}

async function loadAccount(): Promise<void> {
    const userId = UserStore.getCurrentUser()?.id;
    if (userId !== accountId) {
        resetAccount();
        accountId = userId;
        refreshGhostedBadge();
        if (!userId) return;
        const pending = ghostedDms;
        const saved = await DataStore.get<Record<string, GhostEntry>>(`${STORE_KEY}:${userId}`);
        if (!started || pending !== ghostedDms) return;
        if (saved && typeof saved === "object") ghostedDms = { ...saved, ...pending };
    }
    scanCachedDms();
    syncIndicator();
}

const settings = definePluginSettings({
    showIndicator: {
        type: OptionType.BOOLEAN,
        description: "Show the ghost counter at the top of the server list",
        default: true,
        restartNeeded: false,
        onChange() {
            syncIndicator();
        },
    },
    showDmIcons: {
        type: OptionType.BOOLEAN,
        description: "Show ghost icons next to individual DMs",
        default: true,
        restartNeeded: false,
        onChange() {
            refreshMemberListDecorators();
        },
    },
    ignoreGroupDms: {
        type: OptionType.BOOLEAN,
        description: "Exclude all group dms from ghosting",
        default: false,
        onChange() {
            refreshGhostedBadge();
        },
    },
    exemptedChannels: {
        type: OptionType.STRING,
        description: "Comma-separated list of channel IDs to exempt from ghosting (right-click a DM channel to copy its ID)",
        default: "",
        restartNeeded: false,
        onChange() {
            refreshGhostedBadge();
        },
    },
    ignoreBots: {
        type: OptionType.BOOLEAN,
        description: "Ignore DMs from bots",
        default: true,
        restartNeeded: false,
        onChange() {
            refreshGhostedBadge();
        },
    },
    maxInactiveTimeMs: {
        type: OptionType.SELECT,
        description: "Only ghost DMs active within this timeframe",
        options: [
            { label: "No limit", value: 0, default: true },
            { label: "1 hour", value: 60 * 60 * 1000 },
            { label: "1 day", value: 24 * 60 * 60 * 1000 },
            { label: "1 week", value: 7 * 24 * 60 * 60 * 1000 },
            { label: "1 month", value: 30 * 24 * 60 * 60 * 1000 },
        ],
        restartNeeded: false,
        onChange() {
            refreshGhostedBadge();
        },
    },
});

function isExempt(channelId: string): boolean {
    const raw = String(settings.store.exemptedChannels || "");
    if (!raw.trim()) return false;
    return raw.split(",").map(s => s.trim()).filter(Boolean).includes(channelId);
}

function getChannelDisplayName(channelId: string, info: GhostEntry): string {
    const channel = ChannelStore.getChannel(channelId);
    if (info.group || Number(channel?.type) === 3) return channel?.name || "Unnamed Group";
    const user = UserStore.getUser(info.authorId);
    return user?.username || user?.global_name || "Unknown User";
}

function formatMessageDate(ts: number): string {
    const date = new Date(ts);
    const month = String(date.getMonth() + 1).padStart(2, "0");
    const day = String(date.getDate()).padStart(2, "0");
    const year = String(date.getFullYear()).slice(-2);
    return `${month}/${day}/${year}`;
}

function isActive(id: string, info: GhostEntry): boolean {
    if (isExempt(id)) return false;
    if (settings.store.ignoreBots && (info.isBot || UserStore.getUser(info.authorId)?.bot)) return false;
    if (settings.store.ignoreGroupDms && (info.group || Number(ChannelStore.getChannel(id)?.type) === 3)) return false;
    const maxAge = Number(settings.store.maxInactiveTimeMs);
    return !maxAge || Date.now() - info.lastMessageAt <= maxAge;
}

function getActiveGhostedEntries(): [string, GhostEntry][] {
    return Object.entries(ghostedDms)
        .filter(([id, info]) => isActive(id, info))
        .sort((a, b) => b[1].lastMessageAt - a[1].lastMessageAt);
}

function clearChannelFromGhost(channelId: string): boolean {
    const entry = ghostedDms[channelId];
    if (!entry) return false;
    if (entry.lastMessageId) clearedChannels.set(channelId, entry.lastMessageId);
    delete ghostedDms[channelId];
    saveEntries();
    refreshGhostedBadge();
    return true;
}

function findDmChannelForUser(userId: string): string | undefined {
    for (const [cid, info] of Object.entries(ghostedDms)) {
        if (info.authorId === userId && !info.group && Number(ChannelStore.getChannel(cid)?.type) !== 3) return cid;
    }
    for (const ch of ChannelStore.getChannels()) {
        if (Number(ch?.type) !== 1 || !Array.isArray(ch?.recipients)) continue;
        if (ch.recipients.some((r: any) => (typeof r === "string" ? r : r?.id) === userId)) {
            return String(ch.id);
        }
    }
    return undefined;
}

function makeContextItem(channelId: string | undefined): Equicord.ContextMenuRow {
    return {
        id: "ec-ghosted-clear",
        label: "unghost",
        onClick: () => {
            if (channelId) clearChannelFromGhost(channelId);
        },
    };
}

const patchDmContextMenu: NavContextMenuPatchCallback = (children, { channelId, userId }) => {
    const group = findGroupChildrenByChildId("close-dm", children);
    group?.push(makeContextItem(channelId || (userId ? findDmChannelForUser(userId) : undefined)));
};

function getTooltipText(entries: [string, GhostEntry][]): string {
    if (entries.length === 0) return "No Ghosted Users";
    if (entries.length <= 5) {
        return entries.map(([cid, info]) => getChannelDisplayName(cid, info)).join(", ");
    }
    return `${entries.length} Ghosted Users`;
}

function channelAvatar(id: string, info: GhostEntry, name: string): Equicord.UiNode {
    const channel = ChannelStore.getChannel(id);
    if (!info.group && Number(channel?.type) !== 3) return { type: "avatar", userId: info.authorId, name, size: 40 };
    if (channel?.icon) {
        return { type: "image", src: `https://cdn.discordapp.com/channel-icons/${id}/${channel.icon}.png?size=128`, size: 40, radius: 20 };
    }
    const recipients: (string | { id: string })[] = channel?.recipients ?? channel?.recipient_ids ?? [];
    const ids = recipients.map(user => typeof user === "string" ? user : user.id)
        .filter(uid => uid && uid !== accountId).slice(0, 2);
    if (ids.length < 2) return { type: "icon", icon: "icons/Group.svg", size: 40 };
    return {
        type: "row", width: 40, height: 40, gap: 0, flexShrink: 0,
        children: ids.map((userId, index): Equicord.UiNode => ({
            type: "stack", width: 20, height: 40, justify: index ? "end" : "start",
            children: [{ type: "avatar", userId, name: UserStore.getUser(userId)?.username, size: 20 }],
        })),
    };
}

function openGhosts() {
    if (activeModal) return;
    const snapshot = getActiveGhostedEntries();
    function contents() {
        const entries = snapshot.filter(([id, entry]) => ghostedDms[id] === entry);
        const children = entries.map(([id, info]): Equicord.UiNode => {
            const name = getChannelDisplayName(id, info);
            return {
                type: "row", align: "center", gap: 10, children: [
                    {
                        type: "row", action: `open:${id}`, align: "center", gap: 12, flexGrow: 1, padding: 8,
                        children: [
                            channelAvatar(id, info, name),
                            { type: "stack", gap: 3, children: [
                                { type: "text", text: name, size: 15, weight: 600 },
                                { type: "text", text: formatMessageDate(info.lastMessageAt), size: 12, color: "muted" },
                            ] },
                        ],
                    },
                    { type: "button", id, action: `clear:${id}`, label: "Clear", size: "small", variant: "secondary" },
                ],
            };
        });
        if (!entries.length) children.push({ type: "text", text: "No ghosts here!" });
        return {
            title: `Ghosted Users (${entries.length})`,
            body: { type: "scroll" as const, maxHeight: 420, gap: 6, children },
            footer: entries.length ? [{ label: "Clear All", action: "all", variant: "primary" as const }] : [],
        };
    }
    const modal = openModal({
        ...contents(), size: "md",
        onClose() {
            if (activeModal === modal) activeModal = undefined;
        },
        onAction(action) {
            const [kind, channel] = action.split(":");
            if (kind === "open") {
                if (openChannel?.(channel)) {
                    activeModal = undefined;
                    modal.close();
                }
                return;
            }
            if (kind !== "clear" && kind !== "all") return;
            for (const [id, entry] of snapshot) {
                if (ghostedDms[id] !== entry || (kind === "clear" && channel !== id)) continue;
                if (entry.lastMessageId) clearedChannels.set(id, entry.lastMessageId);
                delete ghostedDms[id];
            }
            saveEntries();
            refreshGhostedBadge();
            modal.update(contents());
        },
    });
    if (modal.native) activeModal = modal;
}

function ghostIcon(info: GhostEntry): Equicord.UiNode {
    return { type: "icon", icon: ghost, size: 18, color: info.hasQuestion ? "#ff8000" : "default" };
}

interface DmMessage {
    id?: string;
    channel_id?: string;
    guild_id?: string;
    timestamp?: string;
    author?: { id?: string; bot?: boolean };
    content?: string;
}

function recordLatest(id: string, entry: GhostEntry): boolean {
    const messageId = entry.lastMessageId;
    if (!messageId || !/^\d+$/.test(messageId)) return false;
    const previous = ghostedDms[id];
    const cleared = clearedChannels.get(id);
    if (cleared && BigInt(messageId) <= BigInt(cleared)) return false;
    if (previous?.lastMessageId && BigInt(messageId) < BigInt(previous.lastMessageId)) return false;
    if (entry.authorId === accountId) {
        clearedChannels.set(id, messageId);
        delete ghostedDms[id];
        return Boolean(previous);
    }
    if (previous?.lastMessageId === messageId && previous.hasQuestion === entry.hasQuestion
        && previous.authorId === entry.authorId && previous.isBot === entry.isBot && previous.group === entry.group) return false;
    ghostedDms[id] = entry;
    return true;
}

function recordMessage(id: string, message: DmMessage, group: boolean): boolean {
    if (!message.author?.id || !message.id) return false;
    const timestamp = message.timestamp ? Date.parse(message.timestamp) : NaN;
    return recordLatest(id, {
        authorId: message.author.id,
        lastMessageId: message.id,
        lastMessageAt: Number.isFinite(timestamp) ? timestamp : Date.now(),
        hasQuestion: message.content?.includes("?") ?? false,
        isBot: Boolean(message.author.bot),
        group,
    });
}

function scanCachedDms(): void {
    if (!accountId) return;
    let changed = false;
    for (const { channel_id: id, id: messageId, ...entry } of equicord.stores.cachedDmSummaries()) {
        if (recordLatest(id, {
            ...entry,
            lastMessageId: messageId,
            lastMessageAt: Number(BigInt(messageId) >> 22n) + 1420070400000,
        })) changed = true;
    }
    for (const ch of ChannelStore.getChannels()) {
        const type = Number(ch?.type);
        if (type !== 1 && type !== 3) continue;
        const id = String(ch.id);
        const last = MessageStore.getMessages(id, 1).at(-1);
        if (last && recordMessage(id, last, type === 3)) changed = true;
    }
    if (changed) saveEntries();
}

function entriesChanged(): void {
    saveEntries();
    refreshGhostedBadge();
}

function removeMessages(id: string, deleted: string[]): void {
    const current = ghostedDms[id];
    const latest = current?.lastMessageId ?? clearedChannels.get(id);
    if (!latest || !deleted.includes(latest)) return;
    delete ghostedDms[id];
    if (!current) clearedChannels.delete(id);
    // Phoenix can still have the deleted message in its local cache during the event.
    const removed = new Set(deleted);
    const recent = MessageStore.getMessages(id, deleted.length + 1);
    const last = recent.findLast(message => !removed.has(message.id));
    if (last) recordMessage(id, last, current?.group ?? Number(ChannelStore.getChannel(id)?.type) === 3);
    entriesChanged();
}

function refreshGhostedBadge(): void {
    if (!started) return;
    refreshMemberListDecorators();
    clearTimeout(expiryTimer);
    expiryTimer = undefined;
    const entries = getActiveGhostedEntries();
    const oldest = entries.at(-1)?.[1];
    const maxAge = Number(settings.store.maxInactiveTimeMs);
    if (oldest && maxAge > 0) {
        // A month can exceed the timer range. Recheck at the longest supported delay.
        const delay = oldest.lastMessageAt + maxAge + 1 - Date.now();
        expiryTimer = setTimeout(refreshGhostedBadge, Math.max(1, Math.min(delay, 2_147_483_647)));
    }
    if (!removeIndicator) return;
    const count = entries.length;
    updateServerListElement("ghosted-counter", {
        tooltip: getTooltipText(entries),
        badge: count,
    });
    setUiExtensionHidden("server_list", "ghosted-counter", count === 0);
}

function syncIndicator(): void {
    if (!started) return;
    if (settings.store.showIndicator) {
        if (!removeIndicator) {
            removeIndicator = addServerListElement("ghosted-counter", {
                icon: ghost,
                label: "Ghosted DMs",
                tooltip: "No Ghosted Users",
                onClick: openGhosts,
            });
        }
    } else if (removeIndicator) {
        removeIndicator();
        removeIndicator = null;
    }
    refreshGhostedBadge();
}

definePlugin({
    name: "Ghosted",
    description: "A cute ghost will appear if you don't answer their DMs",
    tags: ["Chat", "Utility"],
    authors: [EquicordDevs.vei, Devs.sadan, EquicordDevs.justjxke, Devs.iamme],
    settings,
    contextMenus: {
        "gdm-context": (children, { channelId }) => {
            if (!channelId) return;
            const group = findGroupChildrenByChildId("leave", children, true)
                ?? children.find((rows): rows is Equicord.ContextMenuRow[] =>
                    Array.isArray(rows) && rows.some(row => row.label === "Leave Group"));
            const item = makeContextItem(channelId);
            if (group) group.unshift(item);
            else children.push([item]);
        },
        "user-context": patchDmContextMenu,
        "channel-context": patchDmContextMenu,
    },

    renderMemberListDecorator({ channel, type }) {
        if (type !== "dm" || !settings.store.showDmIcons || !channel?.id) return null;
        const id = String(channel.id);
        const info = ghostedDms[id];
        if (!info || !isActive(id, info)) return null;
        return {
            icon: ghost, size: 18, color: info.hasQuestion ? "#ff8000" : "default",
            tooltip: `Ghosted DM with ${getChannelDisplayName(id, info)}${info.hasQuestion ? " (asked a question)" : ""}`,
            onClick: openGhosts,
        };
    },

    renderNicknameIcon({ userId }) {
        if (!settings.store.showDmIcons) return null;
        const entry = getActiveGhostedEntries().find(([, info]) => info.authorId === userId);
        return entry && ghostIcon(entry[1]);
    },

    async start() {
        started = true;
        await loadAccount();
    },

    stop() {
        started = false;
        removeIndicator?.();
        removeIndicator = null;
        resetAccount();
    },

    onBeforeMessageSend(channelId: string) {
        if (channelId) clearChannelFromGhost(channelId);
    },

    gateway: {
        READY() {
            if (started) void loadAccount();
        },
        MESSAGE_CREATE(data: DmMessage) {
            const id = data.channel_id;
            if (!started || !id || data.guild_id || !accountId || UserStore.getCurrentUser()?.id !== accountId) return;
            if (recordMessage(id, data, Number(ChannelStore.getChannel(id)?.type) === 3)) entriesChanged();
        },
        MESSAGE_UPDATE(data: DmMessage) {
            if (!data.channel_id || !data.id || typeof data.content !== "string") return;
            const entry = ghostedDms[data.channel_id];
            if (entry?.lastMessageId !== data.id) return;
            const hasQuestion = data.content.includes("?");
            if (entry.hasQuestion === hasQuestion) return;
            entry.hasQuestion = hasQuestion;
            entriesChanged();
        },
        MESSAGE_DELETE(data: { channel_id: string; id: string }) {
            removeMessages(data.channel_id, [data.id]);
        },
        MESSAGE_DELETE_BULK(data: { channel_id: string; ids: string[] }) {
            removeMessages(data.channel_id, data.ids);
        },
        CHANNEL_DELETE(data: { id: string }) {
            clearedChannels.delete(data.id);
            if (!ghostedDms[data.id]) return;
            delete ghostedDms[data.id];
            entriesChanged();
        },
    },
});
