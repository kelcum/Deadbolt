const { definePlugin, stores, storage, messages, ui, native, userSettings } = equicord;

const STORAGE_KEY = "channelVisits";
const visits = new Map<string, number>();
let removeHeaderBtn: (() => void) | null = null;

function persistVisits(): void {
    const out: Record<string, number> = {};
    for (const [cid, count] of visits.entries()) {
        if (count > 0) out[cid] = count;
    }
    storage.set(STORAGE_KEY, out);
}

function recordVisit(channelId: string, weight = 1): void {
    if (!channelId) return;
    visits.set(channelId, (visits.get(channelId) ?? 0) + weight);
    persistVisits();
}

function seedFromFrecency(): void {
    const frec = userSettings.get<Record<string, any>>("guildAndChannelFrecency");
    const map = frec?.guildAndChannels;
    if (!map || typeof map !== "object") return;
    let changed = false;
    for (const [cid, entry] of Object.entries<any>(map)) {
        const uses = Number(entry?.totalUses ?? entry?.total_uses ?? 0);
        if (Number.isFinite(uses) && uses > (visits.get(cid) ?? 0)) {
            visits.set(cid, uses);
            changed = true;
        }
    }
    if (changed) persistVisits();
}

function formatChannelName(cid: string): string {
    const ch = stores.channel(cid);
    if (!ch) return `#${cid}`;
    if (ch.name) {
        const guild = ch.guild_id ? stores.guild(String(ch.guild_id)) : undefined;
        return guild?.name ? `#${ch.name} (${guild.name})` : `#${ch.name}`;
    }
    if (Array.isArray(ch.recipients) && ch.recipients.length > 0) {
        const names = ch.recipients
            .map((r: any) => {
                const uid = typeof r === "string" ? r : r?.id;
                const u = uid ? stores.user(String(uid)) : r;
                return u?.global_name || u?.username || String(uid ?? "Unknown");
            })
            .filter(Boolean);
        if (names.length) return `@${names.join(", ")}`;
    }
    return `#${cid}`;
}

function channelJumpUrl(cid: string): string {
    const ch = stores.channel(cid);
    const gid = ch?.guild_id ? String(ch.guild_id) : "@me";
    return `https://discord.com/channels/${gid}/${cid}`;
}

function getTopChannels(query: string): Array<[string, number]> {
    const lower = query.trim().toLowerCase();
    return Array.from(visits.entries())
        .filter(([cid]) => {
            if (!lower) return true;
            const ch = stores.channel(cid);
            const name = (ch?.name || formatChannelName(cid)).toLowerCase();
            return name.includes(lower);
        })
        .sort((a, b) => b[1] - a[1])
        .slice(0, 20);
}

definePlugin({
    name: "FrequentQuickSwitcher",
    description: "Rewrites and filters the quick switcher results to be your most frequent channels",
    tags: ["Shortcuts", "Servers"],
    authors: [{ name: "Samwich", id: "976176454511509554" }],

    start() {
        visits.clear();
        const saved = storage.get<Record<string, number>>(STORAGE_KEY, {});
        if (saved && typeof saved === "object") {
            for (const [cid, count] of Object.entries(saved)) {
                if (typeof count === "number" && Number.isFinite(count) && count > 0) {
                    visits.set(cid, count);
                }
            }
        }
        seedFromFrecency();
        removeHeaderBtn = ui.headerBar.add("frequent-quick-switcher", {
            icon: "icons/MagnifyingGlass.svg",
            tooltip: "Frequent Channels (Quick Switcher)",
            onClick() {
                const top = getTopChannels("");
                if (!top.length) {
                    native.showToast?.("FrequentQuickSwitcher: no frequent channels recorded yet.", "info");
                    return;
                }
                const lines = top.map(([cid, n], i) => `${i + 1}. ${formatChannelName(cid)} (${n} uses) — ${channelJumpUrl(cid)}`);
                const firstUrl = channelJumpUrl(top[0][0]);
                ui.modals.confirm({
                    title: "Frequent Quick Switcher",
                    body: `${lines.join("\n")}\n\nUse /topchannels [query] to filter.`,
                    confirmText: "Copy Top Channel Link",
                    onConfirm() {
                        native.copyToClipboard?.(firstUrl);
                        native.showToast?.(`Copied link to ${formatChannelName(top[0][0])}`, "success");
                    },
                });
            },
        });
    },

    stop() {
        removeHeaderBtn?.();
        removeHeaderBtn = null;
        visits.clear();
    },

    onBeforeMessageSend(channelId: string) {
        recordVisit(channelId, 1);
    },

    gateway: {
        READY() {
            seedFromFrecency();
        },
        MESSAGE_ACK(data: { channel_id?: string }) {
            if (data?.channel_id) recordVisit(String(data.channel_id), 1);
        },
        MESSAGE_CREATE(data: { channel_id?: string; author?: { id?: string } }) {
            const me = stores.me();
            if (me?.id && data?.author?.id === me.id && data.channel_id) {
                recordVisit(String(data.channel_id), 1);
            }
        },
        TYPING_START(data: { channel_id?: string; user_id?: string }) {
            const me = stores.me();
            if (me?.id && data?.user_id === me.id && data.channel_id) {
                recordVisit(String(data.channel_id), 1);
            }
        },
        VOICE_STATE_UPDATE(data: { channel_id?: string | null; user_id?: string }) {
            const me = stores.me();
            if (me?.id && data?.user_id === me.id && data.channel_id) {
                recordVisit(String(data.channel_id), 1);
            }
        },
    },

    commands: [
        {
            name: "topchannels",
            description: "List your most frequently used channels (optionally filtered by query)",
            usage: "/topchannels [query]",
            execute(ctx) {
                const query = ctx.rawArgs.trim();
                const top = getTopChannels(query);
                if (!top.length) {
                    messages.sendBotMessage(
                        ctx.channelId,
                        query ? `No frequent channels matching "${query}".` : "No frequent channels recorded yet.",
                    );
                    return { cancel: true };
                }
                const lines = top.map(([cid, n], i) => `${i + 1}. ${formatChannelName(cid)} (${n} uses)`);
                messages.sendBotMessage(ctx.channelId, `Most frequent channels:\n${lines.join("\n")}`);
                return { cancel: true };
            },
        },
    ],
});
