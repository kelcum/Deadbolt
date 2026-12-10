const { OptionType, definePlugin, definePluginSettings, ui, stores, native } = equicord;

const SLOT_ID = "typing-tweaks";
const TYPING_TTL_MS = 10_000;

interface TypingEntry {
    expiresAt: number;
    nick?: string;
}

const activeTypers = new Map<string, Map<string, TypingEntry>>();
let removeSlot: (() => void) | null = null;
let pruneTimer: number | undefined;

const settings = definePluginSettings({
    showAvatars: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show avatars in the typing indicator",
        onChange: updateSlotMeta,
    },
    showRoleColors: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in the typing indicator",
        onChange: updateSlotMeta,
    },
    alternativeFormatting: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show a more useful message when several users are typing",
        onChange: updateSlotMeta,
    },
    amITyping: {
        type: OptionType.BOOLEAN,
        default: false,
        restartNeeded: true,
        description: "Shows you if other people can see you typing",
        onChange: updateSlotMeta,
    },
});

function shouldIncludeUser(uid: string): boolean {
    if (!uid) return false;
    const rel = stores.relationship(uid);
    if (rel?.type === 2 || rel?.user_ignored) return false;
    const myId = stores.me()?.id;
    if (myId && uid === myId) return settings.store.amITyping;
    return true;
}

function getCurrentTypers(channelId: string): string[] {
    const channelMap = activeTypers.get(channelId);
    if (!channelMap) return [];
    const now = Date.now();
    const names: string[] = [];
    for (const [uid, entry] of channelMap.entries()) {
        if (entry.expiresAt <= now) {
            channelMap.delete(uid);
            continue;
        }
        if (!shouldIncludeUser(uid)) continue;
        if (entry.nick) {
            names.push(entry.nick);
        } else {
            const user = stores.user(uid);
            names.push(user?.global_name || user?.username || uid);
        }
    }
    if (channelMap.size === 0) activeTypers.delete(channelId);
    return names;
}

function getAllActiveTypers(): string[] {
    const names: string[] = [];
    const seen = new Set<string>();
    for (const cid of activeTypers.keys()) {
        for (const name of getCurrentTypers(cid)) {
            if (!seen.has(name)) {
                seen.add(name);
                names.push(name);
            }
        }
    }
    return names;
}

function formatTypingLine(names: string[]): string {
    if (names.length === 0) return "Currently typing: nobody in this channel";
    if (names.length === 1) return `${names[0]} is typing...`;
    if (names.length === 2) return `${names[0]} and ${names[1]} are typing...`;
    if (names.length === 3) return `${names[0]}, ${names[1]}, and ${names[2]} are typing...`;
    if (settings.store.alternativeFormatting) {
        return `${names[0]}, ${names[1]}, and ${names.length - 2} others are typing...`;
    }
    return "Several people are typing...";
}

function pruneAllExpired(): void {
    const now = Date.now();
    for (const [cid, channelMap] of activeTypers.entries()) {
        for (const [uid, entry] of channelMap.entries()) {
            if (entry.expiresAt <= now) channelMap.delete(uid);
        }
        if (channelMap.size === 0) activeTypers.delete(cid);
    }
}

function slotMeta(): Omit<Equicord.UiSlotMeta, "onClick"> {
    pruneAllExpired();
    const activeNames = getAllActiveTypers();
    const hasTypers = activeNames.length > 0;
    return {
        icon: "icons/Keyboard.svg",
        label: "Typing Tweaks",
        tooltip: hasTypers ? formatTypingLine(activeNames) : "Typing Tweaks",
        active: hasTypers,
        color: hasTypers ? "brand" : "default",
        showAvatars: settings.store.showAvatars,
        showRoleColors: settings.store.showRoleColors,
        alternativeFormatting: settings.store.alternativeFormatting,
        amITyping: settings.store.amITyping,
    };
}

function updateSlotMeta(): void {
    ui.chatButtons.update(SLOT_ID, slotMeta());
}

definePlugin({
    name: "TypingTweaks",
    description: "Show avatars and role colours in the typing indicator",
    tags: ["Appearance", "Customisation"],
    authors: [
        { name: "zt", id: "289556910426816513" },
        { name: "sadan", id: "521819891141967883" },
        { name: "MrDiamond", id: "523338295644782592" },
    ],
    settings,

    start() {
        removeSlot = ui.chatButtons.add(SLOT_ID, {
            ...slotMeta(),
            onClick(event) {
                const typers = event.channelId ? getCurrentTypers(event.channelId) : [];
                const statusLines = [
                    formatTypingLine(typers),
                    "",
                    `Show Avatars: ${settings.store.showAvatars ? "On" : "Off"}`,
                    `Show Role Colors: ${settings.store.showRoleColors ? "On" : "Off"}`,
                    `Alternative Formatting: ${settings.store.alternativeFormatting ? "On" : "Off"}`,
                    `Am I Typing: ${settings.store.amITyping ? "On" : "Off"}`,
                ];
                ui.modals.confirm({
                    title: "Typing Tweaks",
                    body: statusLines.join("\n"),
                    confirmText: settings.store.alternativeFormatting ? "Disable Alt Formatting" : "Enable Alt Formatting",
                    onConfirm() {
                        settings.store.alternativeFormatting = !settings.store.alternativeFormatting;
                        updateSlotMeta();
                        native.showToast?.(
                            `TypingTweaks: alternative formatting ${settings.store.alternativeFormatting ? "enabled" : "disabled"}.`,
                            "info",
                        );
                    },
                });
            },
        });
        pruneTimer = setInterval(() => {
            if (activeTypers.size > 0) updateSlotMeta();
        }, 3000);
    },

    stop() {
        clearInterval(pruneTimer);
        pruneTimer = undefined;
        removeSlot?.();
        removeSlot = null;
        activeTypers.clear();
    },

    onBeforeRestRequest(request) {
        if (request.method !== "POST") return;
        const m = request.url.match(/^\/channels\/(\d+)\/typing(?:\?|$)/);
        if (!m) return;
        const myId = stores.me()?.id;
        if (!myId) return;
        const channelId = m[1];
        let channelMap = activeTypers.get(channelId);
        if (!channelMap) {
            channelMap = new Map<string, TypingEntry>();
            activeTypers.set(channelId, channelMap);
        }
        channelMap.set(myId, { expiresAt: Date.now() + TYPING_TTL_MS });
        updateSlotMeta();
    },

    gateway: {
        TYPING_START(data: Record<string, any>) {
            const channelId = data?.channel_id ? String(data.channel_id) : "";
            const userId = data?.user_id ? String(data.user_id) : "";
            if (!channelId || !userId) return;
            const nick = typeof data?.member?.nick === "string" && data.member.nick
                ? data.member.nick
                : (typeof data?.member?.user?.global_name === "string" && data.member.user.global_name
                    ? data.member.user.global_name
                    : undefined);
            let channelMap = activeTypers.get(channelId);
            if (!channelMap) {
                channelMap = new Map<string, TypingEntry>();
                activeTypers.set(channelId, channelMap);
            }
            channelMap.set(userId, { expiresAt: Date.now() + TYPING_TTL_MS, nick });
            updateSlotMeta();
        },
        MESSAGE_CREATE(data: Record<string, any>) {
            const channelId = data?.channel_id ? String(data.channel_id) : "";
            const userId = data?.author?.id ? String(data.author.id) : "";
            if (!channelId || !userId) return;
            if (activeTypers.get(channelId)?.delete(userId)) {
                if (activeTypers.get(channelId)?.size === 0) activeTypers.delete(channelId);
                updateSlotMeta();
            }
        },
    },
});
