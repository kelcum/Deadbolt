import { RestAPI } from "@api/RestAPI";
import { ChannelStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openChannel, showToast } from "@utils/native";
import { fromNow } from "@utils/text";
import definePlugin from "@utils/types";

import { timestampFromSnowflake } from "../shared/snowflake";

const NOT_TEXT = [2, 4, 13, 15, 16];

interface Pin {
    pinned_at: string;
    message: Record<string, any>;
}

async function fetchPins(channelId: string) {
    const pins: Pin[] = [];
    for (let more = true; more;) {
        const { body } = await RestAPI.get<{ items: Pin[]; has_more: boolean; }>({
            url: `/channels/${channelId}/messages/pins`,
            query: { limit: 50, before: pins.at(-1)?.pinned_at },
        });
        pins.push(...body.items);
        more = body.has_more && body.items.length > 0;
    }
    return pins.map(pin => pin.message);
}

function searchable({ content, author, attachments, embeds }: Record<string, any>) {
    return [content, author.username, author.global_name, ...attachments.map((a: any) => a.filename), ...embeds.flatMap((e: any) => [e.title, e.description])].join("\n").toLowerCase();
}

function openPins(channelId: string) {
    let pins: Record<string, any>[] | undefined;
    let query = "";

    const rows = (): Equicord.UiNode[] => {
        if (!pins) return [{ type: "text", text: "Loading pins...", color: "muted" }];
        const words = query.toLowerCase().split(/\s+/);
        const found = pins.filter(pin => words.every(word => searchable(pin).includes(word)));
        if (!found.length) return [{ type: "text", text: pins.length ? "No pins match your search." : "This channel has no pinned messages.", color: "muted" }];
        return found.map(({ id, content, author, attachments }) => ({
            type: "row",
            gap: 12,
            align: "center",
            children: [
                { type: "avatar", userId: author.id, name: author.username, size: 32 },
                {
                    type: "stack",
                    gap: 4,
                    flexGrow: 1,
                    children: [
                        { type: "text", text: `${author.global_name ?? author.username}, ${fromNow(timestampFromSnowflake(id))}`, weight: 600 },
                        { type: "text", text: (content || attachments.map((a: any) => a.filename).join(", ") || "Embed or sticker").slice(0, 300), size: 14 },
                    ],
                },
                { type: "button", id: `pin-jump-${id}`, label: "Jump", action: `jump:${id}` },
            ],
        }));
    };
    const body = (): Equicord.UiNode => ({
        type: "stack",
        gap: 12,
        children: [
            { type: "input", id: "pins-search", value: query, placeholder: "Search pins", action: "search" },
            { type: "scroll", maxHeight: 420, gap: 12, children: rows() },
        ],
    });

    const modal = openModal({
        title: "Search pins",
        size: "md",
        body: body(),
        footer: [{ label: "Close", action: "close", variant: "primary" }],
        onAction(action, value) {
            if (action === "search") {
                query = value ?? "";
                modal.update({ body: body() });
                return;
            }
            modal.close();
            if (action.startsWith("jump:")) openChannel?.(channelId, ChannelStore.getChannel(channelId)?.guild_id, action.slice(5));
        },
    });
    fetchPins(channelId).then(found => {
        pins = found;
        modal.update({ body: body() });
    }, () => {
        modal.close();
        showToast?.("Couldn't load the pins of this channel.", "critical");
    });
}

const channelMenu: Equicord.NavContextMenuPatchCallback = (children, { channelId }) => {
    const channel = channelId && ChannelStore.getChannel(channelId);
    if (channel && !NOT_TEXT.includes(channel.type)) children.push({ id: "vc-pinssearch", label: "Search Pins", onClick: () => openPins(channelId) });
};

definePlugin({
    name: "PinsSearch",
    description: "Right click a channel or DM to search its pinned messages by text, author and file name.",
    tags: ["Chat", "Utility"],
    authors: [DeadboltDevs.K3],
    contextMenus: { "channel-context": channelMenu, "thread-context": channelMenu, "gdm-context": channelMenu, "user-context": channelMenu },
});
