import { addKeyListener, KeyboardEvent, removeKeyListener } from "@api/Keyboard";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, MessageStore, SelectedChannelStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openChannel, showToast } from "@utils/native";
import { formatDateTime } from "@utils/text";
import definePlugin, { OptionType } from "@utils/types";

import { timestampFromSnowflake } from "../shared/snowflake";

type Message = Record<string, any>;

const MAX_SEEN_PER_CHANNEL = 20_000;
const MAX_CACHED_CHANNELS = 12;
const MAX_LISTED = 60;

const settings = definePluginSettings({
    keybind: {
        type: OptionType.SELECT,
        description: "Shortcut that opens QuickFind",
        options: [
            { label: "Ctrl+Shift+F", value: "ctrl+shift+f", default: true },
            { label: "Ctrl+Alt+F", value: "ctrl+alt+f" },
            { label: "Alt+F", value: "alt+f" },
        ],
    },
    searchEmbeds: {
        type: OptionType.BOOLEAN,
        description: "Also match link previews, bot embeds and attachment file names",
        default: true,
    },
    searchAuthors: {
        type: OptionType.BOOLEAN,
        description: "Also match the sender's name",
        default: false,
    },
});

const seenByChannel = new Map<string, Map<string, Message>>();
let modal: Equicord.CustomModalHandle | undefined;
let last = { channelId: "", query: "" };

const byNewest = (a: Message, b: Message) => b.id.length - a.id.length || (b.id < a.id ? -1 : 1);

function remember(channelId: string, older: Message[] = []) {
    const seen = seenByChannel.get(channelId) ?? new Map<string, Message>();
    seenByChannel.delete(channelId);
    seenByChannel.set(channelId, seen);
    if (seenByChannel.size > MAX_CACHED_CHANNELS) seenByChannel.delete(seenByChannel.keys().next().value!);
    for (const message of [...MessageStore.getMessages(channelId, 256), ...older]) seen.set(message.id, message);
    if (seen.size > MAX_SEEN_PER_CHANNEL) for (const { id } of [...seen.values()].sort(byNewest).slice(MAX_SEEN_PER_CHANNEL)) seen.delete(id);
    return seen;
}

function textOf({ content, embeds, attachments, author }: Message) {
    const parts = [content];
    if (settings.store.searchEmbeds) {
        for (const e of embeds ?? []) parts.push(e.title, e.description, e.author?.name, e.footer?.text, ...(e.fields ?? []).flatMap((f: any) => [f.name, f.value]));
        for (const a of attachments ?? []) parts.push(a.filename);
    }
    if (settings.store.searchAuthors) parts.push(author.global_name, author.username);
    return parts.filter(Boolean).join("\n");
}

function snippet(text: string, query: string, caseSensitive: boolean) {
    const flat = text.replace(/\s+/g, " ");
    const at = Math.max(0, caseSensitive ? flat.indexOf(query) : flat.toLowerCase().indexOf(query.toLowerCase()));
    const start = Math.max(0, at - 40);
    return `${start ? "…" : ""}${flat.slice(start, at + query.length + 80)}`;
}

function open() {
    const channelId = SelectedChannelStore.getChannelId();
    if (!channelId) {
        showToast?.("Open a chat to search it.");
        return;
    }
    if (last.channelId !== channelId) last = { channelId, query: "" };
    let seen = remember(channelId);
    let caseSensitive = false;
    let loading = false;
    let exhausted = false;
    const channel = ChannelStore.getChannel(channelId);

    const results = () => {
        const query = last.query.trim();
        const needle = caseSensitive ? query : query.toLowerCase();
        if (!query) return [];
        return [...seen.values()].sort(byNewest).filter(message => {
            const text = textOf(message);
            return (caseSensitive ? text : text.toLowerCase()).includes(needle);
        });
    };

    const body = (): Equicord.UiNode => {
        const found = results();
        const note = (text: string): Equicord.UiNode => ({ type: "text", text, size: 12, color: "muted" });
        return {
            type: "stack",
            gap: 12,
            children: [
                { type: "input", id: "quickfind-query", value: last.query, placeholder: "Find in this chat", action: "query" },
                { type: "checkbox", label: "Match case", value: caseSensitive, action: "case" },
                note(last.query.trim() ? `${found.length} match${found.length === 1 ? "" : "es"} in the ${seen.size} messages loaded here` : `Searching ${seen.size} loaded messages, offline`),
                {
                    type: "scroll",
                    maxHeight: 380,
                    gap: 12,
                    children: [
                        ...found.slice(0, MAX_LISTED).map(message => ({
                            type: "row" as const,
                            gap: 12,
                            align: "center" as const,
                            children: [
                                {
                                    type: "stack" as const,
                                    gap: 4,
                                    flexGrow: 1,
                                    children: [
                                        { type: "text" as const, text: `${message.author.global_name ?? message.author.username}, ${formatDateTime(timestampFromSnowflake(message.id))}`, weight: 600 },
                                        { type: "text" as const, text: snippet(textOf(message), last.query.trim(), caseSensitive), size: 14 },
                                    ],
                                },
                                { type: "button" as const, id: `quickfind-jump-${message.id}`, label: "Jump", action: `jump:${message.id}` },
                            ],
                        })),
                        ...(found.length > MAX_LISTED ? [note(`${found.length - MAX_LISTED} more, type more to narrow it down.`)] : []),
                    ],
                },
            ],
        };
    };
    const footer = (): Equicord.CustomModalFooterButton[] => [
        { label: "Load 100 older", action: "older", variant: "secondary", disabled: loading || exhausted },
        { label: "Close", action: "close", variant: "primary" },
    ];
    const refresh = () => { if (modal === handle) handle.update({ body: body(), footer: footer() }); };

    async function loadOlder() {
        loading = true;
        refresh();
        try {
            const { body: older } = await RestAPI.get<Message[]>({ url: `/channels/${channelId}/messages`, query: { limit: 100, before: [...seen.values()].sort(byNewest).at(-1)?.id } });
            exhausted = older.length < 100;
            seen = remember(channelId!, older);
        } catch {
            showToast?.("Couldn't load older messages right now.", "critical");
        }
        loading = false;
        refresh();
    }

    modal?.close();
    const handle = modal = openModal({
        title: `Find in ${channel?.name ? (channel.guild_id ? "#" : "") + channel.name : "this chat"}`,
        size: "md",
        body: body(),
        footer: footer(),
        onAction(action, value) {
            if (action === "older") {
                loadOlder();
                return;
            }
            if (action === "query" || action === "case") {
                if (action === "query") last.query = value ?? "";
                else caseSensitive = !caseSensitive;
                refresh();
                return;
            }
            modal?.close();
            if (action.startsWith("jump:")) openChannel?.(channelId, channel?.guild_id, action.slice(5));
        },
        onClose() {
            if (modal === handle) modal = undefined;
        },
    });
}

function onKeyDown(e: KeyboardEvent) {
    if (e.key.toLowerCase() !== "f") return;
    const keys = [(e.ctrlKey || e.metaKey) && "ctrl", e.altKey && "alt", e.shiftKey && "shift", "f"].filter(Boolean).join("+");
    if (keys !== settings.store.keybind) return;
    e.preventDefault();
    open();
}

definePlugin({
    name: "QuickFind",
    description: "Find text in the open chat instantly, offline: Ctrl+Shift+F searches every message Discord has loaded there, works in DMs and jumps straight to each match.",
    tags: ["Chat", "Utility"],
    authors: [DeadboltDevs.K3],
    enabledByDefault: true,
    settings,

    toolboxActions: {
        "Find in this chat": open,
    },

    gateway: {
        "equicord:messages-loaded"({ channelId }: { channelId: string; }) {
            remember(channelId);
        },
    },

    start() {
        addKeyListener("keydown", onKeyDown);
    },

    stop() {
        removeKeyListener("keydown", onKeyDown);
        modal?.close();
        seenByChannel.clear();
    },
});
