import { findGroupChildrenByChildId, NavContextMenuPatchCallback } from "@api/ContextMenu";
import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, UserStore } from "@api/Stores";
import { registerStyle } from "@api/Styles";
import { Devs } from "@utils/constants";
import { openModal } from "@utils/modal";
import definePlugin, { OptionType } from "@utils/types";

const PinOrder = {
    LastMessage: 0,
    Custom: 1,
} as const;

const DEFAULT_COLOR = 10070709;
const LEGACY_STORE_KEY = "PinDMs_pinnedChannels";
const STYLE_ID = "pin-dms";
const STYLE_CSS = [
    ".vc-pindms-section-container { box-sizing: border-box; text-overflow: ellipsis; white-space: nowrap; overflow: hidden; font-size: 14px; line-height: 16px; letter-spacing: 0.02em; font-weight: 500; cursor: pointer; }",
    ".vc-pindms-collapse-icon { width: 16px; height: 16px; transform: rotate(90deg); }",
    ".vc-pindms-collapsed .vc-pindms-collapse-icon { transform: rotate(0deg); }",
].join("\n");

interface Category {
    id: string;
    name: string;
    color: number;
    collapsed?: boolean;
    channels: string[];
}

const cleanups: (() => void)[] = [];
let stopped = false;

const settings = definePluginSettings({
    pinOrder: {
        type: OptionType.SELECT,
        description: "Which order should pinned DMs be displayed in?",
        options: [
            { label: "Most recent message", value: PinOrder.LastMessage, default: true },
            { label: "Custom (right click channels to reorder)", value: PinOrder.Custom },
        ],
    },
    canCollapseDmSection: {
        hidden: true,
        displayName: "Can Collapse DM Section",
        type: OptionType.BOOLEAN,
        description: "Allow uncategorised DMs section to be collapsable",
        default: false,
    },
    dmSectionCollapsed: {
        displayName: "DM Section Collapsed",
        type: OptionType.BOOLEAN,
        description: "Collapse DM section",
        default: false,
        hidden: true,
    },
    friendsSidebarGroupDms: {
        hidden: true,
        type: OptionType.BOOLEAN,
        description: "Show pinned group DMs in the friends sidebar.",
        default: true,
    },
    userBasedCategoryList: {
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
}

function saveCategories(categories: Category[]): void {
    saveCategoriesFor(currentUserId(), categories);
}

function getAllPinnedIds(userId = currentUserId()): string[] {
    return getCategoriesFor(userId).flatMap(c => c.channels);
}

function isPinned(channelId: string): boolean {
    return getCategories().some(c => c.channels.includes(channelId));
}

function ensureDefaultCategory(categories: Category[]): Category {
    if (categories.length > 0) return categories[0];
    const created: Category = {
        id: `cat-${Date.now()}`,
        name: "Pinned",
        color: DEFAULT_COLOR,
        collapsed: false,
        channels: [],
    };
    categories.push(created);
    return created;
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

function openCategoryModal(channelId: string): void {
    let name = `Pin Category ${getCategories().length + 1}`;
    let color = DEFAULT_COLOR;
    const body = (): Equicord.UiNode => ({
        type: "stack",
        gap: 8,
        children: [
            { type: "heading", title: "Name" },
            { type: "input", id: "pindms-name", value: name, action: "name" },
            { type: "heading", title: "Color" },
            { type: "color", id: "pindms-color", value: `#${color.toString(16).padStart(6, "0")}`, action: "color" },
        ],
    });
    const footer = (): Equicord.CustomModalFooterButton[] => [{ label: "Create", variant: "primary", disabled: !name, action: "create" }];
    const modal = openModal({
        title: "New Category",
        size: "sm",
        body: body(),
        footer: footer(),
        onAction(action, value) {
            if (action === "name") name = value ?? "";
            else if (action === "color" && /^#?[0-9a-f]{6}$/i.test(value ?? "")) color = parseInt(value!.replace("#", ""), 16);
            else if (action === "create" && name) {
                saveCategories([...getCategories(), { id: `cat-${Date.now()}`, name, color, collapsed: false, channels: [channelId] }]);
                modal.close();
                return;
            }
            modal.update({ body: body(), footer: footer() });
        },
    });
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
                onClick: () => saveCategories(getCategories().map(c => ({ ...c, channels: c.channels.filter(id => id !== channelId) }))),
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

async function migratePinsForUser(userId: string): Promise<void> {
    if (stopped || !userId || userId === "default") return;

    // Move any pins accidentally stored under "default" prior to READY into the authenticated user bucket.
    const defaultCats = getCategoriesFor("default");
    if (defaultCats.length > 0 && getCategoriesFor(userId).length === 0) {
        saveCategoriesFor(userId, defaultCats);
        const existing = settings.store.userBasedCategoryList;
        if (existing && typeof existing === "object") {
            const next = { ...existing };
            delete next.default;
            settings.store.userBasedCategoryList = next;
        }
    }

    const saved = await DataStore.get<string[]>(LEGACY_STORE_KEY);
    if (stopped) return;
    if (Array.isArray(saved) && saved.length > 0 && getAllPinnedIds(userId).length === 0) {
        const legacyIds = saved.filter(x => typeof x === "string");
        if (legacyIds.length > 0) {
            const categories = getCategoriesFor(userId).map(c => ({ ...c, channels: [...c.channels] }));
            const cat = ensureDefaultCategory(categories);
            for (const id of legacyIds) {
                if (!cat.channels.includes(id)) cat.channels.push(id);
            }
            saveCategoriesFor(userId, categories);
            await DataStore.del(LEGACY_STORE_KEY);
        }
    }
}

definePlugin({
    name: "PinDMs",
    description: "Allows you to pin private channels to the top of your DM list. To pin/unpin or re-order pins, right click DMs",
    tags: ["Friends", "Organisation"],
    authors: [Devs.Ven, Devs.Aria],
    isVencord: true,
    settings,

    contextMenus: {
        "gdm-context": groupDmContext,
        "user-context": userContext,
        "channel-context": userContext,
    },

    start() {
        stopped = false;
        cleanups.splice(0).forEach(fn => fn());

        const meId = UserStore.getCurrentUser()?.id;
        if (typeof meId === "string" && meId) {
            void migratePinsForUser(meId);
        }

        cleanups.push(registerStyle(STYLE_ID, STYLE_CSS));
    },

    stop() {
        stopped = true;
        cleanups.splice(0).forEach(fn => fn());
    },

    gateway: {
        READY(data: { user?: { id?: string } }) {
            if (typeof data?.user?.id === "string" && data.user.id) {
                void migratePinsForUser(data.user.id);
            }
        },
    },
});
