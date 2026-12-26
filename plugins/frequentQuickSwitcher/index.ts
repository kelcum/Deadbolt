import * as DataStore from "@api/DataStore";
import { addKeyListener, KeyboardEvent, removeKeyListener } from "@api/Keyboard";
import { isPluginEnabled } from "@api/PluginManager";
import { ChannelStore, FrecencyStore, GuildStore, UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openChannel } from "@utils/native";
import definePlugin from "@utils/types";
import { loadTags, openDmForUser, queryTaggedUsers } from "../friendTags/search";

const STORE_KEY = "equicord-frequent-quick-switcher-counts";
const MAX_RESULTS = 20;

let counts: Record<string, number> = {};
let active = false;
let saveTimer: number | undefined;

function scheduleSave(): void {
    if (saveTimer !== undefined) clearTimeout(saveTimer);
    saveTimer = setTimeout(() => {
        saveTimer = undefined;
        void DataStore.set(STORE_KEY, counts);
    }, 1000);
}

function recordVisit(channelId: string | undefined): void {
    if (!active || !channelId || !/^\d{16,20}$/.test(channelId)) return;
    counts[channelId] = (counts[channelId] ?? 0) + 1;
    scheduleSave();
}

function formatChannelLabel(channel: Record<string, any>): { title: string; subtitle: string; } {
    if (channel.guild_id) {
        const guild = GuildStore.getGuild(String(channel.guild_id));
        return {
            title: `#${channel.name || channel.id}`,
            subtitle: guild?.name ? String(guild.name) : `Server ${channel.guild_id}`,
        };
    }
    if (channel.name) {
        return { title: String(channel.name), subtitle: "Group DM" };
    }
    const recipients: any[] = Array.isArray(channel.recipients) ? channel.recipients : [];
    const names = recipients
        .map(r => r?.global_name || r?.username || (typeof r === "string" ? UserStore.getUser(r)?.username : undefined))
        .filter(Boolean);
    return {
        title: names.length ? names.join(", ") : `DM ${channel.id}`,
        subtitle: recipients.length > 1 ? "Group DM" : "Direct Message",
    };
}

function getFrequentChannels(synced: Equicord.FrecencySettings | undefined) {
    const visits = { ...counts };
    for (const [id, item] of Object.entries(synced?.guildAndChannelFrecency?.guildAndChannels ?? {})) {
        if (item.totalUses > 0) visits[id] = item.totalUses;
    }
    const out: { id: string; title: string; subtitle: string; uses: number; }[] = [];
    for (const [id, uses] of Object.entries(visits)) {
        if (!uses || uses <= 0) continue;
        const ch = ChannelStore.getChannel(id);
        if (!ch) continue;
        const { title, subtitle } = formatChannelLabel(ch);
        out.push({ id, title, subtitle, uses });
    }
    out.sort((a, b) => b.uses - a.uses || a.title.localeCompare(b.title));
    return out;
}

let picker: Equicord.CustomModalHandle | undefined;

function openFrequentSwitcher(): void {
    if (picker) return;
    let query = "";
    let closed = false;
    const synced = FrecencyStore.getCurrentValue();
    let channels = getFrequentChannels(synced);
    let tags: Record<string, string[]> | undefined;
    const buildBody = (): Equicord.UiNode => {
        const q = query.trim().toLowerCase();
        const tagged = q.startsWith("&") ? tags : undefined;
        const results = tagged
            ? queryTaggedUsers(tagged, q === "&" ? "" : q).slice(0, MAX_RESULTS).map(item => ({
                id: item.userId,
                label: `${item.label} · ${item.tags.map(tag => "&" + tag).join(", ")}`,
            }))
            : channels.filter(item => item.title.toLowerCase().includes(q) || item.subtitle.toLowerCase().includes(q))
                .slice(0, MAX_RESULTS).map(item => ({
                    id: item.id,
                    label: `${item.title} · ${item.subtitle} (${item.uses})`,
                }));
        const rows: Equicord.UiNode[] = results.length
            ? results.map(item => ({
                type: "button",
                id: `fqs-open-${item.id}`,
                label: item.label,
                variant: "secondary",
                action: tagged ? `dm:${item.id}` : `open:${item.id}`,
            }))
            : [{
                type: "text",
                text: tagged ? "No matching tagged users." : query || Object.keys(counts).length
                    ? "No frequent channels match that filter."
                    : "Visit channels to build your frequent channels list.",
                color: "muted",
            }];
        return {
            type: "stack",
            gap: 8,
            children: [
                { type: "input", id: "fqs-query", value: query, placeholder: tags ? "Filter channels or search &tags..." : "Filter frequent channels...", action: "query" },
                { type: "scroll", maxHeight: 340, gap: 6, children: rows },
            ],
        };
    };

    const modal = openModal({
        title: "Frequent Channels",
        size: "md",
        body: buildBody(),
        onClose() {
            closed = true;
            if (picker === modal) picker = undefined;
        },
        onAction(action, value) {
            if (action === "query") {
                query = value ?? "";
                modal.update({ body: buildBody() });
            } else if (tags && action.startsWith("dm:")) {
                modal.close();
                void openDmForUser(action.slice(3));
            } else if (action.startsWith("open:")) {
                const id = action.slice(5);
                const ch = ChannelStore.getChannel(id);
                if (ch) {
                    openChannel?.(id, ch.guild_id ? String(ch.guild_id) : null);
                    modal.close();
                }
            }
        },
    });
    if (!modal.native) return;
    picker = modal;
    if (isPluginEnabled("FriendTags")) {
        void loadTags().then(value => {
            if (closed || !active) return;
            tags = value;
            modal.update({ body: buildBody() });
        });
    }
    if (!synced) {
        void FrecencyStore.load().then(value => {
            if (closed || !active) return;
            channels = getFrequentChannels(value);
            modal.update({ body: buildBody() });
        }).catch(() => {});
    }
}

function handleKeydown(e: KeyboardEvent): void {
    if (e.textInputFocused || e.code !== "KeyK" || !(e.ctrlKey || e.metaKey) || e.altKey) return;
    e.preventDefault();
    if (!e.repeat) openFrequentSwitcher();
}

definePlugin({
    name: "FrequentQuickSwitcher",
    description: "Rewrites and filters the quick switcher results to be your most frequent channels",
    tags: ["Shortcuts", "Servers"],
    authors: [Devs.Samwich],

    toolboxActions: {
        "Open Frequent Channels": () => openFrequentSwitcher(),
    },

    headerBarButton: {
        icon: "icons/Clock.svg",
        render: () => ({
            icon: "icons/Clock.svg",
            label: "Frequent Channels",
            tooltip: "Frequent Channels (Ctrl+K)",
            onClick: openFrequentSwitcher,
        }),
    },

    async start() {
        counts = {};
        active = true;
        addKeyListener("keydown", handleKeydown);
        const saved = await DataStore.get<Record<string, number>>(STORE_KEY);
        if (!active) return;
        if (saved && typeof saved === "object") {
            for (const [id, uses] of Object.entries(saved)) {
                if (/^\d{16,20}$/.test(id) && typeof uses === "number" && uses > 0) {
                    counts[id] = (counts[id] ?? 0) + uses;
                }
            }
        }
    },

    stop() {
        active = false;
        picker?.close();
        picker = undefined;
        removeKeyListener("keydown", handleKeydown);
        if (saveTimer !== undefined) {
            clearTimeout(saveTimer);
            saveTimer = undefined;
            void DataStore.set(STORE_KEY, counts);
        }
    },

    gateway: {
        "equicord:channel-select"(data: { channelId?: string; }) {
            recordVisit(data?.channelId);
        },
        MESSAGE_CREATE(data: Record<string, any>) {
            const me = UserStore.getCurrentUser();
            if (me?.id && data?.author?.id === me.id && data?.channel_id) {
                recordVisit(String(data.channel_id));
            }
        },
    },
});
