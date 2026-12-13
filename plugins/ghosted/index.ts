const { OptionType, definePlugin, definePluginSettings, dataStore, ui, stores, messages, native } = equicord;

const STORE_KEY = "Ghosted_unansweredDms";

interface GhostEntry {
    lastMessageAt: number;
    authorId: string;
    lastMessageId?: string;
    hasQuestion?: boolean;
    isBot?: boolean;
}

let ghostedDms: Record<string, GhostEntry> = {};
const clearedChannels = new Map<string, string>();
let removeIndicator: (() => void) | null = null;
const menuCleanups: (() => void)[] = [];
const dmIconCleanups: (() => void)[] = [];
let started = false;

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
            syncDmIcons();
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

function getChannelDisplayName(channelId: string, authorId?: string): string {
    const ch = stores.channel(channelId);
    if (ch && Number(ch.type) === 3) {
        return ch.name || "Unnamed Group";
    }
    const uid = authorId || (Array.isArray(ch?.recipients) ? (typeof ch.recipients[0] === "string" ? ch.recipients[0] : ch.recipients[0]?.id) : "");
    const u = uid ? stores.user(String(uid)) : undefined;
    return u?.global_name || u?.username || String(uid || channelId);
}

function formatMessageDate(ts: number): string {
    const date = new Date(ts);
    const month = String(date.getMonth() + 1).padStart(2, "0");
    const day = String(date.getDate()).padStart(2, "0");
    const year = String(date.getFullYear()).slice(-2);
    return `${month}/${day}/${year}`;
}

function getActiveGhostedEntries(): [string, GhostEntry][] {
    const maxMs = Number(settings.store.maxInactiveTimeMs ?? 0);
    const now = Date.now();
    return Object.entries(ghostedDms)
        .filter(([cid, info]) => {
            if (isExempt(cid)) return false;
            if (settings.store.ignoreBots && (info.isBot || stores.user(info.authorId)?.bot)) return false;
            if (settings.store.ignoreGroupDms && Number(stores.channel(cid)?.type) === 3) return false;
            if (maxMs > 0 && now - info.lastMessageAt > maxMs) return false;
            const clearedAt = clearedChannels.get(cid);
            if (clearedAt !== undefined && (!info.lastMessageId || clearedAt === info.lastMessageId)) return false;
            return true;
        })
        .sort((a, b) => b[1].lastMessageAt - a[1].lastMessageAt);
}

function formatGhostedLines(entries: [string, GhostEntry][]): string[] {
    return entries.map(([cid, info]) => {
        const name = getChannelDisplayName(cid, info.authorId);
        const dateStr = formatMessageDate(info.lastMessageAt);
        const qMark = info.hasQuestion ? " [?]" : "";
        return `${name}${qMark} (${dateStr}) — https://discord.com/channels/@me/${cid}`;
    });
}

function clearChannelFromGhost(channelId: string): boolean {
    const entry = ghostedDms[channelId];
    if (!entry) return false;
    if (entry.lastMessageId) clearedChannels.set(channelId, entry.lastMessageId);
    delete ghostedDms[channelId];
    void dataStore.set(STORE_KEY, ghostedDms);
    refreshGhostedBadge();
    return true;
}

function findDmChannelForUser(userId: string): string | undefined {
    for (const [cid, info] of Object.entries(ghostedDms)) {
        if (info.authorId === userId && Number(stores.channel(cid)?.type) !== 3) return cid;
    }
    for (const ch of stores.channels()) {
        if (Number(ch?.type) !== 1 || !Array.isArray(ch?.recipients)) continue;
        if (ch.recipients.some((r: any) => (typeof r === "string" ? r : r?.id) === userId)) {
            return String(ch.id);
        }
    }
    return undefined;
}

function getTooltipText(entries: [string, GhostEntry][]): string {
    if (entries.length === 0) return "No Ghosted Users";
    if (entries.length <= 5) {
        return entries.map(([cid, info]) => getChannelDisplayName(cid, info.authorId)).join(", ");
    }
    return `${entries.length} Ghosted Users`;
}

function syncDmIcons(): void {
    while (dmIconCleanups.length) dmIconCleanups.pop()?.();
    if (!started || !settings.store.showDmIcons) return;
    const entries = getActiveGhostedEntries();
    const seenUsers = new Set<string>();
    for (const [cid, info] of entries) {
        if (!info.authorId || seenUsers.has(info.authorId)) continue;
        seenUsers.add(info.authorId);
        const name = getChannelDisplayName(cid, info.authorId);
        dmIconCleanups.push(
            ui.nicknameIcons.add(
                `ghosted-dm-${cid}`,
                {
                    icon: "icons/ChatMarkUnread.svg",
                    tooltip: info.hasQuestion
                        ? `Ghosted DM with ${name} (asked a question)`
                        : `Ghosted DM with ${name}`,
                    color: info.hasQuestion ? "danger" : "default",
                    iconOnly: true,
                    onClick() {
                        ui.modals.confirm({
                            title: `Ghosted — ${name}`,
                            body: `Unanswered DM from ${name} (${formatMessageDate(info.lastMessageAt)}).\nhttps://discord.com/channels/@me/${cid}`,
                            confirmText: "Unghost",
                            onConfirm() {
                                clearChannelFromGhost(cid);
                                native.showToast?.(`Unghosted ${name}`, "success");
                            },
                        });
                    },
                },
                info.authorId,
            ),
        );
    }
}

function scanCachedDms(): void {
    const me = stores.me();
    if (!me?.id) return;
    let changed = false;
    for (const ch of stores.channels()) {
        const type = Number(ch?.type);
        if (type !== 1 && type !== 3) continue;
        const cid = String(ch.id);
        const recent = stores.messages(cid, 1);
        const last = recent[recent.length - 1];
        if (!last || !last.author?.id) continue;
        const authorId = String(last.author.id);
        if (authorId === me.id) {
            if (ghostedDms[cid]) {
                delete ghostedDms[cid];
                changed = true;
            }
            continue;
        }
        const messageId = last.id ? String(last.id) : undefined;
        const clearedAt = clearedChannels.get(cid);
        if (clearedAt !== undefined && (!messageId || clearedAt === messageId)) continue;
        if (!ghostedDms[cid] || ghostedDms[cid].lastMessageId !== messageId) {
            const ts = last.timestamp ? Date.parse(String(last.timestamp)) : NaN;
            ghostedDms[cid] = {
                lastMessageAt: Number.isFinite(ts) ? ts : Date.now(),
                authorId,
                lastMessageId: messageId,
                hasQuestion: typeof last.content === "string" && last.content.includes("?"),
                isBot: Boolean(last.author?.bot),
            };
            changed = true;
        }
    }
    if (changed) void dataStore.set(STORE_KEY, ghostedDms);
}

function refreshGhostedBadge(): void {
    syncDmIcons();
    if (!removeIndicator) return;
    const entries = getActiveGhostedEntries();
    const count = entries.length;
    const hasQuestion = entries.some(([, info]) => info.hasQuestion);
    ui.serverList.update("ghosted-counter", {
        label: count ? `DMs · ${count}` : "Ghosted DMs",
        tooltip: getTooltipText(entries),
        showLabel: count > 0,
        active: count > 0,
        color: hasQuestion ? "danger" : count > 0 ? "brand" : "default",
    });
    ui.setHidden("server_list", "ghosted-counter", count === 0);
}

function syncIndicator(): void {
    if (!started) return;
    if (settings.store.showIndicator) {
        if (!removeIndicator) {
            removeIndicator = ui.serverList.add("ghosted-counter", {
                icon: "icons/ChatMarkUnread.svg",
                label: "Ghosted DMs",
                tooltip: "No Ghosted Users",
                onClick() {
                    const entries = getActiveGhostedEntries();
                    if (!entries.length) {
                        native.showToast?.("Ghosted: no ghosts here!", "success");
                        return;
                    }
                    const lines = formatGhostedLines(entries);
                    native.copyToClipboard?.(`https://discord.com/channels/@me/${entries[0][0]}`);
                    ui.modals.confirm({
                        title: `Ghosted Users (${entries.length})`,
                        body: `${lines.join("\n")}\n\nCopied link to first unanswered DM.`,
                        confirmText: "Clear All",
                        onConfirm() {
                            for (const [cid, info] of entries) {
                                if (info.lastMessageId) clearedChannels.set(cid, info.lastMessageId);
                                delete ghostedDms[cid];
                            }
                            void dataStore.set(STORE_KEY, ghostedDms);
                            refreshGhostedBadge();
                            native.showToast?.("Ghosted: cleared all ghosted DMs", "success");
                        },
                    });
                },
            });
        }
        refreshGhostedBadge();
    } else if (removeIndicator) {
        removeIndicator();
        removeIndicator = null;
    }
}

definePlugin({
    name: "Ghosted",
    description: "A cute ghost will appear if you don't answer their DMs",
    tags: ["Chat", "Utility"],
    authors: [
        { name: "Vei", id: "239414094799699968" },
        { name: "sadan", id: "521819891141967883" },
        { name: "justjxke", id: "852558183087472640" },
        { name: "i am me", id: "984392761929256980" },
    ],
    settings,

    async start() {
        started = true;
        const saved = await dataStore.get<Record<string, GhostEntry>>(STORE_KEY);
        if (!started) return;
        if (saved && typeof saved === "object") ghostedDms = { ...saved };
        scanCachedDms();

        const unghostHandler = (event: Equicord.UiClickEvent) => {
            const channelId = event.channelId || (event.userId ? findDmChannelForUser(event.userId) : undefined);
            if (!channelId) {
                native.showToast?.("Ghosted: no DM channel in context", "info");
                return;
            }
            if (clearChannelFromGhost(channelId)) {
                native.showToast?.(`Unghosted ${getChannelDisplayName(channelId)}`, "success");
            } else {
                native.showToast?.("This DM is not currently ghosted.", "info");
            }
        };

        menuCleanups.push(
            ui.contextMenus.add("gdm-context", {
                icon: "icons/ChatCheck.svg",
                id: "ec-ghosted-clear",
                label: "Unghost",
                onClick: unghostHandler,
            }),
            ui.contextMenus.add("user-context", {
                icon: "icons/ChatCheck.svg",
                id: "ec-ghosted-clear",
                label: "Unghost",
                onClick: unghostHandler,
            }),
        );
        syncIndicator();
    },

    stop() {
        started = false;
        removeIndicator?.();
        removeIndicator = null;
        while (menuCleanups.length) menuCleanups.pop()?.();
        while (dmIconCleanups.length) dmIconCleanups.pop()?.();
        clearedChannels.clear();
    },

    onBeforeMessageSend(channelId: string, message: Equicord.OutgoingMessage) {
        if (!channelId || message.content?.trim().startsWith("/ghosted")) return;
        clearedChannels.delete(channelId);
        if (ghostedDms[channelId]) {
            delete ghostedDms[channelId];
            void dataStore.set(STORE_KEY, ghostedDms);
            refreshGhostedBadge();
        }
    },

    gateway: {
        READY() {
            scanCachedDms();
            refreshGhostedBadge();
        },
        MESSAGE_CREATE(data: Record<string, any>) {
            if (!data?.channel_id || data.guild_id) return;
            const channelId = String(data.channel_id);
            const me = stores.me();
            const authorId = String(data?.author?.id ?? "");
            if (!authorId) return;

            if (me?.id && authorId === me.id) {
                clearedChannels.delete(channelId);
                if (ghostedDms[channelId]) {
                    delete ghostedDms[channelId];
                    void dataStore.set(STORE_KEY, ghostedDms);
                    refreshGhostedBadge();
                }
                return;
            }

            const messageId = data.id ? String(data.id) : undefined;
            const clearedAt = clearedChannels.get(channelId);
            if (clearedAt !== undefined && messageId && clearedAt !== messageId) {
                clearedChannels.delete(channelId);
            } else if (clearedAt !== undefined && (!messageId || clearedAt === messageId)) {
                return;
            }

            if (isExempt(channelId)) return;
            if (settings.store.ignoreBots && data?.author?.bot) return;
            const ch = stores.channel(channelId);
            if (settings.store.ignoreGroupDms && Number(ch?.type) === 3) return;

            const ts = data.timestamp ? Date.parse(String(data.timestamp)) : NaN;
            ghostedDms[channelId] = {
                lastMessageAt: Number.isFinite(ts) ? ts : Date.now(),
                authorId,
                lastMessageId: messageId,
                hasQuestion: typeof data.content === "string" && data.content.includes("?"),
                isBot: Boolean(data?.author?.bot),
            };
            void dataStore.set(STORE_KEY, ghostedDms);
            refreshGhostedBadge();
        },
    },

    commands: [
        {
            name: "ghosted",
            description: "List or clear unanswered DMs waiting on a reply from you",
            usage: "/ghosted [clear [channelId]]",
            execute(ctx) {
                const sub = (ctx.args[0] || "").toLowerCase();
                if (sub === "clear" || sub === "unghost") {
                    const targetId = ctx.args[1]?.replace(/\D/g, "") || "";
                    if (targetId) {
                        const cleared = clearChannelFromGhost(targetId);
                        messages.sendBotMessage(ctx.channelId, cleared ? `Unghosted DM ${targetId}.` : `DM ${targetId} is not ghosted.`);
                    } else {
                        const entries = getActiveGhostedEntries();
                        for (const [cid, info] of entries) {
                            if (info.lastMessageId) clearedChannels.set(cid, info.lastMessageId);
                            delete ghostedDms[cid];
                        }
                        void dataStore.set(STORE_KEY, ghostedDms);
                        refreshGhostedBadge();
                        messages.sendBotMessage(ctx.channelId, `Cleared ${entries.length} ghosted DM(s).`);
                    }
                    return { cancel: true };
                }
                const entries = getActiveGhostedEntries();
                if (!entries.length) {
                    messages.sendBotMessage(ctx.channelId, "No ghosted DMs! You're all caught up.");
                    return { cancel: true };
                }
                const lines = formatGhostedLines(entries);
                messages.sendBotMessage(ctx.channelId, `Ghosted DMs (${entries.length}):\n${lines.join("\n")}`);
                return { cancel: true };
            },
        },
    ],
});
