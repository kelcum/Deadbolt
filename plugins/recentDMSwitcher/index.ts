const { OptionType, definePlugin, definePluginSettings, dataStore, stores, messages, native, ui, styles } = equicord;

const STORAGE_KEY = "RecentDMSwitcher_history";
const LEGACY_STORAGE_KEY = "RDMSwitch_history";
const STYLE_ID = "recent-dm-switcher";
const STYLE_CSS = `.vc-rdms-background {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    width: 168px;
    height: 95px;
    border-radius: 10px;
    background: var(--background-floating);
}
.vc-rdms-avatar {
    width: 48px;
    height: 48px;
    border-radius: 50%;
    background-size: cover;
}
.vc-rdms-name {
    margin-top: 8px;
    color: var(--text-strong);
    font-size: 12px;
    max-width: 152px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    text-align: center;
}`;

let recentDmIds: string[] = [];
let cycleIndex = -1;
let running = false;
let removeHeaderBtn: (() => void) | undefined;
let removeStyle: (() => void) | undefined;

const settings = definePluginSettings({
    visualStyle: {
        type: OptionType.SELECT,
        description: "Visual indicator style while cycling",
        options: [
            { label: "Overlay (Alt+Tab style)", value: "overlay", default: true },
            { label: "Toast (status message)", value: "toast" },
            { label: "Off", value: "off" },
        ],
    },
    overlayMode: {
        type: OptionType.SELECT,
        description: "Overlay content",
        options: [
            { label: "Row of recent", value: "row", default: true },
            { label: "Current only", value: "current" },
        ],
    },
    amountOfUsers: {
        type: OptionType.SLIDER,
        description: "Number of users to show in overlay",
        markers: [10, 20, 30, 40, 50],
        default: 20,
    },
    overlayRowLength: {
        type: OptionType.SLIDER,
        description: "Number of recent DMs to show in row",
        markers: [3, 4, 5, 6, 7],
        default: 5,
    },
    overlayShowAvatars: {
        type: OptionType.BOOLEAN,
        description: "Show avatars in overlay",
        default: true,
    },
    toastDurationMs: {
        type: OptionType.SLIDER,
        description: "Toast hide delay (ms)",
        markers: [300, 500, 600, 800, 1000, 1500, 2000],
        default: 600,
    },
    clearRdms: {
        type: OptionType.COMPONENT,
        description: "Testing utility: Clear RDMS list",
        render(): Equicord.UiNode {
            return {
                type: "button",
                id: "clear-rdms",
                label: "Clear RDMS History",
                variant: "danger",
                action: "clear",
            };
        },
        onAction(action: string) {
            if (action === "clear") {
                recentDmIds = [];
                cycleIndex = -1;
                void dataStore.set(STORAGE_KEY, []);
                native.showToast?.("Cleared RDMS history", "success");
            }
        },
    },
});

function isDmChannel(ch: Record<string, any> | undefined): boolean {
    if (!ch) return false;
    if (typeof ch.type === "number") return ch.type === 1 || ch.type === 3;
    return !ch.guild_id;
}

function formatDmName(id: string): string {
    const ch = stores.channel(id);
    if (!ch) return id;
    if (ch.name) return String(ch.name);
    if (Array.isArray(ch.recipients) && ch.recipients.length > 0) {
        const names = ch.recipients
            .map((r: any) => {
                const uid = typeof r === "string" ? r : String(r?.id ?? "");
                const rel = uid ? stores.relationship(uid) : undefined;
                if (typeof rel?.nickname === "string" && rel.nickname.trim()) return rel.nickname.trim();
                if (typeof r === "string") {
                    const u = stores.user(r);
                    return u?.global_name || u?.username || r;
                }
                return r?.global_name || r?.username || r?.id || "";
            })
            .filter(Boolean);
        if (names.length) return names.join(", ");
    }
    return ch.type === 3 ? "Group DM" : "DM";
}

function sanitizeIds(ids: string[]): string[] {
    const limit = Math.max(1, Number(settings.store.amountOfUsers) || 20);
    const seen = new Set<string>();
    const out: string[] = [];
    for (const id of ids) {
        if (!id || seen.has(id)) continue;
        seen.add(id);
        out.push(id);
        if (out.length >= limit) break;
    }
    return out;
}

function touchDm(channelId: string): void {
    const ch = stores.channel(channelId);
    if (!isDmChannel(ch)) return;
    recentDmIds = sanitizeIds([channelId, ...recentDmIds.filter(id => id !== channelId)]);
    void dataStore.set(STORAGE_KEY, recentDmIds);
}

function formatRecentLines(): string[] {
    const limit = Math.max(1, Number(settings.store.amountOfUsers) || 20);
    return recentDmIds.slice(0, limit).map((id, idx) => `${idx + 1}. ${formatDmName(id)} (https://discord.com/channels/@me/${id})`);
}

function stepCycle(direction: 1 | -1): string | null {
    const total = recentDmIds.length;
    if (!total) return null;
    if (cycleIndex < 0 || cycleIndex >= total) {
        cycleIndex = direction === 1 ? 0 : total - 1;
    } else {
        cycleIndex = (cycleIndex + direction + total) % total;
    }
    const targetId = recentDmIds[cycleIndex];
    const name = formatDmName(targetId);
    const visualStyle = settings.store.visualStyle;
    if (visualStyle === "toast") {
        native.showToast?.(`Switching to: ${name}`, "info");
    } else if (visualStyle === "overlay") {
        const mode = settings.store.overlayMode;
        const rowLen = Math.max(3, Math.min(7, Number(settings.store.overlayRowLength) || 5));
        if (mode === "current") {
            ui.modals.alert("Recent DM Switcher", `> ${name}\nhttps://discord.com/channels/@me/${targetId}`);
        } else {
            const page = Math.floor(cycleIndex / rowLen);
            const slice = recentDmIds.slice(page * rowLen, (page + 1) * rowLen);
            const body = slice
                .map(id => `${id === targetId ? "▶ " : "  "}${formatDmName(id)}`)
                .join("\n");
            ui.modals.alert(`Recent DMs (Page ${page + 1})`, body);
        }
    }
    return targetId;
}

definePlugin({
    name: "RecentDMSwitcher",
    description: "Ctrl+Tab between most recently used DMs (Ctrl+Shift+Tab reverse)",
    tags: ["Chat", "Utility"],
    authors: [{ name: "mmeta", id: "297075664530440192" }],
    settings,

    async start() {
        running = true;
        removeStyle = styles.register(STYLE_ID, STYLE_CSS);
        removeHeaderBtn = ui.headerBar.add("recent-dm-switcher", {
            icon: "icons/Chat.svg",
            tooltip: "Recent DMs",
            color: "default",
            onClick() {
                const lines = formatRecentLines();
                ui.modals.alert(
                    `Recent DMs (${recentDmIds.length})`,
                    lines.length ? lines.join("\n") : "No recent DMs recorded yet.",
                );
            },
        });
        const saved = (await dataStore.get<string[]>(STORAGE_KEY)) ?? (await dataStore.get<string[]>(LEGACY_STORAGE_KEY));
        if (!running) return;
        if (Array.isArray(saved)) {
            const cleaned = saved.filter((x): x is string => typeof x === "string");
            recentDmIds = sanitizeIds([...recentDmIds, ...cleaned]);
        }
    },

    stop() {
        running = false;
        removeStyle?.();
        removeStyle = undefined;
        removeHeaderBtn?.();
        removeHeaderBtn = undefined;
        recentDmIds = [];
        cycleIndex = -1;
    },

    onBeforeMessageSend(channelId: string) {
        if (channelId) touchDm(channelId);
    },

    gateway: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (typeof data?.channel_id === "string" && !data.guild_id) {
                touchDm(data.channel_id);
            }
        },
        CHANNEL_DELETE(data: Record<string, any>) {
            const id = typeof data?.id === "string" ? data.id : "";
            if (!id) return;
            const next = recentDmIds.filter(x => x !== id);
            if (next.length !== recentDmIds.length) {
                recentDmIds = next;
                if (cycleIndex >= recentDmIds.length) cycleIndex = -1;
                void dataStore.set(STORAGE_KEY, recentDmIds);
            }
        },
    },

    commands: [
        {
            name: "recentdms",
            description: "List, cycle, or clear your most recently used DM channels",
            usage: "/recentdms [next|prev|clear]",
            execute(ctx) {
                const sub = (ctx.args[0] || "").toLowerCase();
                if (sub === "clear") {
                    recentDmIds = [];
                    cycleIndex = -1;
                    void dataStore.set(STORAGE_KEY, []);
                    messages.sendBotMessage(ctx.channelId, "Cleared recent DM history.");
                    return { cancel: true };
                }
                if (sub === "next" || sub === "prev") {
                    const id = stepCycle(sub === "prev" ? -1 : 1);
                    if (!id) {
                        messages.sendBotMessage(ctx.channelId, "No recent DMs recorded yet.");
                    } else {
                        messages.sendBotMessage(ctx.channelId, `Selected DM: ${formatDmName(id)} (https://discord.com/channels/@me/${id})`);
                    }
                    return { cancel: true };
                }
                const lines = formatRecentLines();
                if (!lines.length) {
                    messages.sendBotMessage(ctx.channelId, "No recent DMs recorded yet.");
                    return { cancel: true };
                }
                messages.sendBotMessage(ctx.channelId, lines.join("\n"));
                return { cancel: true };
            },
        },
    ],
});
