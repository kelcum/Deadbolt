import * as DataStore from "@api/DataStore";
import { addKeyListener, KeyboardEvent, removeKeyListener } from "@api/Keyboard";
import { draw, viewport } from "@api/Overlay";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, RelationshipStore, SelectedChannelStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openChannel, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const STORE_KEY = "RecentChannels_history";
const VISIBLE_ROWS = 9;
const ROW_HEIGHT = 44;
const LIST_WIDTH = 440;
const DM = 1;
const GROUP_DM = 3;
const THREADS = [10, 11, 12];

let history: string[] = [];
let ids: string[] = [];
let index = -1;

const settings = definePluginSettings({
    historySize: {
        type: OptionType.SLIDER,
        description: "How many recent channels to remember.",
        markers: [10, 20, 30, 40, 50],
        default: 20,
    },
    clear: {
        type: OptionType.COMPONENT,
        description: "Forget the channels you visited.",
        render: (): Equicord.UiNode => ({ type: "button", id: "recent-channels-clear", label: "Clear recent channels", variant: "danger", action: "clear" }),
        onAction() {
            history = [];
            DataStore.set(STORE_KEY, history);
            showToast?.("Recent channels cleared.", "success");
        },
    },
});

function remember(channelId: string | null) {
    if (!channelId || !ChannelStore.getChannel(channelId)) return;
    history = [channelId, ...history.filter(id => id !== channelId)].slice(0, settings.store.historySize);
    DataStore.set(STORE_KEY, history);
}

function describe(id: string) {
    const channel = ChannelStore.getChannel(id)!;
    const cdn = "https://cdn.discordapp.com";
    if (channel.type === DM) {
        const recipient = channel.recipients?.[0] ?? channel.recipient_ids?.[0];
        const userId = typeof recipient === "string" ? recipient : recipient?.id;
        const user = UserStore.getUser(userId);
        return { name: RelationshipStore.getRelationship(userId)?.nickname ?? user?.global_name ?? user?.username ?? "Direct Message", place: "Direct Message", icon: user?.avatar && `${cdn}/avatars/${userId}/${user.avatar}.png?size=64`, acronym: user?.username.slice(0, 2) ?? "@" };
    }
    if (channel.type === GROUP_DM) {
        const name: string = channel.name || (channel.recipients ?? channel.recipient_ids ?? []).map((r: any) => typeof r === "string" ? UserStore.getUser(r)?.username : r.username).filter(Boolean).join(", ");
        return { name, place: "Group DM", icon: channel.icon && `${cdn}/channel-icons/${id}/${channel.icon}.png?size=64`, acronym: name.slice(0, 2) };
    }
    const guild = GuildStore.getGuild(channel.guild_id);
    const icon = guild?.icon && `${cdn}/icons/${guild.id}/${guild.icon}.png?size=64`;
    const acronym: string = guild?.name.replace(/'s /g, " ").replace(/\w+/g, (word: string) => word[0]).replace(/\s/g, "").slice(0, 4) ?? "#";
    if (!THREADS.includes(channel.type)) return { name: `#${channel.name}`, place: guild?.name ?? "", icon, acronym };
    const parent = ChannelStore.getChannel(channel.parent_id);
    return { name: channel.name, place: [guild?.name, parent && `#${parent.name}`].filter(Boolean).join(" › "), icon, acronym };
}

const clip = (text: string) => text.length > 32 ? `${text.slice(0, 31)}…` : text;

function show() {
    const view = viewport();
    if (!view) return;
    const start = Math.max(0, Math.min(index - Math.floor(VISIBLE_ROWS / 2), ids.length - VISIBLE_ROWS));
    const rows = ids.slice(start, start + VISIBLE_ROWS);
    const x = (view.width - LIST_WIDTH) / 2;
    const top = (view.height - rows.length * ROW_HEIGHT) / 2;
    draw(rows.flatMap((id, i) => {
        const y = top + i * ROW_HEIGHT;
        const { name, place, icon, acronym } = describe(id);
        const color = start + i === index ? "#5865f2" : "#202225";
        const tiles = Array.from({ length: LIST_WIDTH / ROW_HEIGHT }, (_, tile) => ({ x: x + tile * ROW_HEIGHT, y, size: ROW_HEIGHT, color }));
        const picture: Equicord.OverlayItem = icon
            ? { x: x + 8, y: y + 6, size: 32, sprite: { url: icon, columns: 1, rows: 1, column: 0, row: 0 } }
            : { x: x + 12, y: y + 15, size: 13, text: acronym };
        return [...tiles, picture, { x: x + 52, y: y + 6, size: 15, text: clip(name) }, { x: x + 52, y: y + 26, size: 11, opacity: 0.7, text: clip(place) }];
    }));
}

function step(direction: 1 | -1) {
    if (index < 0) {
        const current = SelectedChannelStore.getChannelId();
        const known = [current, ...history.filter(id => id !== current)].filter((id): id is string => !!id && !!ChannelStore.getChannel(id));
        if (known.length < 2) return;
        ids = known;
        index = 0;
    }
    index = (index + direction + ids.length) % ids.length;
    show();
}

function finish(go: boolean) {
    if (index < 0) return;
    const id = ids[index];
    const moved = index > 0;
    index = -1;
    draw([]);
    if (go && moved) openChannel?.(id, ChannelStore.getChannel(id)?.guild_id);
}

function onKeyDown(e: KeyboardEvent) {
    if (index >= 0 && !e.ctrlKey && !e.metaKey) finish(false);
    if (e.key === "Escape" && index >= 0) {
        e.preventDefault();
        finish(false);
        return;
    }
    if (e.key !== "Tab" || e.altKey || !(e.ctrlKey || e.metaKey)) return;
    e.preventDefault();
    step(e.shiftKey ? -1 : 1);
}

function onKeyUp(e: KeyboardEvent) {
    if (e.key === "Control" || e.key === "Meta") finish(true);
}

definePlugin({
    name: "RecentChannels",
    description: "Hold Ctrl and press Tab to flip through the channels, threads and DMs you visited last, most recent first, and let go to open one.",
    tags: ["Organisation", "Utility"],
    authors: [DeadboltDevs.K3],
    settings,

    gateway: {
        "equicord:channel-select"({ channelId }: { channelId: string; }) {
            remember(channelId);
        },
    },

    async start() {
        addKeyListener("keydown", onKeyDown);
        addKeyListener("keyup", onKeyUp);
        const saved = (await DataStore.get<string[]>(STORE_KEY)) ?? [];
        history = [...new Set([...history, ...saved])].slice(0, settings.store.historySize);
        remember(SelectedChannelStore.getChannelId());
    },

    stop() {
        removeKeyListener("keydown", onKeyDown);
        removeKeyListener("keyup", onKeyUp);
        finish(false);
        history = [];
    },
});
