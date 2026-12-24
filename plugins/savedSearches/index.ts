import { addHeaderBarButton, openHeaderBarButtonMenu } from "@api/HeaderBar";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, SelectedChannelStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openChannel, showToast } from "@utils/native";
import { formatDateTime } from "@utils/text";
import definePlugin, { OptionType } from "@utils/types";

import { DISCORD_EPOCH } from "../shared/snowflake";

const BUTTON_ID = "saved-searches";
const FILTER = /(?<!\S)(has|from|mentions|in|pinned|before|after|during):\s*("[^"]*"|\S+)/gi;
const DAY = 86_400_000;

const settings = definePluginSettings({
    searches: {
        type: OptionType.STRING,
        description: "Your saved searches, one per line, written as Name = search. For example: Links = has: link.",
        multiline: true,
        default: "Links = has: link\nFiles = has: file\nImages = has: image",
    },
});

let remove: (() => void) | undefined;
let popup: Equicord.CustomModalHandle | undefined;

function saved() {
    return settings.store.searches.split("\n").flatMap(line => {
        const at = line.indexOf("=");
        const name = line.slice(0, at).trim();
        const query = line.slice(at + 1).trim();
        return at > 0 && name && query ? [{ name, query }] : [];
    });
}

function userId(value: string, channel: Record<string, any>) {
    const id = value.match(/^(?:<@!?)?(\d{15,22})>?$/)?.[1];
    if (id) return id;
    const wanted = value.replace(/^@/, "").toLowerCase();
    const users = [
        UserStore.getCurrentUser(),
        ...(GuildStore.getGuild(channel.guild_id ?? "")?.members ?? []).map((m: Record<string, any>) => m.user ?? UserStore.getUser(m.user_id)),
        ...(channel.recipient_ids ?? []).map((recipient: string) => UserStore.getUser(recipient)),
        ...(channel.recipients ?? []),
    ];
    return users.find(user => user?.username?.toLowerCase() === wanted || user?.global_name?.toLowerCase() === wanted)?.id;
}

function parse(query: string, channel: Record<string, any>): URLSearchParams | string {
    const params = new URLSearchParams({ include_nsfw: "true", sort_by: "timestamp", sort_order: "desc" });
    for (const [, rawKey, rawValue] of query.matchAll(FILTER)) {
        const key = rawKey.toLowerCase();
        const value = rawValue.replace(/^"|"$/g, "");
        if (key === "has" || key === "pinned") {
            params.append(key, value.toLowerCase());
        } else if (key === "from" || key === "mentions") {
            const id = userId(value, channel);
            if (!id) return `Couldn't find a user called ${value}. Use their user ID instead.`;
            params.append(key === "from" ? "author_id" : "mentions", id);
        } else if (key === "in") {
            const name = value.replace(/^#/, "").toLowerCase();
            const found = channel.guild_id && ChannelStore.getChannels(channel.guild_id).find(c => c.id === name || c.name?.toLowerCase() === name);
            if (!found) return `Couldn't find a channel called ${value}.`;
            params.append("channel_id", found.id);
        } else {
            const day = /^\d{4}-\d{2}-\d{2}$/.test(value) ? Date.parse(`${value}T00:00:00`) : NaN;
            if (Number.isNaN(day)) return `Write the date after ${key}: as YYYY-MM-DD.`;
            const snowflake = (time: number) => String((BigInt(time) - DISCORD_EPOCH) << 22n);
            if (key !== "after") params.set("max_id", snowflake(key === "before" ? day : day + DAY));
            if (key !== "before") params.set("min_id", snowflake(key === "after" ? day + DAY : day));
        }
    }
    const content = query.replace(FILTER, " ").replace(/\s+/g, " ").trim();
    if (content) params.set("content", content);
    return params;
}

function run(name: string, query: string) {
    const channelId = SelectedChannelStore.getChannelId();
    const channel = channelId ? ChannelStore.getChannel(channelId) : undefined;
    if (!channel) {
        showToast?.("Open a server channel or DM first.", "critical");
        return;
    }
    const params = parse(query, channel);
    if (typeof params === "string") {
        showToast?.(params, "critical");
        return;
    }
    const url = channel.guild_id ? `/guilds/${channel.guild_id}/messages/search` : `/channels/${channel.id}/messages/search`;
    const scope = channel.guild_id ? GuildStore.getGuild(channel.guild_id)?.name ?? "this server" : "this chat";
    const messages: Record<string, any>[] = [];
    let offset = 0;
    let total = 0;
    let loading = false;
    let done = false;
    let error = "";

    const body = (): Equicord.UiNode => ({
        type: "scroll",
        maxHeight: 480,
        gap: 12,
        children: [
            { type: "text", text: `${query}, in ${scope}${total ? `, ${total} found` : ""}`, size: 12, color: "muted" },
            ...messages.map((message): Equicord.UiNode => {
                const place = channel.guild_id ? `#${ChannelStore.getChannel(message.channel_id)?.name ?? "unknown"}, ` : "";
                const text = message.content || message.attachments?.map((a: { filename: string; }) => a.filename).join(", ") || (message.embeds?.length ? "Embed" : "Empty message");
                return {
                    type: "row",
                    gap: 16,
                    align: "center",
                    justify: "between",
                    children: [
                        {
                            type: "stack",
                            gap: 4,
                            flexGrow: 1,
                            children: [
                                { type: "text", text: `${message.author?.global_name || message.author?.username || "Unknown"}, ${place}${formatDateTime(Date.parse(message.timestamp))}`, size: 12, color: "muted" },
                                { type: "text", text: text.length > 300 ? `${text.slice(0, 300)}…` : text, size: 14 },
                            ],
                        },
                        { type: "button", id: `jump-${message.id}`, label: "Jump", action: `jump:${message.id}` },
                    ],
                };
            }),
            ...(done && !messages.length ? [{ type: "text" as const, text: "No messages found." }] : []),
            ...(error ? [{ type: "text" as const, text: error, color: "danger" as const }] : []),
            ...(done ? [] : [{ type: "button" as const, id: "load-more", label: loading ? "Searching..." : error ? "Try again" : "Load more", action: "more" }]),
        ],
    });

    const load = async () => {
        if (loading || done) return;
        loading = true;
        error = "";
        modal.update({ body: body() });
        try {
            params.set("offset", String(offset));
            const { status, body: found } = await RestAPI.get<Record<string, any>>({ url: `${url}?${params}` });
            if (status === 202) {
                error = "Discord is still indexing this chat. Try again in a few seconds.";
            } else {
                const page: Record<string, any>[] = found.messages.map((group: Record<string, any>[]) => group.find(m => m.hit) ?? group[0]);
                messages.push(...page.filter(m => !messages.some(known => known.id === m.id)));
                offset += 25;
                total = found.total_results;
                done = !page.length || offset >= total;
            }
        } catch {
            error = "Couldn't search right now. Try again in a moment.";
        }
        loading = false;
        modal.update({ body: body() });
    };

    const modal = openModal({
        title: name,
        size: "lg",
        body: body(),
        footer: [{ label: "Close", action: "close", variant: "secondary" }],
        onAction(action) {
            if (action === "more") {
                load();
                return;
            }
            modal.close();
            const message = messages.find(m => action === `jump:${m.id}`);
            if (message) openChannel?.(message.channel_id, channel.guild_id, message.id);
        },
    });
    popup = modal;
    load();
}

function edit() {
    popup = openModal({ title: "SavedSearches", size: "lg", body: { type: "plugin_settings", name: "SavedSearches" } });
}

definePlugin({
    name: "SavedSearches",
    description: "Keep a list of searches you run often and run any of them from a button in the top bar.",
    authors: [DeadboltDevs.K3],
    tags: ["Utility", "Shortcuts"],
    settings,

    start() {
        remove = addHeaderBarButton(BUTTON_ID, {
            icon: "icons/MagnifyingGlass.svg",
            tooltip: "Saved Searches",
            onClick() {
                openHeaderBarButtonMenu(BUTTON_ID, [
                    ...saved().map(({ name, query }, i) => ({ id: `vc-saved-search-${i}`, label: name, action: () => run(name, query) })),
                    { id: "vc-saved-search-edit", label: "Edit Saved Searches", action: edit },
                ]);
            },
        });
    },

    stop() {
        remove?.();
        remove = undefined;
        popup?.close();
        popup = undefined;
    },
});
