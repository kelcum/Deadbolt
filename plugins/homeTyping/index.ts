const { definePlugin, ui, stores, native } = equicord;

let removeSlot: (() => void) | null = null;
const dmTypers = new Map<string, { channelId: string; userId: string; expiresAt: number; timer: number; }>();

function clearAllTypers(): void {
    for (const info of dmTypers.values()) {
        clearTimeout(info.timer);
    }
    dmTypers.clear();
}

function refreshTypingIndicator(): void {
    if (!removeSlot) return;
    const now = Date.now();
    for (const [key, info] of dmTypers.entries()) {
        if (info.expiresAt <= now) {
            clearTimeout(info.timer);
            dmTypers.delete(key);
        }
    }
    const count = dmTypers.size;
    ui.serverList.update("home-typing", {
        icon: "icons/ChatDots.svg",
        tooltip: count ? `DM Typing (${count} active)` : "DM Typing",
        active: count > 0,
        color: count > 0 ? "brand" : "default",
    });
}

definePlugin({
    name: "HomeTyping",
    description: "Changes the home button to a typing indicator if someone in your dms is typing",
    tags: ["Chat"],
    authors: [{ name: "Samwich", id: "976176454511509554" }],

    start() {
        removeSlot = ui.serverList.add("home-typing", {
            icon: "icons/ChatDots.svg",
            tooltip: "DM Typing",
            active: false,
            color: "default",
            onClick() {
                refreshTypingIndicator();
                const activeTypers = Array.from(dmTypers.values()).map(({ userId, channelId }) => ({
                    userId,
                    channelId,
                }));
                if (!activeTypers.length) {
                    native.showToast?.("HomeTyping: nobody is currently typing in your DMs", "info");
                    return;
                }
                const firstUrl = `https://discord.com/channels/@me/${activeTypers[0].channelId}`;
                native.copyToClipboard?.(firstUrl);
                const lines = activeTypers.map(({ userId, channelId }) => {
                    const u = stores.user(userId);
                    const name = u?.global_name || u?.username || userId;
                    return `• ${name} — https://discord.com/channels/@me/${channelId}`;
                });
                ui.modals.alert(
                    `HomeTyping — ${activeTypers.length} Active DM Typer(s)`,
                    `${lines.join("\n")}\n\nCopied link to ${firstUrl}.`,
                );
            },
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
        clearAllTypers();
    },

    gateway: {
        TYPING_START(data: Record<string, any>) {
            const cid = data?.channel_id ? String(data.channel_id) : "";
            const uid = data?.user_id ? String(data.user_id) : "";
            const myId = stores.me()?.id ? String(stores.me()?.id) : "";
            if (!cid || !uid || uid === myId || data.guild_id) return;
            const ch = stores.channel(cid);
            if (ch?.guild_id) return;
            if (ch && ch.type !== 1 && ch.type !== 3) return;

            const key = `${cid}:${uid}`;
            const prev = dmTypers.get(key);
            if (prev) clearTimeout(prev.timer);

            const timer = setTimeout(() => {
                dmTypers.delete(key);
                refreshTypingIndicator();
            }, 10_200);

            dmTypers.set(key, { channelId: cid, userId: uid, expiresAt: Date.now() + 10_000, timer });
            refreshTypingIndicator();
        },
        MESSAGE_CREATE(data: Record<string, any>) {
            const uid = data?.author?.id ? String(data.author.id) : "";
            const cid = data?.channel_id ? String(data.channel_id) : "";
            const key = `${cid}:${uid}`;
            const existing = dmTypers.get(key);
            if (existing) {
                clearTimeout(existing.timer);
                dmTypers.delete(key);
                refreshTypingIndicator();
            }
        },
        CHANNEL_DELETE(data: Record<string, any>) {
            const cid = data?.id ? String(data.id) : "";
            if (!cid) return;
            let changed = false;
            for (const [key, info] of dmTypers.entries()) {
                if (info.channelId === cid) {
                    clearTimeout(info.timer);
                    dmTypers.delete(key);
                    changed = true;
                }
            }
            if (changed) refreshTypingIndicator();
        },
        READY() {
            clearAllTypers();
            refreshTypingIndicator();
        },
    },
});
