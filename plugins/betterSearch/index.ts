import { addContextMenuItem } from "@api/ContextMenu";
import { RestAPI } from "@api/RestAPI";
import { ChannelStore, SelectedChannelStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openChannel, showToast } from "@utils/native";
import definePlugin from "@utils/types";

const filters = [
    "includeNsfw", "repliedToMessageId", "repliedToUserId", "mentionsRoleId", "mentionEveryone",
    "embedType", "embedProvider", "commandId", "commandName", "slop",
];
const pageSize = 25;

const filterValues: Record<string, string[]> = {
    includeNsfw: ["true", "false"], mentionEveryone: ["true", "false"],
    embedType: ["image", "video", "gif", "sound", "article"],
};

function suggestions(input: string) {
    const token = input.split(/\s/).at(-1)?.toLowerCase();
    if (!token) return [];
    const [prefix, value] = token.split(":");
    if (value === undefined) return filters.filter(key => key.toLowerCase().startsWith(prefix)).map(key => key + ":");
    const key = filters.find(key => key.toLowerCase() === prefix);
    if (!key) return [];
    return (filterValues[key] ?? []).filter(item => item.startsWith(value) && item !== value).map(item => key + ":" + item);
}

function parseSearch(text: string) {
    const query: Record<string, string | boolean | number> = {};
    const content: string[] = [];
    for (const token of text.trim().split(/\s+/)) {
        const separator = token.indexOf(":");
        const name = separator > 0 && filters.find(key => key.toLowerCase() === token.slice(0, separator).toLowerCase());
        if (!name) {
            content.push(token);
            continue;
        }
        const key = name.replace(/[A-Z]/g, c => "_" + c.toLowerCase());
        const raw = token.slice(separator + 1);
        if (!raw) throw new Error("Missing value for " + name);
        if (name === "includeNsfw" || name === "mentionEveryone") {
            if (!/^(true|false)$/i.test(raw)) throw new Error(name + " requires true or false.");
            query[key] = raw.toLowerCase() === "true";
        } else if (name === "slop") {
            if (!/^(?:[0-9]|[1-9][0-9]|100)$/.test(raw)) throw new Error("Slop must be between 0 and 100.");
            query[key] = Number(raw);
        } else {
            if (name.endsWith("Id") && !/^\d{17,20}$/.test(raw)) throw new Error(name + " requires a Discord ID.");
            query[key] = raw;
        }
    }
    if (content.join(" ")) query.content = content.join(" ");
    return query;
}

interface Hit {
    id: string;
    channel_id: string;
    hit?: boolean;
    content?: string;
    attachments?: { filename?: string }[];
    author?: { username?: string };
}

let panel: Equicord.CustomModalHandle | undefined;
let removeMenu: (() => void) | undefined;

function search(channelId?: string | null) {
    const channel = channelId && ChannelStore.getChannel(channelId);
    if (!channel) return showToast?.("Open a channel first.", "warning");
    panel?.close();
    const guild = channel.guild_id;
    const url = guild ? `/guilds/${guild}/messages/search` : `/channels/${channel.id}/messages/search`;
    let input = "";
    let submitted = "";
    let busy = false;
    let status = "Add a filter or enter search text.";
    let hits: Hit[] = [];
    let offset = 0;
    let total = 0;

    let completing = false;
    function body(): Equicord.UiNode {
        const children: Equicord.UiNode[] = [
            { type: "input", id: "query", action: "query", value: input, placeholder: "Text or filters, e.g. embedType:image" },
            ...(completing ? suggestions(input).map((label): Equicord.UiNode => ({
                type: "row", gap: 6, hover: true, paddingX: 8, height: 30, radius: 4, action: "complete:" + label, children: [
                    { type: "icon", icon: "icons/MagnifyingGlass.svg", size: 16 }, { type: "text", text: label },
                ],
            })) : []),
            { type: "select", id: "filter", action: "filter", value: "", options: [
                { label: "Add filter", value: "" }, ...filters.map(value => ({ label: value, value })),
                ...["includeNsfw:true", "includeNsfw:false", "mentionEveryone:true", "mentionEveryone:false",
                    "embedType:image", "embedType:video", "embedType:gif", "embedType:sound", "embedType:article"]
                    .map(value => ({ label: value, value })),
            ] },
            { type: "row", gap: 6, children: [
                { type: "button", id: "search", action: "search", label: "Search", variant: "primary", disabled: busy },
                { type: "button", id: "prev", action: "prev", label: "Previous", disabled: busy || input.trim() !== submitted || !offset },
                { type: "button", id: "next", action: "next", label: "Next", disabled: busy || input.trim() !== submitted || offset >= 5000 || offset + pageSize >= total },
            ] },
            { type: "text", text: busy ? "Searching…" : status, color: "muted" },
        ];
        if (hits.length) children.push({
            type: "scroll", id: "better-search-results", height: Math.min(330, hits.length * 40), gap: 4,
            children: hits.map(hit => ({
                type: "stack", height: 36, minHeight: 36, flexShrink: 0,
                children: [{
                    type: "button", variant: "secondary", id: hit.id, action: "jump:" + hit.id,
                    label: (hit.author?.username ?? "Message") + " · " +
                        (hit.content?.replace(/\s+/g, " ").slice(0, 62) || hit.attachments?.[0]?.filename?.slice(0, 62) || "Open message"),
                }],
            })),
        });
        return { type: "stack", gap: 8, children };
    }

    const modal: Equicord.CustomModalHandle = openModal({
        title: channel.name ? "Search " + channel.name : "Search this conversation", body: body(),
        async onAction(action, value) {
            if (panel !== modal) return;
            if (action === "query" && typeof value === "string") {
                input = value;
                completing = true;
                modal.update({ body: body() });
                return;
            }
            if (busy) return;
            if (action.startsWith("complete:")) {
                const choice = action.slice(9);
                if (!suggestions(input).includes(choice)) return;
                input = input.replace(/\S+$/, choice + (choice.endsWith(":") ? "" : " "));
                completing = true;
                modal.update({ body: body() });
                return;
            }
            completing = false;
            if (action === "filter" && typeof value === "string" && filters.includes(value.split(":")[0])) {
                input = (input.trim() + " " + (value.includes(":") ? value : value + ":")).trim();
                modal.update({ body: body() });
                return;
            }
            if (action.startsWith("jump:")) {
                const hit = hits.find(h => h.id === action.slice(5));
                if (hit && openChannel?.(hit.channel_id, guild ?? null, hit.id)) modal.close();
                return;
            }
            if (!["search", "next", "prev"].includes(action)) return;
            const start = action === "search" ? 0 : offset + (action === "next" ? pageSize : -pageSize);
            if (action !== "search" && input.trim() !== submitted) return;
            if (start < 0 || start > 5000 || (start && start >= total)) return;
            const text = action === "search" ? input.trim() : submitted;
            let query;
            try {
                if (!text) throw new Error("Enter a search term or filter.");
                query = parseSearch(text);
            } catch (error) {
                showToast?.(String(error), "warning");
                return;
            }
            if (action === "search") {
                hits = [];
                offset = total = 0;
            }
            busy = true;
            modal.update({ body: body() });
            try {
                const { body: results, status: code } = await RestAPI.get<{ messages?: Hit[][]; total_results?: number }>({
                    url, query: { ...query, ...(guild ? { channel_id: channel.id } : {}), offset: start, limit: pageSize },
                });
                if (panel !== modal) return;
                if (code === 202) {
                    status = "Discord is indexing messages. Try again shortly.";
                    return;
                }
                if (!Array.isArray(results.messages)) throw new Error();
                hits = results.messages.flatMap(group => group.filter(m => m.channel_id === channel.id && (m.hit || (group.length === 1 && m.hit !== false))));
                submitted = text;
                offset = start;
                total = results.total_results ?? hits.length;
                status = total ? `${offset + 1}–${Math.min(offset + pageSize, total)} of ${total}` : "No matches.";
            } catch {
                status = "Search failed. Check your filters and try again.";
            } finally {
                busy = false;
                if (panel === modal) modal.update({ body: body() });
            }
        },
        onClose() {
            if (panel === modal) panel = undefined;
        },
    });
    panel = modal;
}

const id = /^\d{17,20}$/;
const boolean = /^(true|false)$/i;
const word = /^\S+$/;
const nativeFilters = new Map<string, [string, RegExp]>([
    ["includensfw", ["include_nsfw", boolean]],
    ["repliedtomessageid", ["replied_to_message_id", id]],
    ["repliedtouserid", ["replied_to_user_id", id]],
    ["mentionsroleid", ["mentions_role_id", id]],
    ["mentioneveryone", ["mention_everyone", boolean]],
    ["embedtype", ["embed_type", word]],
    ["embedprovider", ["embed_provider", word]],
    ["commandid", ["command_id", id]],
    ["commandname", ["command_name", word]],
    ["slop", ["slop", /^(?:0|[1-9]\d?|100)$/]],
]);

definePlugin({
    gatewayBefore: {
        "equicord:search-filters"({ content }: { content: string; }) {
            const tokens = content.match(/"(?:\\.|[^"\\])*"?|\S+/g) ?? [];
            const text: string[] = [];
            const params: [string, string][] = [];
            for (let i = 0; i < tokens.length; i++) {
                const token = tokens[i];
                const colon = token.indexOf(":");
                const filter = colon > 0 && nativeFilters.get(token.slice(0, colon).toLowerCase());
                const inline = token.slice(colon + 1);
                const value = inline || tokens[i + 1];
                if (!filter || !value || !filter[1].test(value)) {
                    text.push(token);
                    continue;
                }
                if (!inline) i++;
                params.push([filter[0], filter[1] === boolean ? value.toLowerCase() : value]);
            }
            if (params.length) return { content: text.join(" "), filters: params };
        },
    },

    name: "BetterSearch",
    description: "Allows you to use channel message search options that aren't normally available",
    authors: [Devs.theo],
    isVencord: true,
    toolboxActions: { "Search this channel": () => search(SelectedChannelStore.getChannelId()) },
    start() {
        removeMenu = addContextMenuItem("channel-context", {
            id: "better-search", label: "Advanced message search", icon: "icons/MagnifyingGlass.svg",
            onClick: event => search(event.channelId),
        });
    },
    stop() {
        removeMenu?.();
        removeMenu = undefined;
        panel?.close();
        panel = undefined;
    },
});
