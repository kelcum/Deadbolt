import { findGroupChildrenByChildId, NavContextMenuPatchCallback } from "@api/ContextMenu";
import { addServerListElement, openServerListElementMenu, removeServerListElement } from "@api/ServerList";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openChannel } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const PinOrder = {
    LastMessage: 0,
    Custom: 1,
} as const;

const DEFAULT_COLOR = 10070709;
interface Category {
    id: string;
    name: string;
    color: number;
    collapsed?: boolean;
    icon?: string;
    channels: string[];
}

const shown: string[] = [];
let lastSignature = "";
let running = false;

const settings = definePluginSettings({
    pinOrder: {
        type: OptionType.SELECT,
        description: "Which order should pinned DMs be displayed in?",
        onChange: () => render(),
        options: [
            { label: "Most recent message", value: PinOrder.LastMessage, default: true },
            { label: "Custom (right click channels to reorder)", value: PinOrder.Custom },
        ],
    },
    userBasedCategoryList: {
        onChange: () => render(),
        type: OptionType.CUSTOM,
        default: {} as Record<string, Category[]>,
        description: "",
    },
});

function currentUserId(): string {
    return String(UserStore.getCurrentUser()?.id || "default");
}

function getCategoriesFor(userId: string): Category[] {
    const map = settings.store.userBasedCategoryList;
    const list = map && typeof map === "object" ? map[userId] : undefined;
    return Array.isArray(list) ? list : [];
}

function getCategories(): Category[] {
    return getCategoriesFor(currentUserId());
}

function saveCategoriesFor(userId: string, categories: Category[]): void {
    const existing = settings.store.userBasedCategoryList;
    const base = existing && typeof existing === "object" ? existing : {};
    settings.store.userBasedCategoryList = {
        ...base,
        [userId]: categories.map(c => ({ ...c, channels: [...c.channels] })),
    };
    render();
}

function saveCategories(categories: Category[]): void {
    saveCategoriesFor(currentUserId(), categories);
}

function isPinned(channelId: string): boolean {
    return getCategories().some(c => c.channels.includes(channelId));
}

function moveChannel(channelId: string, direction: -1 | 1): boolean {
    const categories = getCategories().map(c => ({ ...c, channels: [...c.channels] }));
    const cat = categories.find(c => c.channels.includes(channelId));
    if (!cat) return false;
    const idx = cat.channels.indexOf(channelId);
    const nextIdx = idx + direction;
    if (nextIdx < 0 || nextIdx >= cat.channels.length) return false;
    [cat.channels[idx], cat.channels[nextIdx]] = [cat.channels[nextIdx], cat.channels[idx]];
    saveCategories(categories);
    return true;
}

function canMoveChannel(channelId: string | undefined, direction: -1 | 1): boolean {
    if (!channelId) return false;
    const cat = getCategories().find(c => c.channels.includes(channelId));
    if (!cat) return false;
    const nextIdx = cat.channels.indexOf(channelId) + direction;
    return nextIdx >= 0 && nextIdx < cat.channels.length;
}

function channelRecipientIds(ch: Record<string, any> | undefined): string[] {
    if (!ch) return [];
    if (Array.isArray(ch.recipient_ids)) return ch.recipient_ids.map(String);
    if (Array.isArray(ch.recipients)) {
        return ch.recipients
            .map((r: any) => (typeof r === "string" ? r : r?.id))
            .filter((id: unknown): id is string => typeof id === "string" || typeof id === "number")
            .map(String);
    }
    return [];
}

function findDmChannelForUser(userId: string): string | undefined {
    const dm = ChannelStore.getChannels().find(ch => Number(ch?.type) === 1 && channelRecipientIds(ch).includes(userId));
    return dm?.id ? String(dm.id) : undefined;
}

function resolveUserDmTarget(event: { channelId?: string; userId?: string; }): string | undefined {
    const ch = event.channelId ? ChannelStore.getChannel(event.channelId) : undefined;
    const isPrivate = ch && Number(ch.type) === 1 && event.userId && channelRecipientIds(ch).includes(event.userId);
    return (isPrivate ? event.channelId : undefined)
        || (event.userId ? findDmChannelForUser(event.userId) : undefined);
}

function openCategoryModal(channelId?: string, editing?: Category): void {
    let name = editing?.name ?? `Pin Category ${getCategories().length + 1}`;
    let color = editing?.color ?? DEFAULT_COLOR;
    let icon = editing?.icon ?? "";
    const body = (): Equicord.UiNode => ({
        type: "stack",
        gap: 8,
        children: [
            { type: "heading", title: "Name" },
            { type: "input", id: "pindms-name", value: name, action: "name" },
            { type: "heading", title: "Icon (emoji)" },
            { type: "input", id: "pindms-icon", value: icon, action: "icon" },
            { type: "heading", title: "Color" },
            { type: "color", id: "pindms-color", value: `#${color.toString(16).padStart(6, "0")}`, action: "color" },
        ],
    });
    const footer = (): Equicord.CustomModalFooterButton[] => [{ label: editing ? "Save" : "Create", variant: "primary", disabled: !name, action: "save" }];
    const modal = openModal({
        title: editing ? "Edit Category" : "New Category",
        size: "sm",
        body: body(),
        footer: footer(),
        onAction(action, value) {
            if (action === "name") name = value ?? "";
            else if (action === "icon") icon = (value ?? "").trim();
            else if (action === "color" && /^#?[0-9a-f]{6}$/i.test(value ?? "")) color = parseInt(value!.replace("#", ""), 16);
            else if (action === "save" && name) {
                const categories = getCategories();
                saveCategories(editing
                    ? categories.map(c => c.id === editing.id ? { ...c, name, color, icon } : c)
                    : [...categories, { id: `cat-${Date.now()}`, name, color, icon, collapsed: false, channels: channelId ? [channelId] : [] }]);
                modal.close();
                return;
            }
            modal.update({ body: body(), footer: footer() });
        },
    });
}

function unpin(channelId: string): void {
    saveCategories(getCategories().map(c => ({ ...c, channels: c.channels.filter(id => id !== channelId) })));
}

function moveCategory(id: string, direction: -1 | 1): void {
    const categories = [...getCategories()];
    const from = categories.findIndex(c => c.id === id);
    const to = from + direction;
    if (from < 0 || to < 0 || to >= categories.length) return;
    [categories[from], categories[to]] = [categories[to], categories[from]];
    saveCategories(categories);
}

function describeChannel(channelId: string): { name: string; imageUrl?: string; } | undefined {
    const channel = ChannelStore.getChannel(channelId) as Record<string, any> | undefined;
    if (!channel) return;
    const me = currentUserId();
    const others = channelRecipientIds(channel).filter(id => id !== me);
    const users = others.map(id => UserStore.getUser(id) as Record<string, any> | undefined);
    const names = users.map(u => u?.global_name || u?.username).filter(Boolean).join(", ");
    if (Number(channel.type) === 3) {
        return {
            name: channel.name || names || "Group DM",
            imageUrl: channel.icon ? `https://cdn.discordapp.com/channel-icons/${channelId}/${channel.icon}.png?size=80` : undefined,
        };
    }
    const user = users[0];
    const userId = others[0];
    return {
        name: names || "Direct message",
        imageUrl: !userId ? undefined : user?.avatar
            ? `https://cdn.discordapp.com/avatars/${userId}/${user.avatar}.png?size=80`
            : `https://cdn.discordapp.com/embed/avatars/${(BigInt(userId) >> 22n) % 6n}.png`,
    };
}

function orderedChannels(category: Category): string[] {
    if (settings.store.pinOrder === PinOrder.Custom) return category.channels;
    const last = (id: string) => BigInt((ChannelStore.getChannel(id) as Record<string, any> | undefined)?.last_message_id ?? id);
    return [...category.channels].sort((a, b) => last(a) < last(b) ? 1 : -1);
}

function clear(): void {
    shown.splice(0).forEach(id => removeServerListElement(id));
}

function add(id: string, meta: Equicord.UiSlotMeta): void {
    addServerListElement(id, { ...meta, position: "above", priority: 1000 - shown.length, contextMenu: true, showPill: false });
    shown.push(id);
}

function render(): void {
    if (!running) return;
    const items = getCategories().map(category => ({
        category,
        channels: category.collapsed ? [] : orderedChannels(category).map(id => ({ id, info: describeChannel(id) })),
    }));
    // only redraw when something visible changed, messages arrive often
    const signature = JSON.stringify(items.map(i => [i.category.id, i.category.name, i.category.icon, i.category.color, i.category.collapsed, i.channels]));
    if (signature === lastSignature) return;
    lastSignature = signature;
    clear();

    for (const { category, channels } of items) {
        const categoryElement = `pindms-cat-${category.id}`;
        add(categoryElement, {
            tooltip: `${category.name}${category.collapsed ? " (collapsed)" : ""}`,
            node: {
                type: "text",
                text: (category.icon?.startsWith("data:") ? "" : category.icon) || Array.from(category.name)[0] || "?",
                size: 20,
                color: `#${category.color.toString(16).padStart(6, "0")}`,
            },
            onClick: () => saveCategories(getCategories().map(c => c.id === category.id ? { ...c, collapsed: !c.collapsed } : c)),
            onContextMenu: () => openServerListElementMenu(categoryElement, [
                { id: "edit", label: "Edit Category", action: () => openCategoryModal(undefined, category) },
                { id: "up", label: "Move Up", action: () => moveCategory(category.id, -1) },
                { id: "down", label: "Move Down", action: () => moveCategory(category.id, 1) },
                { id: "delete", label: "Delete Category", action: () => saveCategories(getCategories().filter(c => c.id !== category.id)) },
            ]),
        });

        for (const { id, info } of channels) {
            if (!info) continue;
            const element = `pindms-dm-${id}`;
            add(element, {
                tooltip: info.name,
                label: info.name,
                imageUrl: info.imageUrl,
                onClick: () => openChannel?.(id, null),
                onContextMenu: () => openServerListElementMenu(element, [
                    ...settings.store.pinOrder === PinOrder.Custom ? [
                        { id: "up", label: "Move Up", action: () => { moveChannel(id, -1); } },
                        { id: "down", label: "Move Down", action: () => { moveChannel(id, 1); } },
                    ] : [],
                    { id: "unpin", label: "Unpin DM", action: () => unpin(id) },
                ]),
            });
        }
    }
}

function createPinMenuItem(channelId: string): Equicord.ContextMenuRow {
    const categories = getCategories();
    const pinned = isPinned(channelId);
    const custom = settings.store.pinOrder === PinOrder.Custom;
    const children: Equicord.ContextMenuChildItem[] = pinned
        ? [
            {
                id: "vc-unpin-dm",
                label: "Unpin DM",
                danger: true,
                onClick: () => unpin(channelId),
            },
            ...custom && canMoveChannel(channelId, -1) ? [{ id: "move-up", label: "Move Up", onClick: () => moveChannel(channelId, -1) }] : [],
            ...custom && canMoveChannel(channelId, 1) ? [{ id: "move-down", label: "Move Down", onClick: () => moveChannel(channelId, 1) }] : [],
        ]
        : [
            { id: "vc-add-category", label: "Add Category", onClick: () => openCategoryModal(channelId) },
            ...categories.length ? [{ type: "separator" as const }] : [],
            ...categories.map(category => ({
                id: `pin-category-${category.id}`,
                label: category.name,
                onClick: () => saveCategories(getCategories().map(c => c.id === category.id && !c.channels.includes(channelId) ? { ...c, channels: [...c.channels, channelId] } : c)),
            })),
        ];
    return { id: "vc-pin-dm", label: "Pin DMs", children };
}

const groupDmContext: NavContextMenuPatchCallback = (children, { channelId }) => {
    if (!channelId) return;
    findGroupChildrenByChildId("leave", children, true)?.unshift(createPinMenuItem(channelId));
};

const userContext: NavContextMenuPatchCallback = (children, context) => {
    const type = context.channelId ? Number(ChannelStore.getChannel(context.channelId)?.type) : undefined;
    if (type === 3) return groupDmContext(children, context);
    const closeDm = findGroupChildrenByChildId("close-dm", children);
    const channelId = type === 1 ? context.channelId : resolveUserDmTarget(context);
    if (!channelId) return;
    if (closeDm) {
        closeDm.splice(closeDm.findIndex(row => row?.id === "close-dm"), 0, createPinMenuItem(channelId));
        return;
    }
    const messageUser = findGroupChildrenByChildId("message-user", children);
    messageUser?.splice(messageUser.findIndex(row => row?.id === "message-user") + 1, 0, createPinMenuItem(channelId));
};

definePlugin({
    name: "PinDMsPlus",
    description: "Shows your pinned DMs in the server list, grouped into categories. Right click a DM to pin it. Keep PinDMs disabled.",
    tags: ["Friends", "Organisation"],
    authors: [{ name: "K3", id: "0" }, Devs.Ven, Devs.Aria],
    settings,

    contextMenus: {
        "gdm-context": groupDmContext,
        "user-context": userContext,
        "channel-context": userContext,
    },

    start() {
        running = true;
        lastSignature = "";
        render();
    },

    stop() {
        running = false;
        clear();
    },

    gateway: {
        READY: () => render(),
        MESSAGE_CREATE: () => render(),
        CHANNEL_CREATE: () => render(),
        CHANNEL_UPDATE: () => render(),
        CHANNEL_DELETE: () => render(),
        USER_UPDATE: () => render(),
    },
});
