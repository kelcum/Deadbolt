import { findGroupChildrenByChildId, NavContextMenuPatchCallback } from "@api/ContextMenu";
import { addMessageAccessoryButton } from "@api/MessageAccessories";
import { updateMessage } from "@api/MessageUpdater";
import { definePluginSettings } from "@api/Settings";
import { GuildStore, MessageStore, SelectedChannelStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const BLOCKED_GIF_URL = "https://equicord.org/assets/plugins/stickerBlocker/blocked.gif";
const MAX_ACCESSORIES = 50;

const settings = definePluginSettings({
    showGif: {
        type: OptionType.BOOLEAN,
        description: "Whether to show a snazzy cat gif",
        default: true,
        restartNeeded: true,
    },
    showMessage: {
        type: OptionType.BOOLEAN,
        description: "Whether to show a message detailing which id was blocked",
        default: false,
        restartNeeded: true,
    },
    showButton: {
        type: OptionType.BOOLEAN,
        description: "Whether to show a button to unblock the gif",
        default: true,
        restartNeeded: true,
    },
    blockedStickers: {
        type: OptionType.STRING,
        description: "The list of blocked sticker IDs (don't edit unless you know what you're doing)",
        default: "",
    },
});

const MAX_REMOVED_TRACKED = 200;

const accessoryDisposers = new Map<string, () => void>();
const fields = ["sticker_items", "stickers"] as const;
type Sticker = { id: string; name?: string; format_type?: number; };
type StickerFields = Partial<Record<typeof fields[number], Sticker[]>>;
interface Hidden {
    channelId: string;
    originals: StickerFields;
    stickers: Sticker[];
}

const removedByMessage = new Map<string, Hidden>();

function forget(messageId: string) {
    accessoryDisposers.get(messageId)?.();
    accessoryDisposers.delete(messageId);
    removedByMessage.delete(messageId);
}

function restore(messageId: string, entry: Hidden, blocked: Set<string>) {
    const patch: StickerFields = {};
    for (const field of fields) {
        const original = entry.originals[field];
        if (original) patch[field] = original.filter(s => !blocked.has(s.id));
    }
    updateMessage(entry.channelId, messageId, patch);
    entry.stickers = entry.stickers.filter(s => blocked.has(s.id));
    if (entry.stickers.length) attachUnblockButtons(messageId, entry.stickers);
    else forget(messageId);
}

function parseBlockedIds(): Set<string> {
    const out = new Set<string>();
    for (const part of (settings.store.blockedStickers || "").split(",")) {
        const id = part.trim();
        if (id) out.add(id);
    }
    return out;
}

function toggleBlock(id: string): boolean {
    const ids = parseBlockedIds();
    const wasBlocked = ids.has(id);
    if (wasBlocked) ids.delete(id);
    else ids.add(id);
    settings.store.blockedStickers = [...ids].join(", ");
    return !wasBlocked;
}

function unblock(id: string) {
    if (parseBlockedIds().has(id)) toggleBlock(id);
    const blocked = parseBlockedIds();
    for (const [messageId, entry] of removedByMessage) {
        if (entry.stickers.some(s => s.id === id)) restore(messageId, entry, blocked);
    }
}

function scrubChannel(channelId: string) {
    for (const msg of MessageStore.getMessages(channelId, 256)) {
        if (typeof msg?.id === "string" && scrubStickers(msg, channelId)) {
            updateMessage(channelId, msg.id, { sticker_items: msg.sticker_items, stickers: msg.stickers });
        }
    }
}

function attachUnblockButtons(messageId: string, removed: { id: string; name?: string }[]) {
    if ((!settings.store.showGif && !settings.store.showButton && !settings.store.showMessage) || !messageId || !removed.length) return;
    const prev = accessoryDisposers.get(messageId);
    if (prev) {
        prev();
        accessoryDisposers.delete(messageId);
    }
    while (accessoryDisposers.size >= MAX_ACCESSORIES) {
        const oldest = accessoryDisposers.keys().next().value;
        if (!oldest) break;
        accessoryDisposers.get(oldest)?.();
        accessoryDisposers.delete(oldest);
    }

    const children: Equicord.UiNode[] = removed.flatMap((s): Equicord.UiNode[] => [
        ...(settings.store.showGif ? [{ type: "image" as const, src: BLOCKED_GIF_URL, size: 160, radius: 20 }] : []),
        ...(settings.store.showMessage ? [{ type: "text" as const, text: `Blocked Sticker. ID: ${s.id}, NAME: ${s.name ?? "Unknown"}` }] : []),
        ...(settings.store.showButton ? [{
            type: "button" as const,
            id: `unblock-${s.id}`,
            label: settings.store.showMessage ? "Unblock" : `Unblock ${s.name ?? s.id}`,
            icon: "icons/StickerPlus.svg",
            variant: "danger" as const,
            size: "small" as const,
            action: `unblock:${s.id}`,
        }] : []),
    ]);

    const dispose = addMessageAccessoryButton(`sticker-blocker-${messageId}`, {
        icon: "icons/StickerMinus.svg",
        label: "Blocked Sticker",
        tooltip: "Unblock sticker",
        node: {
            type: "row",
            gap: 6,
            wrap: true,
            children,
        },
        onAction(ev) {
            if (ev.action?.startsWith("unblock:")) unblock(ev.action.slice("unblock:".length));
        },
    }, messageId);
    accessoryDisposers.set(messageId, dispose);
}

function scrubStickers(msg: Record<string, any>, channelId: string = msg?.channel_id): boolean {
    if (!msg || typeof msg !== "object") return false;
    const blocked = parseBlockedIds();
    if (blocked.size === 0) return false;

    const previous = removedByMessage.get(msg.id);
    const originals: StickerFields = { ...previous?.originals };
    const removed = new Map<string, Sticker>();
    let changed = false;
    for (const field of fields) {
        const items: Sticker[] = msg[field];
        if (!Array.isArray(items) || !items.some(s => blocked.has(s?.id))) continue;
        // A second block in the same channel sees the already filtered row.
        const original = previous?.originals[field];
        const visible = original?.filter(s => !previous?.stickers.some(hidden => hidden.id === s.id));
        if (!visible || visible.length !== items.length || visible.some((s, i) => s.id !== items[i].id)) {
            originals[field] = items;
        }
        msg[field] = items.filter(s => !blocked.has(s?.id));
        changed = true;
    }
    if (!changed || typeof msg.id !== "string" || !channelId) return changed;

    for (const list of Object.values(originals)) {
        for (const item of list) {
            if (blocked.has(item.id)) removed.set(item.id, item);
        }
    }
    if (!previous && removedByMessage.size >= MAX_REMOVED_TRACKED) {
        const oldest = removedByMessage.keys().next().value;
        if (oldest) forget(oldest);
    }
    const stickers = [...removed.values()];
    removedByMessage.set(msg.id, { channelId, originals, stickers });
    attachUnblockButtons(msg.id, stickers);
    return true;
}

function stickerMenuItem(id: string, channelId?: string | null) {
    return {
        id: "add-sticker-block",
        label: parseBlockedIds().has(id) ? "Unblock Sticker" : "Block Sticker",
        onClick() {
            if (parseBlockedIds().has(id)) unblock(id);
            else {
                toggleBlock(id);
                if (channelId) scrubChannel(channelId);
            }
        },
    };
}

const messageContextMenuPatch: NavContextMenuPatchCallback = (children, { channelId, messageId, stickerId }) => {
    if (!channelId || !messageId) return;
    const msg = MessageStore.getMessage(channelId, messageId);
    const items: any[] = Array.isArray(msg?.sticker_items) ? msg.sticker_items : [];
    const candidates = [...items, ...removedByMessage.get(messageId)?.stickers ?? []]
        .filter(s => s?.id && s.format_type !== 3 && (!stickerId || s.id === stickerId));
    if (!candidates.length) return;
    const group = findGroupChildrenByChildId("copy-link", children) ?? children;
    if (candidates.length === 1) {
        group.push(stickerMenuItem(candidates[0].id, channelId));
        return;
    }
    group.push({
        id: "sticker-blocker", label: "Stickers",
        children: candidates.map(sticker => {
            const item = stickerMenuItem(sticker.id, channelId);
            return { ...item, id: item.id + "-" + sticker.id, label: item.label + ": " + (sticker.name || sticker.id) };
        }),
    });
};

definePlugin({
    name: "StickerBlocker",
    description: "Allows you to block stickers from being displayed.",
    authors: [Devs.Samwich],
    tags: ["Chat", "Emotes", "Utility"],
    settings,

    contextMenus: {
        "message": messageContextMenuPatch,
        "expression-picker"(children, { stickerId }) {
            if (!stickerId) return;
            for (const guild of GuildStore.getGuilds()) {
                const sticker = guild.stickers?.find((item: any) => item.id === stickerId);
                if (!sticker) continue;
                if (sticker.format_type !== 3) children.push(stickerMenuItem(stickerId, SelectedChannelStore.getChannelId()));
                return;
            }
        },
    },

    stop() {
        const blocked = new Set<string>();
        for (const [id, entry] of removedByMessage) restore(id, entry, blocked);
    },

    gateway: {
        MESSAGE_DELETE({ id }: { id: string; }) {
            forget(id);
        },
        MESSAGE_DELETE_BULK({ ids }: { ids: string[]; }) {
            for (const id of ids) forget(id);
        },
        "equicord:messages-loaded"({ channelId }: { channelId: string; }) {
            scrubChannel(channelId);
        },
    },

    gatewayBefore: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (scrubStickers(data)) return data;
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            if (scrubStickers(data)) return data;
        },
    },
});
