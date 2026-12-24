import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, SelectedChannelStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { log } from "@utils/Logger";
import { openModal } from "@utils/modal";
import { openChannel, openExternal } from "@utils/native";
import { formatDay } from "@utils/text";
import definePlugin, { OptionType } from "@utils/types";

import { timestampFromSnowflake } from "../shared/snowflake";

const PAGE_SIZE = 25;
const THUMB = 160;
const VIEW_WIDTH = 720;
const VIEW_HEIGHT = 480;
const NOT_SEARCHABLE = [4, 14, 15, 16];
let arrows: ((step: number) => boolean) | undefined;
const URL_RE = /https?:\/\/[^\s<>()"']+[^\s<>()"'.,:;!?]/g;
const IMAGE_EXT = /\.(png|jpe?g|gif|webp|avif|bmp)$/i;
const VIDEO_EXT = /\.(mp4|webm|mov|m4v)$/i;

const settings = definePluginSettings({
    toolbarButton: {
        type: OptionType.BOOLEAN,
        description: "Show a Shared Media button next to pins and the member list.",
        default: true,
    },
    oldestFirst: {
        type: OptionType.BOOLEAN,
        description: "List the oldest items first instead of the newest.",
        default: false,
    },
});

const TABS = {
    media: { label: "Media", has: "has=image&has=video", empty: "No images or videos here yet." },
    files: { label: "Files", has: "has=file", empty: "No files here yet." },
    links: { label: "Links", has: "has=link", empty: "No links here yet." },
};

type Tab = keyof typeof TABS;

interface Item {
    message: Record<string, any>;
    url: string;
    name: string;
    preview?: string;
    video?: boolean;
    spoiler?: boolean;
    width: number;
    height: number;
}

interface TabState {
    items: Item[];
    last?: string;
    total: number;
    loading: boolean;
    done: boolean;
    error: string;
}

const authorOf = ({ author }: Record<string, any>) => author.global_name ?? author.username;
const dateOf = ({ id }: Record<string, any>) => formatDay(timestampFromSnowflake(id));
const fileSize = (bytes: number) => bytes < 1024 ? `${bytes} B` : bytes < 1024 ** 2 ? `${(bytes / 1024).toFixed(1)} KB` : `${(bytes / 1024 ** 2).toFixed(1)} MB`;

const isVideo = ({ content_type = "", filename }: Record<string, any>) => content_type.startsWith("video/") || VIDEO_EXT.test(filename);
const isImage = ({ content_type = "", filename }: Record<string, any>) => content_type.startsWith("image/") || IMAGE_EXT.test(filename);

function mediaItem(message: Record<string, any>, name: string, file: Record<string, any>, video: boolean, spoiler = false): Item {
    return { message, name, url: file.url, preview: file.proxy_url ?? file.url, video, spoiler, width: file.width ?? 1024, height: file.height ?? 1024 };
}

function itemsOf(message: Record<string, any>, tab: Tab): Item[] {
    const { attachments, embeds, content } = message;
    if (tab === "links") return [...new Set<string>(content.match(URL_RE) ?? [])].map(url => ({ message, url, name: url, width: 0, height: 0 }));
    if (tab === "files") {
        return attachments.filter((a: any) => !isImage(a) && !isVideo(a)).map((a: any) => ({ message, url: a.url, name: `${a.filename} (${fileSize(a.size)})`, width: 0, height: 0 }));
    }
    return [
        ...attachments.filter((a: any) => isImage(a) || isVideo(a)).map((a: any) => mediaItem(message, a.filename, a, isVideo(a), a.filename.startsWith("SPOILER_"))),
        ...embeds.flatMap((embed: any) => {
            if (embed.type === "gifv" && embed.video) return [{ ...mediaItem(message, "GIF", embed.thumbnail ?? embed.video, true), url: embed.video.url }];
            const image = embed.type === "image" ? embed.thumbnail : embed.image;
            return image ? [mediaItem(message, embed.title ?? "Image", image, false)] : [];
        }),
    ];
}

function sized({ preview, url, width, height, video }: Item, maxWidth: number, maxHeight: number) {
    const scale = Math.min(maxWidth / width, maxHeight / height, 1);
    const size = { width: Math.max(1, Math.round(width * scale)), height: Math.max(1, Math.round(height * scale)) };
    const src = new URL(preview ?? url);
    if (!/^(?:media|images-ext-\d+)\.discordapp\.net$/.test(src.hostname)) return { ...size, src: src.href };
    src.searchParams.set("width", String(size.width));
    src.searchParams.set("height", String(size.height));
    src.searchParams.set("format", video ? "jpeg" : "webp");
    return { ...size, src: src.href };
}

function openViewer(items: Item[], index: number, jump: (item: Item) => void, back: () => void) {
    const body = (): Equicord.UiNode => {
        const { src, width, height } = sized(items[index], VIEW_WIDTH, VIEW_HEIGHT);
        const { message, name } = items[index];
        return {
            type: "stack",
            gap: 12,
            align: "center",
            children: [
                { type: "image", src, width, height, radius: 4 },
                { type: "text", text: `${name} from ${authorOf(message)}, ${dateOf(message)} (${index + 1} of ${items.length})`, size: 12, color: "muted" },
            ],
        };
    };
    const viewer = openModal({
        title: "Shared Media",
        size: "xl",
        body: body(),
        footer: [
            { label: "Back", action: "back", variant: "secondary" },
            { label: "Previous", action: "step:-1", variant: "secondary" },
            { label: "Next", action: "step:1", variant: "secondary" },
            { label: "Open original", action: "original", variant: "secondary" },
            { label: "Jump", action: "jump", variant: "primary" },
        ],
        onAction(action) {
            if (action !== "original" && !action.startsWith("step")) arrows = undefined;
            if (action === "original") openExternal?.(items[index].url);
            else if (action === "back") back();
            else if (action === "jump") {
                viewer.close();
                jump(items[index]);
            } else {
                step(Number(action.split(":")[1]));
            }
        },
    });
    const step = (by: number) => {
        index = (index + by + items.length) % items.length;
        return viewer.update({ body: body() });
    };
    arrows = step;
}

function openSharedMedia(channel: Record<string, any>) {
    const { oldestFirst } = settings.store;
    const empty = (): TabState => ({ items: [], total: 0, loading: false, done: false, error: "" });
    const states: Record<Tab, TabState> = { media: empty(), files: empty(), links: empty() };
    const revealed = new Set<Item>();
    let tab: Tab = "media";

    const name = channel.guild_id ? `#${channel.name}` : channel.name || (channel.recipient_ids ?? channel.recipients?.map((user: any) => user.id) ?? [])
        .map((id: string) => UserStore.getUser(id)).map((user?: Record<string, any>) => user?.global_name ?? user?.username).filter(Boolean).join(", ") || "this chat";

    const tile = (item: Item, i: number): Equicord.UiNode => {
        const hidden = item.spoiler && !revealed.has(item);
        const { src, width, height } = sized(item, THUMB, THUMB);
        return {
            type: "stack",
            gap: 4,
            width: THUMB,
            children: [
                {
                    type: "stack",
                    align: "center",
                    justify: "center",
                    width: THUMB,
                    height: THUMB,
                    radius: 8,
                    background: "surface",
                    overflowHidden: true,
                    hover: true,
                    action: `view:${i}`,
                    children: [hidden || (item.video && item.preview === item.url)
                        ? { type: "text", text: hidden ? "Spoiler" : "Video", color: "muted" }
                        : { type: "image", src, width, height }],
                },
                { type: "text", text: `${item.video ? "Video, " : ""}${authorOf(item.message)}, ${dateOf(item.message)}`, size: 12, color: "muted" },
                { type: "button", id: `media-jump-${i}`, label: "Jump", action: `jump:${i}` },
            ],
        };
    };
    const row = (item: Item, i: number): Equicord.UiNode => ({
        type: "row",
        gap: 8,
        align: "center",
        children: [
            {
                type: "stack",
                gap: 2,
                flexGrow: 1,
                children: [
                    { type: "text", text: item.name.slice(0, 200), weight: 600 },
                    { type: "text", text: `${authorOf(item.message)}, ${dateOf(item.message)}`, size: 12, color: "muted" },
                ],
            },
            { type: "button", id: `media-open-${i}`, label: "Open", action: `original:${i}` },
            { type: "button", id: `media-jump-${i}`, label: "Jump", action: `jump:${i}` },
        ],
    });
    const body = (): Equicord.UiNode => {
        const { items, total, loading, done, error } = states[tab];
        const children: Equicord.UiNode[] = tab === "media" ? [{ type: "row", gap: 12, wrap: true, children: items.map(tile) }] : items.map(row);
        if (!items.length && done) children.push({ type: "text", text: TABS[tab].empty, color: "muted" });
        if (error) children.push({ type: "text", text: error, color: "muted" });
        if (!done) children.push({ type: "button", id: "media-more", label: loading ? "Loading..." : error ? "Try again" : "Load more", disabled: loading, action: "more" });
        return {
            type: "stack",
            gap: 12,
            children: [
                { type: "tabs", items: Object.entries(TABS).map(([id, { label }]) => ({ id, label })), active: tab, action: "tab" },
                ...(total ? [{ type: "text" as const, text: `${total.toLocaleString()} messages with ${TABS[tab].label.toLowerCase()}`, size: 12, color: "muted" }] : []),
                { type: "scroll", id: `media-${tab}`, maxHeight: 480, gap: 12, children },
            ],
        };
    };

    let modal: Equicord.CustomModalHandle;
    const show = () => modal = openModal({
        title: `Shared in ${name}`,
        size: "xl",
        body: body(),
        footer: [{ label: "Close", action: "close", variant: "primary" }],
        onAction(action, value) {
            const [kind, index] = action.split(":");
            const item = states[tab].items[Number(index)];
            if (kind === "close") modal.close();
            else if (kind === "more") load();
            else if (kind === "original") openExternal?.(item.url);
            else if (kind === "jump") jump(item);
            else if (kind === "tab") {
                tab = index as Tab;
                modal.update({ body: body() });
                if (!states[tab].items.length) load();
            } else if (item.spoiler && !revealed.has(item)) {
                revealed.add(item);
                modal.update({ body: body() });
            } else if (item.video) openExternal?.(item.url);
            else {
                const images = states.media.items.filter(({ video, spoiler }) => !video && !spoiler);
                openViewer(item.spoiler ? [item] : images, item.spoiler ? 0 : images.indexOf(item), jump, show);
            }
        },
    });

    function jump({ message }: Item) {
        modal.close();
        openChannel?.(channel.id, channel.guild_id, message.id);
    }

    async function load() {
        const loadingTab = tab;
        const state = states[loadingTab];
        if (state.loading || state.done) return;
        state.loading = true;
        state.error = "";
        modal.update({ body: body() });
        try {
            const { status, body: found } = await RestAPI.get<{ messages: Record<string, any>[][]; total_results: number; }>({
                url: `/${channel.guild_id ? `guilds/${channel.guild_id}` : `channels/${channel.id}`}/messages/search?${TABS[loadingTab].has}`,
                query: {
                    channel_id: channel.guild_id ? channel.id : undefined,
                    include_nsfw: true,
                    sort_by: "timestamp",
                    sort_order: oldestFirst ? "asc" : "desc",
                    [oldestFirst ? "min_id" : "max_id"]: state.last,
                },
            });
            if (status === 202) {
                state.error = "Discord is still indexing this chat. Try again in a few seconds.";
            } else {
                const messages = found.messages.flat();
                state.items.push(...messages.flatMap(message => itemsOf(message, loadingTab)));
                state.last = messages.at(-1)?.id;
                state.total ||= found.total_results;
                state.done = messages.length < PAGE_SIZE;
            }
        } catch (error) {
            log.error("[SharedMedia] Search failed.", error);
            state.error = "Couldn't load this list. Try again in a moment.";
        }
        state.loading = false;
        modal.update({ body: body() });
    }

    show();
    load();
}

const searchable = (channelId?: string | null) => {
    const channel = channelId && ChannelStore.getChannel(channelId);
    return channel && !NOT_SEARCHABLE.includes(channel.type) ? channel : undefined;
};

const channelMenu: Equicord.NavContextMenuPatchCallback = (children, { channelId }) => {
    const channel = searchable(channelId);
    if (channel) children.push({ id: "vc-shared-media", label: "Shared Media", icon: "icons/Image.svg", onClick: () => openSharedMedia(channel) });
};

definePlugin({
    name: "SharedMedia",
    description: "Browse every image, video, file and link shared in a channel or DM, and flip through them with the arrow keys.",
    tags: ["Media", "Chat", "Utility"],
    authors: [DeadboltDevs.K3],
    settings,

    contextMenus: {
        "channel-context": channelMenu,
        "thread-context": channelMenu,
        "gdm-context": channelMenu,
        "user-context"(children, context) {
            const dm = context.userId && ChannelStore.getChannels().find(c => c.type === 1 && (c.recipient_ids?.[0] ?? c.recipients?.[0]?.id) === context.userId);
            if (dm) channelMenu(children, { ...context, channelId: dm.id });
        },
    },

    gateway: {
        "equicord:keydown"({ key }: Equicord.KeyEvent) {
            const by = key === "left" ? -1 : key === "right" ? 1 : 0;
            if (by && arrows && !arrows(by)) arrows = undefined;
        },
    },

    stop() {
        arrows = undefined;
    },

    headerBarButton: {
        icon: "icons/Image.svg",
        location: "channeltoolbar",
        priority: 20,
        render() {
            const channel = settings.store.toolbarButton && searchable(SelectedChannelStore.getChannelId());
            return channel ? { icon: "icons/Image.svg", label: "Shared Media", tooltip: "Shared Media", onClick: () => openSharedMedia(channel) } : null;
        },
    },
});
