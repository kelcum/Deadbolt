const { OptionType, definePlugin, definePluginSettings, dataStore, ui, stores, messages, native, styles } = equicord;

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

function syncCustomOrderMenuVisibility(): void {
    const hide = settings.store.pinOrder !== PinOrder.Custom;
    for (const id of ["vc-pin-dm-move-up", "vc-pin-dm-move-down", "vc-pin-gdm-move-up", "vc-pin-gdm-move-down"]) {
        ui.setHidden("context_menu", id, hide);
    }
}

const settings = definePluginSettings({
    pinOrder: {
        type: OptionType.SELECT,
        description: "Which order should pinned DMs be displayed in?",
        options: [
            { label: "Most recent message", value: PinOrder.LastMessage, default: true },
            { label: "Custom (right click channels to reorder)", value: PinOrder.Custom },
        ],
        onChange: () => syncCustomOrderMenuVisibility(),
    },
    canCollapseDmSection: {
        type: OptionType.BOOLEAN,
        description: "Allow uncategorised DMs section to be collapsable",
        default: false,
    },
    dmSectionCollapsed: {
        type: OptionType.BOOLEAN,
        description: "Collapse DM section",
        default: false,
        hidden: true,
    },
    friendsSidebarGroupDms: {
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
    return String(stores.me()?.id || "default");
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

function sortCategoryChannels(channels: string[]): string[] {
    if (settings.store.pinOrder !== PinOrder.LastMessage) return [...channels];
    return [...channels].sort((a, b) => {
        const lastA = stores.channel(a)?.last_message_id ?? "0";
        const lastB = stores.channel(b)?.last_message_id ?? "0";
        const bigA = /^\d+$/.test(String(lastA)) ? BigInt(lastA) : 0n;
        const bigB = /^\d+$/.test(String(lastB)) ? BigInt(lastB) : 0n;
        if (bigB > bigA) return 1;
        if (bigB < bigA) return -1;
        return 0;
    });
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

function parseColor(input: string): number | null {
    const clean = input.trim().replace(/^#/, "");
    if (!/^[0-9a-fA-F]{6}$/.test(clean)) return null;
    return parseInt(clean, 16);
}

function pinChannel(channelId: string, categoryName?: string): { pinned: boolean; total: number; categoryName: string; } {
    const categories = getCategories().map(c => ({ ...c, channels: [...c.channels] }));
    for (const c of categories) {
        c.channels = c.channels.filter(id => id !== channelId);
    }
    let target: Category | undefined;
    if (categoryName) {
        target = categories.find(c => c.name.toLowerCase() === categoryName.toLowerCase());
        if (!target) {
            target = {
                id: `cat-${Date.now()}-${categories.length + 1}`,
                name: categoryName,
                color: DEFAULT_COLOR,
                collapsed: false,
                channels: [],
            };
            categories.push(target);
        }
    } else {
        target = ensureDefaultCategory(categories);
    }
    target.channels.push(channelId);
    saveCategories(categories);
    return { pinned: true, total: categories.reduce((sum, c) => sum + c.channels.length, 0), categoryName: target.name };
}

function unpinChannel(channelId: string): { total: number; } {
    const categories = getCategories().map(c => ({
        ...c,
        channels: c.channels.filter(id => id !== channelId),
    }));
    saveCategories(categories);
    return { total: categories.reduce((sum, c) => sum + c.channels.length, 0) };
}

function togglePinChannel(channelId: string): { pinned: boolean; total: number; } {
    if (isPinned(channelId)) {
        const { total } = unpinChannel(channelId);
        return { pinned: false, total };
    }
    const { total } = pinChannel(channelId);
    return { pinned: true, total };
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

function moveCategory(name: string, direction: -1 | 1): boolean {
    const categories = getCategories().map(c => ({ ...c, channels: [...c.channels] }));
    const idx = categories.findIndex(c => c.name.toLowerCase() === name.toLowerCase());
    const nextIdx = idx + direction;
    if (idx === -1 || nextIdx < 0 || nextIdx >= categories.length) return false;
    [categories[idx], categories[nextIdx]] = [categories[nextIdx], categories[idx]];
    saveCategories(categories);
    return true;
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
    const dm = stores.channels().find(ch => Number(ch?.type) === 1 && channelRecipientIds(ch).includes(userId));
    return dm?.id ? String(dm.id) : undefined;
}

function resolveUserDmTarget(event: Equicord.UiClickEvent): string | undefined {
    const ch = event.channelId ? stores.channel(event.channelId) : undefined;
    const isPrivate = ch && Number(ch.type) === 1 && event.userId && channelRecipientIds(ch).includes(event.userId);
    return (isPrivate ? event.channelId : undefined)
        || (event.userId ? findDmChannelForUser(event.userId) : undefined);
}

function handleGroupDmPin(event: Equicord.UiClickEvent) {
    const targetId = event.channelId;
    if (!targetId || Number(stores.channel(targetId)?.type) !== 3) {
        native.showToast?.("PinDMs: select a group DM channel.", "warning");
        return;
    }
    const { pinned: nowPinned, total } = togglePinChannel(targetId);
    const name = stores.channel(targetId)?.name || targetId;
    native.showToast?.(
        nowPinned
            ? `Pinned Group DM ${name} (${total} total).`
            : `Unpinned Group DM ${name} (${total} remaining).`,
        "success",
    );
}

function handleMoveDm(channelId: string | undefined, direction: -1 | 1) {
    if (!channelId || !isPinned(channelId)) {
        native.showToast?.("PinDMs: channel is not pinned.", "warning");
        return;
    }
    const moved = moveChannel(channelId, direction);
    native.showToast?.(
        moved
            ? `Moved pinned DM ${direction < 0 ? "up" : "down"}.`
            : `Cannot move pinned DM further ${direction < 0 ? "up" : "down"}.`,
        moved ? "success" : "info",
    );
}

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

    const saved = await dataStore.get<string[]>(LEGACY_STORE_KEY);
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
            await dataStore.del(LEGACY_STORE_KEY);
        }
    }
}

definePlugin({
    name: "PinDMs",
    description: "Allows you to pin private channels to the top of your DM list. To pin/unpin or re-order pins, right click DMs",
    tags: ["Friends", "Organisation"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Syncxv", id: "549244932213309442" },
    ],
    settings,

    start() {
        stopped = false;
        cleanups.splice(0).forEach(fn => fn());

        const meId = stores.me()?.id;
        if (typeof meId === "string" && meId) {
            void migratePinsForUser(meId);
        }

        cleanups.push(
            styles.register(STYLE_ID, STYLE_CSS),
            ui.contextMenus.add("user-context", {
                icon: "icons/Pin.svg",
                id: "vc-pin-dm",
                label: "Pin / Unpin DM",
                onClick(event) {
                    const targetId = resolveUserDmTarget(event);
                    if (!targetId) {
                        native.showToast?.("PinDMs: no DM channel found for this user.", "warning");
                        return;
                    }
                    const { pinned: nowPinned, total } = togglePinChannel(targetId);
                    const user = event.userId ? stores.user(event.userId) : undefined;
                    const name = user?.username || stores.channel(targetId)?.name || targetId;
                    native.showToast?.(
                        nowPinned
                            ? `Pinned DM ${name} (${total} total).`
                            : `Unpinned DM ${name} (${total} remaining).`,
                        "success",
                    );
                },
            }),
            ui.contextMenus.add("user-context", {
                icon: "icons/ArrowLargeUp.svg",
                id: "vc-pin-dm-move-up",
                label: "Move Pinned DM Up",
                onClick: event => handleMoveDm(resolveUserDmTarget(event), -1),
            }),
            ui.contextMenus.add("user-context", {
                icon: "icons/ArrowLargeDown.svg",
                id: "vc-pin-dm-move-down",
                label: "Move Pinned DM Down",
                onClick: event => handleMoveDm(resolveUserDmTarget(event), 1),
            }),
            ui.contextMenus.add("gdm-context", {
                icon: "icons/Pin.svg",
                id: "vc-pin-gdm-context",
                label: "Pin / Unpin Group DM",
                onClick: handleGroupDmPin,
            }),
            ui.contextMenus.add("gdm-context", {
                icon: "icons/ArrowLargeUp.svg",
                id: "vc-pin-gdm-move-up",
                label: "Move Pinned Group DM Up",
                onClick: event => handleMoveDm(event.channelId, -1),
            }),
            ui.contextMenus.add("gdm-context", {
                icon: "icons/ArrowLargeDown.svg",
                id: "vc-pin-gdm-move-down",
                label: "Move Pinned Group DM Down",
                onClick: event => handleMoveDm(event.channelId, 1),
            }),
            ui.contextMenus.add("channel-context", {
                icon: "icons/Pin.svg",
                id: "vc-pin-gdm",
                label: "Pin / Unpin Group DM",
                onClick: handleGroupDmPin,
            }),
        );
        syncCustomOrderMenuVisibility();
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

    commands: [
        {
            name: "pindm",
            description: "Pin, unpin, reorder, categorize, or list pinned DM channels",
            usage: "/pindm [pin|unpin|list|up|down|category|collapsedm] [channelId|name]",
            execute(ctx) {
                const sub = (ctx.args[0] || "list").toLowerCase();
                const arg1 = ctx.args[1] || "";
                const arg2 = ctx.args.slice(2).join(" ").trim();
                const chId = arg1 || ctx.channelId;

                if (sub === "pin") {
                    const type = Number(stores.channel(chId)?.type);
                    if (type !== 1 && type !== 3) return { reply: "Select a DM or group DM channel." };
                    const { total, categoryName } = pinChannel(chId, arg2 || undefined);
                    messages.sendBotMessage(ctx.channelId, `Pinned DM channel ${chId} to "${categoryName}" (${total} total).`);
                } else if (sub === "unpin") {
                    const { total } = unpinChannel(chId);
                    messages.sendBotMessage(ctx.channelId, `Unpinned DM channel ${chId} (${total} remaining).`);
                } else if (sub === "up" || sub === "down") {
                    const moved = moveChannel(chId, sub === "up" ? -1 : 1);
                    messages.sendBotMessage(
                        ctx.channelId,
                        moved ? `Moved pinned DM ${chId} ${sub}.` : `Could not move DM ${chId} ${sub}.`,
                    );
                } else if (sub === "collapsedm") {
                    if (!settings.store.canCollapseDmSection) {
                        messages.sendBotMessage(ctx.channelId, "Enable 'canCollapseDmSection' in PinDMs settings first.");
                    } else {
                        settings.store.dmSectionCollapsed = !settings.store.dmSectionCollapsed;
                        messages.sendBotMessage(
                            ctx.channelId,
                            settings.store.dmSectionCollapsed ? "Collapsed uncategorised DM section." : "Expanded uncategorised DM section.",
                        );
                    }
                } else if (sub === "category") {
                    const action = arg1.toLowerCase();
                    const name = arg2;
                    const categories = getCategories().map(c => ({ ...c, channels: [...c.channels] }));
                    if (action === "list") {
                        const summary = categories.map(c =>
                            `${c.name} (#${c.color.toString(16).padStart(6, "0")}, ${c.channels.length} DMs${c.collapsed ? ", collapsed" : ""})`,
                        ).join(" | ");
                        messages.sendBotMessage(ctx.channelId, summary || "No pin categories.");
                    } else if (action === "add" && name) {
                        categories.push({ id: `cat-${Date.now()}`, name, color: DEFAULT_COLOR, collapsed: false, channels: [] });
                        saveCategories(categories);
                        messages.sendBotMessage(ctx.channelId, `Created pin category "${name}".`);
                    } else if (action === "delete" && name) {
                        const filtered = categories.filter(c => c.name.toLowerCase() !== name.toLowerCase());
                        saveCategories(filtered);
                        messages.sendBotMessage(ctx.channelId, `Removed pin category "${name}".`);
                    } else if (action === "rename" && ctx.args.length >= 4) {
                        const oldName = ctx.args[2];
                        const newName = ctx.args.slice(3).join(" ").trim();
                        const cat = categories.find(c => c.name.toLowerCase() === oldName.toLowerCase());
                        if (cat && newName) {
                            cat.name = newName;
                            saveCategories(categories);
                            messages.sendBotMessage(ctx.channelId, `Renamed pin category "${oldName}" to "${newName}".`);
                        } else {
                            messages.sendBotMessage(ctx.channelId, `Category "${oldName}" not found.`);
                        }
                    } else if (action === "color" && ctx.args.length >= 4) {
                        const targetName = ctx.args[2];
                        const parsedColor = parseColor(ctx.args[3]);
                        const cat = categories.find(c => c.name.toLowerCase() === targetName.toLowerCase());
                        if (!cat) {
                            messages.sendBotMessage(ctx.channelId, `Category "${targetName}" not found.`);
                        } else if (parsedColor === null) {
                            messages.sendBotMessage(ctx.channelId, "Color must be a 6-digit hex value like #5865f2.");
                        } else {
                            cat.color = parsedColor;
                            saveCategories(categories);
                            messages.sendBotMessage(ctx.channelId, `Updated color for "${cat.name}" to #${parsedColor.toString(16).padStart(6, "0")}.`);
                        }
                    } else if ((action === "up" || action === "down") && name) {
                        const moved = moveCategory(name, action === "up" ? -1 : 1);
                        messages.sendBotMessage(
                            ctx.channelId,
                            moved ? `Moved category "${name}" ${action}.` : `Could not move category "${name}" ${action}.`,
                        );
                    } else if (action === "collapse" && name) {
                        const cat = categories.find(c => c.name.toLowerCase() === name.toLowerCase());
                        if (cat) {
                            cat.collapsed = !cat.collapsed;
                            saveCategories(categories);
                            messages.sendBotMessage(ctx.channelId, `${cat.collapsed ? "Collapsed" : "Expanded"} category "${cat.name}".`);
                        } else {
                            messages.sendBotMessage(ctx.channelId, `Category "${name}" not found.`);
                        }
                    } else {
                        messages.sendBotMessage(
                            ctx.channelId,
                            "Usage: /pindm category <list|add|delete|rename|color|up|down|collapse> <name> [value]",
                        );
                    }
                } else {
                    const categories = getCategories().filter(c => c.channels.length > 0);
                    if (categories.length === 0) {
                        messages.sendBotMessage(ctx.channelId, "No pinned DMs.");
                    } else {
                        const lines = categories.map(cat => {
                            const visibleChannels = sortCategoryChannels(cat.channels).filter(id => {
                                if (!settings.store.friendsSidebarGroupDms && Number(stores.channel(id)?.type) === 3) {
                                    return false;
                                }
                                return true;
                            });
                            const list = visibleChannels.map(id => {
                                const ch = stores.channel(id);
                                return ch?.name ? `#${ch.name} (${id})` : `<#${id}>`;
                            });
                            return `${cat.name}${cat.collapsed ? " [collapsed]" : ""}: ${list.join(", ") || "(hidden)"}`;
                        });
                        messages.sendBotMessage(ctx.channelId, `Pinned DMs — ${lines.join(" | ")}`);
                    }
                }
                return { cancel: true };
            },
        },
    ],
});
